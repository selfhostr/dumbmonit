//! Cartes réseau dessinées : plusieurs cartes nommées, des nœuds posés à la
//! main (position figée) et une image de fond facultative.
//!
//! Seul le dessin est stocké ici : quels nœuds, où, sur quel fond. Les liens, le
//! débit et l'état des nœuds viennent de la topologie (`api::topology`) et des
//! compteurs d'interface déjà collectés, à chaque lecture. Le modèle, la
//! validation et l'accès à la base sont ici parce que la sauvegarde lit et
//! restaure la même chose que l'API ; les gestionnaires sont dans
//! `api::network_maps`.
//!
//! Une position est une fraction de la largeur et de la hauteur de la carte
//! (0 à 1) : elle ne dépend pas de la taille d'affichage. `width` et `height`
//! ne fixent que le rapport du plan (celui de l'image de fond).

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use super::topology_edits::{self, MAX_NODE_CHARS};
use crate::db::{self, Db};

/// Cartes gardées au plus.
pub const MAX_MAPS: i64 = 50;
/// Nœuds posés au plus sur une carte.
pub const MAX_NODES: usize = 500;
pub const MAX_NAME_CHARS: usize = 80;
/// Image de fond : 2 Mio au plus (le plan d'une salle tient dans moins).
pub const MAX_BACKGROUND_BYTES: usize = 2 * 1024 * 1024;
pub const MIN_DIMENSION: i64 = 100;
pub const MAX_DIMENSION: i64 = 8192;
pub const DEFAULT_WIDTH: i64 = 1600;
pub const DEFAULT_HEIGHT: i64 = 900;

/// Format du fichier d'export et d'import.
pub const DOC_FORMAT: &str = "dumbmonit-network-map";
pub const DOC_VERSION: u32 = 1;

/// Liens tracés : le câblage seulement, ou toute la topologie.
pub const LINKS_NETWORK: &str = "network";
pub const LINKS_ALL: &str = "all";

/// Types de lien du mode `network` : câblage (LLDP), niveau 2, liens posés à la
/// main sur la carte de topologie.
pub const NETWORK_SOURCES: &[&str] = &["lldp", "l2", "manual"];

pub fn valid_links(links: &str) -> bool {
    links == LINKS_NETWORK || links == LINKS_ALL
}

/// Type d'image reconnu à sa signature (PNG, JPEG ou WebP), jamais SVG : un
/// fond ne doit pas pouvoir porter de script.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    super::status_pages::sniff(bytes)
}

// ------------------------------------------------------------------- modèle

/// Une carte, sans son dessin.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapSummary {
    pub id: i64,
    pub name: String,
    pub width: i64,
    pub height: i64,
    pub links: String,
    pub has_background: bool,
    /// Date du fond, pour que le navigateur le relise quand il change.
    pub background_version: Option<String>,
    pub node_count: i64,
    pub created_by: String,
    /// UTC, sans suffixe.
    pub created_at: String,
    pub updated_at: String,
}

/// Un nœud posé : identifiant de nœud de la topologie et position (0 à 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub node: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapDetail {
    #[serde(flatten)]
    pub summary: MapSummary,
    pub nodes: Vec<Placed>,
}

/// Ce qu'une création ou un remplacement écrit, déjà validé.
#[derive(Debug, Clone, PartialEq)]
pub struct MapInput {
    pub name: String,
    pub width: i64,
    pub height: i64,
    pub links: String,
    pub nodes: Vec<Placed>,
}

pub fn validate_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("The map needs a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("The name is limited to {MAX_NAME_CHARS} characters."));
    }
    if name.chars().any(char::is_control) {
        return Err("The name cannot contain control characters.".into());
    }
    Ok(name.to_string())
}

pub fn validate_dimensions(width: i64, height: i64) -> Result<(), String> {
    let ok = |v: i64| (MIN_DIMENSION..=MAX_DIMENSION).contains(&v);
    if ok(width) && ok(height) {
        Ok(())
    } else {
        Err(format!(
            "The width and the height must be between {MIN_DIMENSION} and {MAX_DIMENSION}."
        ))
    }
}

/// Nœuds d'une carte : identifiants connus de la topologie, sans doublon,
/// positions finies et dans la carte (fractions de 0 à 1). Une position hors
/// de la carte est refusée plutôt que ramenée en silence au bord.
pub fn validate_nodes(nodes: &[Placed]) -> Result<Vec<Placed>, String> {
    if nodes.len() > MAX_NODES {
        return Err(format!("A map holds at most {MAX_NODES} devices."));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(nodes.len());
    for placed in nodes {
        if placed.node.len() > MAX_NODE_CHARS || topology_edits::parse_node(&placed.node).is_none()
        {
            return Err(format!("\"{}\" is not a device of the map.", placed.node));
        }
        if !placed.x.is_finite() || !placed.y.is_finite() {
            return Err(format!("The position of \"{}\" is not a number.", placed.node));
        }
        if !(0.0..=1.0).contains(&placed.x) || !(0.0..=1.0).contains(&placed.y) {
            return Err(format!(
                "The position of \"{}\" is outside the map: x and y are fractions from 0 to 1.",
                placed.node
            ));
        }
        if !seen.insert(placed.node.clone()) {
            return Err(format!("\"{}\" is on the map twice.", placed.node));
        }
        out.push(Placed {
            node: placed.node.clone(),
            x: placed.x,
            y: placed.y,
        });
    }
    Ok(out)
}

/// Les équipements (ou hyperviseurs) que citent des nœuds et qui n'existent pas.
pub async fn missing_hosts(pool: &Db, nodes: &[Placed]) -> Result<Vec<String>> {
    let known: HashSet<i64> = db::query_scalar::<i64>("SELECT id FROM targets")
        .fetch_all(pool)
        .await
        .context("lecture des équipements")?
        .into_iter()
        .collect();
    Ok(nodes
        .iter()
        .filter(|p| topology_edits::parse_node(&p.node).is_some_and(|n| !known.contains(&n.host())))
        .map(|p| p.node.clone())
        .collect())
}

// --------------------------------------------------------------- lecture

macro_rules! summary_sql {
    () => {
        "SELECT m.id AS id, m.name AS name, m.width AS width,
            m.height AS height, m.links AS links, m.created_by AS created_by,
            m.created_at AS created_at, m.updated_at AS updated_at,
            b.updated_at AS background_version,
            (SELECT COUNT(*) FROM network_map_nodes n WHERE n.map_id = m.id) AS node_count
         FROM network_maps m LEFT JOIN network_map_backgrounds b ON b.map_id = m.id"
    };
}

fn summary_row(row: &db::Row) -> Result<MapSummary, sqlx::Error> {
    let background_version: Option<String> = row.try_get("background_version")?;
    Ok(MapSummary {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        width: row.try_get("width")?,
        height: row.try_get("height")?,
        links: row.try_get("links")?,
        has_background: background_version.is_some(),
        background_version,
        node_count: row.try_get("node_count")?,
        created_by: row.try_get("created_by")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Toutes les cartes, par nom.
pub async fn list(pool: &Db) -> Result<Vec<MapSummary>> {
    let rows = db::query(concat!(summary_sql!(), " ORDER BY m.name, m.id"))
        .fetch_all(pool)
        .await
        .context("lecture des cartes")?;
    Ok(rows.iter().map(summary_row).collect::<Result<Vec<_>, _>>()?)
}

pub async fn summary(pool: &Db, id: i64) -> Result<Option<MapSummary>> {
    let row = db::query(concat!(summary_sql!(), " WHERE m.id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture d'une carte")?;
    Ok(row.as_ref().map(summary_row).transpose()?)
}

pub async fn nodes(pool: &Db, id: i64) -> Result<Vec<Placed>> {
    let rows = db::query("SELECT node, x, y FROM network_map_nodes WHERE map_id = ? ORDER BY node")
        .bind(id)
        .fetch_all(pool)
        .await
        .context("lecture des nœuds de la carte")?;
    Ok(rows
        .iter()
        .map(|row| {
            Ok(Placed { node: row.try_get("node")?, x: row.try_get("x")?, y: row.try_get("y")? })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?)
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<MapDetail>> {
    let Some(summary) = summary(pool, id).await? else { return Ok(None) };
    Ok(Some(MapDetail { summary, nodes: nodes(pool, id).await? }))
}

pub async fn count(pool: &Db) -> Result<i64> {
    db::query_scalar::<i64>("SELECT COUNT(*) FROM network_maps")
        .fetch_one(pool)
        .await
        .context("décompte des cartes")
}

/// L'image de fond : (type MIME, octets).
pub async fn background(pool: &Db, id: i64) -> Result<Option<(String, Vec<u8>)>> {
    db::query_as::<(String, Vec<u8>)>(
        "SELECT image_type, image FROM network_map_backgrounds WHERE map_id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("lecture du fond de carte")
}

// ---------------------------------------------------------------- écriture
//
// Ces fonctions prennent la transaction de l'appelant : l'API ouvre la sienne,
// la restauration d'une sauvegarde partage la sienne.

pub async fn insert(tx: &mut db::Tx, input: &MapInput, author: &str) -> Result<i64> {
    let id: i64 = db::query_scalar(
        "INSERT INTO network_maps (name, width, height, links, created_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.name)
    .bind(input.width)
    .bind(input.height)
    .bind(&input.links)
    .bind(author)
    .bind(db::now())
    .bind(db::now())
    .fetch_one(&mut **tx)
    .await
    .context("création de la carte")?;
    replace_nodes(tx, id, &input.nodes).await?;
    Ok(id)
}

/// Remplace le nom, le plan et les nœuds. Faux si la carte n'existe pas.
pub async fn replace(tx: &mut db::Tx, id: i64, input: &MapInput) -> Result<bool> {
    let done = db::query(
        "UPDATE network_maps SET name = ?, width = ?, height = ?, links = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&input.name)
    .bind(input.width)
    .bind(input.height)
    .bind(&input.links)
    .bind(db::now())
    .bind(id)
    .execute(&mut **tx)
    .await
    .context("mise à jour de la carte")?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    replace_nodes(tx, id, &input.nodes).await?;
    Ok(true)
}

async fn replace_nodes(tx: &mut db::Tx, id: i64, nodes: &[Placed]) -> Result<()> {
    db::query("DELETE FROM network_map_nodes WHERE map_id = ?")
        .bind(id)
        .execute(&mut **tx)
        .await
        .context("effacement des nœuds de la carte")?;
    for placed in nodes {
        let Some(parsed) = topology_edits::parse_node(&placed.node) else { continue };
        db::query(
            "INSERT INTO network_map_nodes (map_id, node, host_target, x, y)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&placed.node)
        .bind(parsed.host())
        .bind(placed.x)
        .bind(placed.y)
        .execute(&mut **tx)
        .await
        .context("écriture d'un nœud de la carte")?;
    }
    Ok(())
}

/// Pose (ou remplace) le fond et prend les dimensions de l'image pour le plan.
pub async fn set_background(
    tx: &mut db::Tx,
    id: i64,
    kind: &str,
    bytes: &[u8],
    width: i64,
    height: i64,
) -> Result<bool> {
    let done =
        db::query("UPDATE network_maps SET width = ?, height = ?, updated_at = ? WHERE id = ?")
            .bind(width)
            .bind(height)
            .bind(db::now())
            .bind(id)
            .execute(&mut **tx)
            .await
            .context("dimensions de la carte")?;
    if done.rows_affected() == 0 {
        return Ok(false);
    }
    db::query(
        "INSERT INTO network_map_backgrounds (map_id, image_type, image, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(map_id) DO UPDATE SET image_type = excluded.image_type,
             image = excluded.image, updated_at = excluded.updated_at",
    )
    .bind(id)
    .bind(kind)
    .bind(bytes)
    .bind(db::now())
    .execute(&mut **tx)
    .await
    .context("écriture du fond de carte")?;
    Ok(true)
}

pub async fn clear_background(pool: &Db, id: i64) -> Result<bool> {
    let done = db::query("DELETE FROM network_map_backgrounds WHERE map_id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression du fond de carte")?;
    Ok(done.rows_affected() > 0)
}

pub async fn delete(pool: &Db, id: i64) -> Result<bool> {
    let done = db::query("DELETE FROM network_maps WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression de la carte")?;
    Ok(done.rows_affected() > 0)
}

// ------------------------------------------------------ forme portable

/// Désignation portable d'un nœud : l'équipement par `type|adresse`, et ce qui
/// vit dessous (`g:<nom>`, `n:<nœud>`). Même forme que dans la sauvegarde.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableNode {
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortablePlaced {
    pub node: PortableNode,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableBackground {
    pub image_type: String,
    /// Octets de l'image, en base64.
    pub data: String,
}

/// Une carte hors de cette instance : fichier d'export, d'import, et entrée de
/// la sauvegarde.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkMapDoc {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_version")]
    pub version: u32,
    pub name: String,
    #[serde(default = "default_width")]
    pub width: i64,
    #[serde(default = "default_height")]
    pub height: i64,
    #[serde(default = "default_links")]
    pub links: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<PortableBackground>,
    #[serde(default)]
    pub nodes: Vec<PortablePlaced>,
}

fn default_format() -> String {
    DOC_FORMAT.to_string()
}
fn default_version() -> u32 {
    DOC_VERSION
}
fn default_width() -> i64 {
    DEFAULT_WIDTH
}
fn default_height() -> i64 {
    DEFAULT_HEIGHT
}
fn default_links() -> String {
    LINKS_NETWORK.to_string()
}

/// Identifiant d'équipement → référence portable (`type|adresse`).
pub async fn refs_by_id(pool: &Db) -> Result<HashMap<i64, String>> {
    let rows = db::query("SELECT id, kind, address FROM targets")
        .fetch_all(pool)
        .await
        .context("lecture des équipements")?;
    rows.iter()
        .map(|row| {
            let kind: String = row.try_get("kind")?;
            let address: String = row.try_get("address")?;
            Ok((row.try_get("id")?, format!("{kind}|{address}")))
        })
        .collect()
}

/// Référence portable → identifiant d'équipement.
pub async fn ids_by_ref(pool: &Db) -> Result<HashMap<String, i64>> {
    Ok(refs_by_id(pool).await?.into_iter().map(|(id, reference)| (reference, id)).collect())
}

/// Un nœud en forme portable ; `None` si son équipement n'a pas de référence.
pub fn portable_node(id: &str, refs: &HashMap<i64, String>) -> Option<PortableNode> {
    let (host, child) = topology_edits::node_parts(id)?;
    Some(PortableNode { target: refs.get(&host)?.clone(), child })
}

/// Le document d'une carte. Les nœuds dont l'équipement a disparu n'en sortent pas.
pub fn to_doc(
    detail: &MapDetail,
    background: Option<(String, Vec<u8>)>,
    refs: &HashMap<i64, String>,
) -> NetworkMapDoc {
    NetworkMapDoc {
        format: DOC_FORMAT.to_string(),
        version: DOC_VERSION,
        name: detail.summary.name.clone(),
        width: detail.summary.width,
        height: detail.summary.height,
        links: detail.summary.links.clone(),
        background: background.map(|(image_type, bytes)| PortableBackground {
            image_type,
            data: BASE64.encode(bytes),
        }),
        nodes: detail
            .nodes
            .iter()
            .filter_map(|p| {
                Some(PortablePlaced { node: portable_node(&p.node, refs)?, x: p.x, y: p.y })
            })
            .collect(),
    }
}

/// Ce que l'instance peut tirer d'un document.
#[derive(Debug)]
pub struct Resolved {
    pub input: MapInput,
    /// Fond décodé et vérifié : (type, octets).
    pub background: Option<(&'static str, Vec<u8>)>,
    /// Nœuds laissés de côté : équipement absent d'ici.
    pub skipped: usize,
}

/// Valide un document venu d'ailleurs (fichier d'import, sauvegarde éditée à la
/// main) avec les mêmes règles que l'API. Un équipement absent n'est pas une
/// erreur : son nœud est laissé de côté et compté.
pub fn resolve(doc: &NetworkMapDoc, ids: &HashMap<String, i64>) -> Result<Resolved, String> {
    if doc.format != DOC_FORMAT {
        return Err("This file is not a DumbMonit network map.".into());
    }
    if doc.version != DOC_VERSION {
        return Err(format!("Unsupported network map version {}.", doc.version));
    }
    let name = validate_name(&doc.name)?;
    validate_dimensions(doc.width, doc.height)?;
    if !valid_links(&doc.links) {
        return Err("The links must be \"network\" or \"all\".".into());
    }
    let mut nodes = Vec::new();
    let mut skipped = 0;
    for placed in &doc.nodes {
        let id = ids
            .get(&placed.node.target)
            .and_then(|host| topology_edits::node_from_parts(*host, placed.node.child.as_deref()));
        match id {
            Some(node) => nodes.push(Placed { node, x: placed.x, y: placed.y }),
            None => skipped += 1,
        }
    }
    let nodes = validate_nodes(&nodes)?;
    let background = match &doc.background {
        None => None,
        Some(item) => {
            if item.data.len() > MAX_BACKGROUND_BYTES * 4 / 3 + 8 {
                return Err(too_large());
            }
            let bytes = BASE64
                .decode(item.data.trim())
                .map_err(|_| "The background image could not be read (invalid base64).")?;
            if bytes.is_empty() || bytes.len() > MAX_BACKGROUND_BYTES {
                return Err(too_large());
            }
            let kind = sniff_image(&bytes)
                .ok_or("The background must be a PNG, JPEG or WebP image.".to_string())?;
            Some((kind, bytes))
        }
    };
    Ok(Resolved {
        input: MapInput {
            name,
            width: doc.width,
            height: doc.height,
            links: doc.links.clone(),
            nodes,
        },
        background,
        skipped,
    })
}

pub fn too_large() -> String {
    format!("The background image is limited to {} MiB.", MAX_BACKGROUND_BYTES / (1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(node: &str, x: f64, y: f64) -> Placed {
        Placed { node: node.to_string(), x, y }
    }

    #[test]
    fn a_name_is_trimmed_and_bounded() {
        assert_eq!(validate_name("  Salle serveurs ").unwrap(), "Salle serveurs");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"a".repeat(MAX_NAME_CHARS + 1)).is_err());
        assert!(validate_name("a\nb").is_err());
    }

    #[test]
    fn a_position_outside_the_map_is_refused_not_clamped() {
        assert!(validate_nodes(&[placed("t1", -0.2, 0.5)]).is_err());
        assert!(validate_nodes(&[placed("t1", 0.5, 1.4)]).is_err());
        let kept = validate_nodes(&[placed("t1", 0.0, 1.0), placed("g2:web", 0.5, 0.25)]).unwrap();
        assert_eq!((kept[0].x, kept[0].y), (0.0, 1.0));
        assert_eq!((kept[1].x, kept[1].y), (0.5, 0.25));
    }

    #[test]
    fn a_bad_node_list_is_refused() {
        assert!(validate_nodes(&[placed("nope", 0.1, 0.1)]).is_err());
        assert!(validate_nodes(&[placed("t1", f64::NAN, 0.1)]).is_err());
        assert!(validate_nodes(&[placed("t1", 0.1, 0.1), placed("t1", 0.2, 0.2)]).is_err());
        let many: Vec<Placed> =
            (1..=MAX_NODES as i64 + 1).map(|i| placed(&format!("t{i}"), 0.5, 0.5)).collect();
        assert!(validate_nodes(&many).is_err());
    }

    #[test]
    fn dimensions_are_bounded() {
        assert!(validate_dimensions(1600, 900).is_ok());
        assert!(validate_dimensions(10, 900).is_err());
        assert!(validate_dimensions(1600, 100_000).is_err());
    }

    #[test]
    fn a_document_resolves_against_the_local_devices() {
        let doc = NetworkMapDoc {
            format: DOC_FORMAT.into(),
            version: DOC_VERSION,
            name: "Baie".into(),
            width: 800,
            height: 600,
            links: LINKS_ALL.into(),
            background: None,
            nodes: vec![
                PortablePlaced {
                    node: PortableNode { target: "snmp|10.0.0.1".into(), child: None },
                    x: 0.1,
                    y: 0.2,
                },
                PortablePlaced {
                    node: PortableNode {
                        target: "proxmox|10.0.0.2".into(),
                        child: Some("g:web".into()),
                    },
                    x: 0.3,
                    y: 0.4,
                },
                PortablePlaced {
                    node: PortableNode { target: "snmp|10.9.9.9".into(), child: None },
                    x: 0.5,
                    y: 0.5,
                },
            ],
        };
        let ids =
            HashMap::from([("snmp|10.0.0.1".to_string(), 7), ("proxmox|10.0.0.2".to_string(), 9)]);
        let resolved = resolve(&doc, &ids).unwrap();
        assert_eq!(resolved.skipped, 1);
        let nodes: Vec<&str> = resolved.input.nodes.iter().map(|p| p.node.as_str()).collect();
        assert_eq!(nodes, ["t7", "g9:web"]);
        assert_eq!(resolved.input.links, "all");
    }

    #[test]
    fn a_foreign_document_is_refused() {
        let mut doc = NetworkMapDoc {
            format: "something-else".into(),
            version: DOC_VERSION,
            name: "x".into(),
            width: 800,
            height: 600,
            links: LINKS_NETWORK.into(),
            background: None,
            nodes: vec![],
        };
        assert!(resolve(&doc, &HashMap::new()).is_err());
        doc.format = DOC_FORMAT.into();
        doc.background = Some(PortableBackground {
            image_type: "image/svg+xml".into(),
            data: BASE64.encode(b"<svg onload=alert(1)/>"),
        });
        assert!(resolve(&doc, &HashMap::new()).is_err(), "an SVG is never a background");
        doc.background = Some(PortableBackground {
            image_type: "image/png".into(),
            data: BASE64.encode(b"\x89PNG\r\n\x1a\nxxxx"),
        });
        assert_eq!(resolve(&doc, &HashMap::new()).unwrap().background.unwrap().0, "image/png");
    }
}
