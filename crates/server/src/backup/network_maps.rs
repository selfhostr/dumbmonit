//! Section `network_maps` du lot : les cartes réseau dessinées (migration 0520).
//!
//! Chaque carte voyage sous sa forme portable (`NetworkMapDoc`, celle du fichier
//! d'export de l'API) : ses équipements sont désignés par `type|adresse`, son
//! image de fond est en base64. À la restauration, une carte se retrouve par son
//! nom : identique, elle est laissée ; différente, remplacée ; absente, créée.
//! Un équipement qui n'est pas dans cette instance perd son nœud, la carte reste.

use std::collections::HashMap;

use anyhow::{Context, Result};

use crate::backup::import::SectionReport;
use crate::db::{self, Db};
use crate::web::network_maps::{self as maps, MAX_MAPS, NetworkMapDoc, Resolved};

/// Les cartes du lot, par nom.
pub async fn collect(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<NetworkMapDoc>> {
    let mut out = Vec::new();
    for summary in maps::list(pool).await? {
        let Some(detail) = maps::get(pool, summary.id).await? else { continue };
        let background = maps::background(pool, summary.id).await?;
        out.push(maps::to_doc(&detail, background, refs));
    }
    Ok(out)
}

/// Ce que la base garde déjà d'une carte, pour savoir si le lot y change quelque chose.
struct Stored {
    id: i64,
    width: i64,
    height: i64,
    links: String,
    nodes: Vec<(String, f64, f64)>,
    background: Option<(String, Vec<u8>)>,
}

async fn stored(tx: &mut db::Tx, name: &str) -> Result<Option<Stored>> {
    let row: Option<(i64, i64, i64, String)> =
        db::query_as("SELECT id, width, height, links FROM network_maps WHERE name = ?")
            .bind(name)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche de la carte")?;
    let Some((id, width, height, links)) = row else { return Ok(None) };
    let nodes: Vec<(String, f64, f64)> =
        db::query_as("SELECT node, x, y FROM network_map_nodes WHERE map_id = ? ORDER BY node")
            .bind(id)
            .fetch_all(&mut **tx)
            .await
            .context("lecture des nœuds de la carte")?;
    let background: Option<(String, Vec<u8>)> =
        db::query_as("SELECT image_type, image FROM network_map_backgrounds WHERE map_id = ?")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .context("lecture du fond de carte")?;
    Ok(Some(Stored { id, width, height, links, nodes, background }))
}

impl Stored {
    fn same_as(&self, wanted: &Resolved) -> bool {
        let mut nodes: Vec<(&str, f64, f64)> =
            wanted.input.nodes.iter().map(|p| (p.node.as_str(), p.x, p.y)).collect();
        nodes.sort_by(|a, b| a.0.cmp(b.0));
        let mut kept: Vec<(&str, f64, f64)> =
            self.nodes.iter().map(|(n, x, y)| (n.as_str(), *x, *y)).collect();
        kept.sort_by(|a, b| a.0.cmp(b.0));
        let background = match (&self.background, &wanted.background) {
            (None, None) => true,
            (Some((kind, bytes)), Some((wanted_kind, wanted_bytes))) => {
                kind == wanted_kind && bytes == wanted_bytes
            }
            _ => false,
        };
        self.width == wanted.input.width
            && self.height == wanted.input.height
            && self.links == wanted.input.links
            && kept == nodes
            && background
    }
}

/// Restaure les cartes dans la transaction de l'appelant.
pub(crate) async fn restore(
    tx: &mut db::Tx,
    docs: &[NetworkMapDoc],
    refs: &HashMap<String, i64>,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("network_maps");
    for doc in docs {
        // Un lot édité à la main ne contourne pas les contrôles de l'API.
        let resolved = match maps::resolve(doc, refs) {
            Ok(resolved) => resolved,
            Err(why) => {
                report.skipped += 1;
                report.notes.push(format!("Network map \"{}\": {why}", doc.name));
                continue;
            }
        };
        if resolved.skipped > 0 {
            report.notes.push(format!(
                "Network map \"{}\": {} device(s) are not in this instance and were left off.",
                resolved.input.name, resolved.skipped
            ));
        }
        let existing = stored(tx, &resolved.input.name).await?;
        if existing.as_ref().is_some_and(|found| found.same_as(&resolved)) {
            report.skipped += 1;
            continue;
        }
        if existing.is_none() {
            let count: i64 = db::query_scalar("SELECT COUNT(*) FROM network_maps")
                .fetch_one(&mut **tx)
                .await
                .context("décompte des cartes")?;
            if count >= MAX_MAPS {
                report.skipped += 1;
                report.notes.push(format!(
                    "Network map \"{}\": at most {MAX_MAPS} maps are kept.",
                    resolved.input.name
                ));
                continue;
            }
        }
        tx.savepoint().await?;
        let written = write(tx, existing.as_ref().map(|found| found.id), &resolved).await;
        match tx.settle(written).await? {
            Ok(()) if existing.is_some() => report.updated += 1,
            Ok(()) => report.created += 1,
            Err(error) => {
                report.refused(&format!("Network map \"{}\"", resolved.input.name), &error)
            }
        }
    }
    Ok(report)
}

async fn write(tx: &mut db::Tx, id: Option<i64>, resolved: &Resolved) -> Result<()> {
    let input = &resolved.input;
    let id = match id {
        Some(id) => {
            maps::replace(tx, id, input).await?;
            id
        }
        None => maps::insert(tx, input, "").await?,
    };
    match &resolved.background {
        Some((kind, bytes)) => {
            maps::set_background(tx, id, kind, bytes, input.width, input.height).await?;
        }
        None => {
            db::query("DELETE FROM network_map_backgrounds WHERE map_id = ?")
                .bind(id)
                .execute(&mut **tx)
                .await
                .context("suppression du fond de carte")?;
        }
    }
    Ok(())
}
