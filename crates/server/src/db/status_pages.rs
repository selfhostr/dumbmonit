//! Accès aux pages de statut, à leurs services et aux incidents annoncés.
//!
//! Le module ne connaît ni la validation ni la présentation : il lit et écrit
//! les tables, et laisse `api::status_pages` décider de ce qui est acceptable et
//! de ce qui est montré au public.

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

/// Une page telle qu'enregistrée.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct StatusPage {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub published: bool,
    pub theme: String,
    pub show_uptime_days: i64,
    pub created_at: String,
    pub updated_at: String,
    /// Teinte d'accent, parmi le jeu fermé de `api::status_pages`.
    pub accent: String,
    /// Scènes de la bannière, séparées par des virgules (voir la migration) ;
    /// servies en liste JSON.
    #[serde(serialize_with = "serialize_scenes")]
    pub scenes: String,
    /// Rythme de changement de scène, parmi le jeu fermé de `api::status_pages`.
    pub scene_rotation: String,
    /// Mode simple : ni scène, ni pigeon, ni animation (voir la migration 0047).
    pub simple: bool,
    /// Calendrier public de 90 jours (migration 0050).
    pub show_calendar: bool,
    /// Graphique public de temps de réponse par service (migration 0050).
    pub show_latency: bool,
    pub footer_text: String,
    pub homepage_url: String,
    /// Type MIME du logo déposé ; `None` : pas de logo.
    pub logo_type: Option<String>,
    /// Canal SMTP choisi pour les abonnés ; `None` : le serveur de courriel de
    /// l'instance (`notify::mail_server`), si l'abonnement est ouvert.
    pub subscribe_channel_id: Option<i64>,
    /// Base des liens des courriels, vue par l'administrateur (voir la migration).
    #[serde(skip)]
    pub link_origin: String,
    /// Domaine public : la page est servie à la racine de ce nom d'hôte
    /// (`crate::status_host`) ; `None` : seulement sous `/s/<slug>`.
    pub domain: Option<String>,
    /// Réglages de référencement (migration 0065), servis en objet JSON.
    #[serde(serialize_with = "serialize_seo")]
    pub seo: String,
    /// Mode d'accès (migration 0085) : `public`, `password` ou `users`.
    pub access_mode: String,
    /// Un mot de passe d'accès est enregistré (l'empreinte, elle, ne sort jamais).
    pub has_password: bool,
    /// Marque blanche (migration 0243) : aucune mention de DumbMonit sur la page
    /// publique ; son icône d'onglet est le logo de la page, ou aucune.
    pub hide_branding: bool,
    /// Abonnement par courriel ouvert aux visiteurs (migration 0246).
    pub subscribe_email: bool,
    /// Figure dans l'annuaire public `GET /api/public/status` (migration 0303),
    /// si la page est aussi publiée et publique.
    pub listed: bool,
}

impl StatusPage {
    /// Vrai si tout le monde peut lire la page (aucun mot de passe, aucun compte).
    pub fn is_public(&self) -> bool {
        self.access_mode == "public"
    }
}

/// Scènes de ville de la bannière. Le jeu est fermé : chaque identifiant a son
/// dessin dans `web/src/lib/components/status/scenes/` ; validé par
/// `api::status_pages`.
/// Scène d'une page créée sans liste de scènes.
pub const DEFAULT_SCENE: &str = "paris";
pub const SCENES: &[&str] = &["paris", "tokyo", "newyork", "dubai"];

/// Anciennes scènes retirées → scène conservée la plus proche. Les pages et
/// sauvegardes existantes y sont repliées (migrations 0200 et 0205, lecture,
/// import, API). Dubaï remplace le Cervin : `matterhorn` et tout ce qui s'y
/// repliait vont désormais sur `dubai`, comme le fait la migration 0205.
#[rustfmt::skip]
pub const LEGACY_SCENES: &[(&str, &str)] = &[
    ("venice", "paris"), ("london", "paris"), ("rome", "paris"), ("barcelona", "paris"),
    ("amsterdam", "paris"), ("istanbul", "paris"), ("bosphorus", "paris"), ("athens", "paris"),
    ("zeus", "paris"), ("artemis", "paris"), ("halicarnassus", "paris"), ("rhodes", "paris"),
    ("alexandria", "paris"), ("babylon", "paris"), ("marrakech", "paris"), ("cairo", "paris"),
    ("giza", "paris"), ("petra", "paris"), ("tajmahal", "paris"), ("desert", "paris"),
    ("lighthouse", "paris"), ("train", "paris"), ("arcade", "paris"), ("hamsters", "paris"),
    ("cats", "paris"),
    ("sydney", "tokyo"), ("hongkong", "tokyo"), ("kyoto", "tokyo"), ("zen", "tokyo"),
    ("greatwall", "tokyo"), ("orbit", "tokyo"), ("aquarium", "tokyo"),
    ("sanfrancisco", "newyork"), ("rio", "newyork"), ("sugarloaf", "newyork"),
    ("chichenitza", "newyork"), ("machupicchu", "newyork"), ("mars", "newyork"),
    ("matterhorn", "dubai"), ("geneva", "dubai"), ("bern", "dubai"), ("lucerne", "dubai"),
    ("chillon", "dubai"), ("chalet", "dubai"), ("reykjavik", "dubai"), ("forest", "dubai"),
    ("raclette", "dubai"),
];

/// Identifiant de scène conservé pour `id` : lui-même, ou son remplaçant si la
/// scène a été retirée ; `None` si l'identifiant est inconnu.
pub fn canonical_scene(id: &str) -> Option<&'static str> {
    if let Some(kept) = SCENES.iter().copied().find(|s| *s == id) {
        return Some(kept);
    }
    LEGACY_SCENES.iter().find(|(old, _)| *old == id).map(|(_, kept)| *kept)
}

/// Rythmes de changement de scène (plusieurs scènes seulement).
pub const SCENE_ROTATIONS: [&str; 4] = ["visit", "1m", "10m", "1h"];
/// Sépare la liste enregistrée (`tokyo,paris`) en identifiants de scène, en
/// repliant les scènes retirées sur la plus proche (sans doublon, ordre gardé).
pub fn split_scenes(csv: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let id = canonical_scene(id).unwrap_or(id);
        if !out.iter().any(|s| s == id) {
            out.push(id.to_string());
        }
    }
    out
}

fn serialize_seo<S: serde::Serializer>(json: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_some(&crate::status_seo::Seo::parse(json))
}

fn serialize_scenes<S: serde::Serializer>(csv: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(split_scenes(csv))
}

/// Colonnes lues d'une page, dans l'ordre de [`StatusPage`].
macro_rules! select_page {
    ($tail:literal) => {
        concat!(
            "SELECT id, slug, title, description, published, theme, show_uptime_days, ",
            "created_at, updated_at, accent, scenes, scene_rotation, simple, show_calendar, show_latency, footer_text, homepage_url, ",
            "logo_type, subscribe_channel_id, link_origin, domain, seo, access_mode, ",
            "(access_password_hash IS NOT NULL) AS has_password, hide_branding, subscribe_email, listed ",
            "FROM status_pages ",
            $tail
        )
    };
}

/// Champs modifiables d'une page, à la création comme à la mise à jour.
#[derive(Debug, Clone)]
pub struct StatusPageInput {
    pub slug: String,
    pub title: String,
    pub description: String,
    pub published: bool,
    pub theme: String,
    pub show_uptime_days: i64,
    pub accent: String,
    /// Scènes séparées par des virgules, déjà validées.
    pub scenes: String,
    pub scene_rotation: String,
    pub simple: bool,
    pub show_calendar: bool,
    pub show_latency: bool,
    pub footer_text: String,
    pub homepage_url: String,
    pub subscribe_channel_id: Option<i64>,
    pub link_origin: String,
    /// Déjà normalisé et validé (`status_host::normalise_domain`).
    pub domain: Option<String>,
    /// Déjà validé (`status_seo::Seo::validate`).
    pub seo: crate::status_seo::Seo,
    pub hide_branding: bool,
    pub subscribe_email: bool,
    /// Figure dans l'annuaire public (migration 0303).
    pub listed: bool,
    /// Groupes cochés, dans l'ordre ; `None` : inchangés.
    pub groups: Option<Vec<String>>,
    /// Noms publics des membres de groupes ; `None` : inchangés.
    pub group_labels: Option<Vec<GroupLabel>>,
}

/// Nom public d'une surveillance arrivée par un groupe coché.
#[derive(Debug, Clone, Serialize, serde::Deserialize, FromRow)]
pub struct GroupLabel {
    pub target_id: TargetId,
    pub label: String,
}

/// Un service affiché par une page.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PageItem {
    pub id: i64,
    pub page_id: i64,
    pub target_id: TargetId,
    pub label: String,
    pub group_name: String,
    pub position: i64,
}

#[derive(Debug, Clone)]
pub struct PageItemInput {
    pub target_id: TargetId,
    pub label: String,
    pub group_name: String,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Incident {
    pub id: i64,
    pub page_id: Option<i64>,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub severity: String,
    pub starts_at: String,
    pub ends_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct IncidentInput {
    pub page_id: Option<i64>,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub severity: String,
    pub starts_at: String,
    pub ends_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct IncidentUpdate {
    pub id: i64,
    pub incident_id: i64,
    pub status: String,
    pub body: String,
    pub created_at: String,
}

// --------------------------------------------------------------------------
// Pages
// --------------------------------------------------------------------------

pub async fn list_pages(pool: &SqlitePool) -> Result<Vec<StatusPage>> {
    sqlx::query_as(select_page!("ORDER BY title, id"))
        .fetch_all(pool)
        .await
        .context("liste des pages de statut")
}

pub async fn get_page(pool: &SqlitePool, id: i64) -> Result<Option<StatusPage>> {
    sqlx::query_as(select_page!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture d'une page de statut")
}

pub async fn get_page_by_slug(pool: &SqlitePool, slug: &str) -> Result<Option<StatusPage>> {
    sqlx::query_as(select_page!("WHERE slug = ?"))
        .bind(slug)
        .fetch_optional(pool)
        .await
        .context("lecture d'une page de statut par slug")
}

/// Crée une page. Une violation d'unicité du slug remonte telle quelle : c'est à
/// l'appelant de la traduire en conflit.
pub async fn create_page(pool: &SqlitePool, input: &StatusPageInput) -> Result<i64> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO status_pages (slug, title, description, published, theme, show_uptime_days,
             accent, scenes, scene_rotation, simple, show_calendar, show_latency, footer_text, homepage_url,
             subscribe_channel_id, link_origin, domain, seo, hide_branding, subscribe_email,
             listed)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(&input.slug)
    .bind(&input.title)
    .bind(&input.description)
    .bind(i64::from(input.published))
    .bind(&input.theme)
    .bind(input.show_uptime_days)
    .bind(&input.accent)
    .bind(&input.scenes)
    .bind(&input.scene_rotation)
    .bind(i64::from(input.simple))
    .bind(i64::from(input.show_calendar))
    .bind(i64::from(input.show_latency))
    .bind(&input.footer_text)
    .bind(&input.homepage_url)
    .bind(input.subscribe_channel_id)
    .bind(&input.link_origin)
    .bind(&input.domain)
    .bind(input.seo.to_json())
    .bind(i64::from(input.hide_branding))
    .bind(i64::from(input.subscribe_email))
    .bind(i64::from(input.listed))
    .fetch_one(pool)
    .await
    .context("création de la page de statut")?;
    if let Some(groups) = &input.groups {
        set_groups(pool, id, groups).await?;
    }
    if let Some(labels) = &input.group_labels {
        set_group_labels(pool, id, labels).await?;
    }
    Ok(id)
}

/// Empreinte Argon2id du mot de passe d'accès d'une page, si elle en a un.
pub async fn access_password_hash(pool: &SqlitePool, id: i64) -> Result<Option<String>> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT access_password_hash FROM status_pages WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("lecture du mot de passe d'accès d'une page de statut")?;
    Ok(row.and_then(|(hash,)| hash))
}

/// Fixe le mode d'accès d'une page. `hash` : `Some(Some(h))` remplace
/// l'empreinte, `Some(None)` l'efface, `None` la laisse.
pub async fn set_access(
    pool: &SqlitePool,
    id: i64,
    mode: &str,
    hash: Option<Option<&str>>,
) -> Result<bool> {
    let result = match hash {
        Some(hash) => sqlx::query(
            "UPDATE status_pages SET access_mode = ?, access_password_hash = ?,
                 updated_at = ? WHERE id = ?",
        )
        .bind(mode)
        .bind(hash)
        .bind(crate::db::now_iso_z())
        .bind(id),
        None => sqlx::query(
            "UPDATE status_pages SET access_mode = ?,
                 updated_at = ? WHERE id = ?",
        )
        .bind(mode)
        .bind(crate::db::now_iso_z())
        .bind(id),
    }
    .execute(pool)
    .await
    .context("mode d'accès de la page de statut")?;
    Ok(result.rows_affected() > 0)
}

/// Date de création du plus ancien appareil montré par la page : l'âge de ses
/// données, qui borne la fenêtre d'historique affichée.
pub async fn oldest_target_created_at(pool: &SqlitePool, page_id: i64) -> Result<Option<String>> {
    let (oldest,): (Option<String>,) = sqlx::query_as(
        "SELECT MIN(created_at) FROM targets
         WHERE id IN (SELECT target_id FROM status_page_items WHERE page_id = ?1)
            OR (group_name != ''
                AND group_name IN (SELECT group_name FROM status_page_groups WHERE page_id = ?1))",
    )
    .bind(page_id)
    .fetch_one(pool)
    .await
    .context("âge des données d'une page de statut")?;
    Ok(oldest)
}

pub async fn update_page(pool: &SqlitePool, id: i64, input: &StatusPageInput) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE status_pages SET
             slug = ?, title = ?, description = ?, published = ?, theme = ?,
             show_uptime_days = ?, accent = ?, scenes = ?, scene_rotation = ?, simple = ?,
             show_calendar = ?, show_latency = ?,
             footer_text = ?, homepage_url = ?, subscribe_channel_id = ?, link_origin = ?,
             domain = ?, seo = ?, hide_branding = ?, subscribe_email = ?, listed = ?,
             updated_at = ?
         WHERE id = ?",
    )
    .bind(&input.slug)
    .bind(&input.title)
    .bind(&input.description)
    .bind(i64::from(input.published))
    .bind(&input.theme)
    .bind(input.show_uptime_days)
    .bind(&input.accent)
    .bind(&input.scenes)
    .bind(&input.scene_rotation)
    .bind(i64::from(input.simple))
    .bind(i64::from(input.show_calendar))
    .bind(i64::from(input.show_latency))
    .bind(&input.footer_text)
    .bind(&input.homepage_url)
    .bind(input.subscribe_channel_id)
    .bind(&input.link_origin)
    .bind(&input.domain)
    .bind(input.seo.to_json())
    .bind(i64::from(input.hide_branding))
    .bind(i64::from(input.subscribe_email))
    .bind(i64::from(input.listed))
    .bind(crate::db::now_iso_z())
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour de la page de statut")?;
    if result.rows_affected() > 0 {
        if let Some(groups) = &input.groups {
            set_groups(pool, id, groups).await?;
        }
        if let Some(labels) = &input.group_labels {
            set_group_labels(pool, id, labels).await?;
        }
    }
    Ok(result.rows_affected() > 0)
}

/// Domaines publics enregistrés, avec le slug de la page qu'ils servent.
pub async fn list_domains(pool: &SqlitePool) -> Result<Vec<(String, String)>> {
    sqlx::query_as("SELECT domain, slug FROM status_pages WHERE domain IS NOT NULL")
        .fetch_all(pool)
        .await
        .context("liste des domaines des pages de statut")
}

pub async fn delete_page(pool: &SqlitePool, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM status_pages WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression de la page de statut")?;
    Ok(result.rows_affected() > 0)
}

/// Marque la page comme modifiée — appelé quand ses services changent, pour que
/// le public voie une date de mise à jour honnête.
async fn touch_page(pool: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("UPDATE status_pages SET updated_at = ? WHERE id = ?")
        .bind(crate::db::now_iso_z())
        .bind(id)
        .execute(pool)
        .await
        .context("horodatage de la page de statut")?;
    Ok(())
}

// --------------------------------------------------------------------------
// Services d'une page
// --------------------------------------------------------------------------

pub async fn list_items(pool: &SqlitePool, page_id: i64) -> Result<Vec<PageItem>> {
    sqlx::query_as(
        "SELECT id, page_id, target_id, label, group_name, position FROM status_page_items WHERE page_id = ? ORDER BY position, id"
    )
    .bind(page_id)
    .fetch_all(pool)
    .await
    .context("liste des services d'une page de statut")
}

/// Services de toutes les pages, pour la liste d'administration.
pub async fn list_all_items(pool: &SqlitePool) -> Result<Vec<PageItem>> {
    sqlx::query_as(
        "SELECT id, page_id, target_id, label, group_name, position FROM status_page_items ORDER BY page_id, position, id"
    )
    .fetch_all(pool)
    .await
    .context("liste des services des pages de statut")
}

// --------------------------------------------------------------------------
// Groupes cochés (dynamiques)
// --------------------------------------------------------------------------

/// Groupes cochés d'une page, dans l'ordre.
pub async fn list_groups(pool: &SqlitePool, page_id: i64) -> Result<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT group_name FROM status_page_groups WHERE page_id = ? ORDER BY position, group_name",
    )
    .bind(page_id)
    .fetch_all(pool)
    .await
    .context("liste des groupes d'une page de statut")?;
    Ok(rows.into_iter().map(|(name,)| name).collect())
}

/// Groupes cochés de toutes les pages, pour la liste d'administration.
pub async fn list_all_groups(pool: &SqlitePool) -> Result<Vec<(i64, String)>> {
    sqlx::query_as(
        "SELECT page_id, group_name FROM status_page_groups ORDER BY page_id, position, group_name",
    )
    .fetch_all(pool)
    .await
    .context("liste des groupes des pages de statut")
}

/// Remplace les groupes cochés d'une page.
pub async fn set_groups(pool: &SqlitePool, page_id: i64, groups: &[String]) -> Result<()> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    sqlx::query("DELETE FROM status_page_groups WHERE page_id = ?")
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .context("purge des groupes de la page")?;
    for (position, name) in groups.iter().enumerate() {
        sqlx::query(
            "INSERT INTO status_page_groups (page_id, group_name, position)
             VALUES (?, ?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(page_id)
        .bind(name)
        .bind(position as i64)
        .execute(&mut *tx)
        .await
        .context("insertion d'un groupe de page")?;
    }
    tx.commit().await.context("validation des groupes de la page")?;
    Ok(())
}

/// Noms publics des membres de groupes d'une page.
pub async fn list_group_labels(pool: &SqlitePool, page_id: i64) -> Result<Vec<GroupLabel>> {
    sqlx::query_as(
        "SELECT target_id, label FROM status_page_group_labels WHERE page_id = ? ORDER BY target_id",
    )
    .bind(page_id)
    .fetch_all(pool)
    .await
    .context("noms publics des membres de groupes")
}

/// Noms publics des membres de groupes de toutes les pages.
pub async fn list_all_group_labels(pool: &SqlitePool) -> Result<Vec<(i64, GroupLabel)>> {
    let rows: Vec<(i64, TargetId, String)> = sqlx::query_as(
        "SELECT page_id, target_id, label FROM status_page_group_labels ORDER BY page_id, target_id",
    )
    .fetch_all(pool)
    .await
    .context("noms publics des membres de groupes")?;
    Ok(rows
        .into_iter()
        .map(|(page, target_id, label)| (page, GroupLabel { target_id, label }))
        .collect())
}

/// Remplace les noms publics des membres de groupes ; une surveillance qui
/// n'existe plus est ignorée.
pub async fn set_group_labels(
    pool: &SqlitePool,
    page_id: i64,
    labels: &[GroupLabel],
) -> Result<()> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    sqlx::query("DELETE FROM status_page_group_labels WHERE page_id = ?")
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .context("purge des noms publics")?;
    for entry in labels {
        sqlx::query(
            "INSERT INTO status_page_group_labels (page_id, target_id, label)
             SELECT ?, id, ? FROM targets WHERE id = ?
             ON CONFLICT (page_id, target_id) DO UPDATE SET label = excluded.label",
        )
        .bind(page_id)
        .bind(&entry.label)
        .bind(entry.target_id)
        .execute(&mut *tx)
        .await
        .context("insertion d'un nom public")?;
    }
    tx.commit().await.context("validation des noms publics")?;
    Ok(())
}

/// Une surveillance membre d'un groupe coché.
#[derive(Debug, Clone, FromRow)]
pub struct GroupMember {
    pub target_id: TargetId,
    pub name: String,
    pub group_name: String,
    /// Nom public choisi pour cette page ; vide : le nom de la surveillance.
    pub public_label: String,
}

/// Services effectivement montrés : ceux choisis un à un, puis les membres
/// *actuels* des groupes cochés. Lu à chaque fois : une surveillance ajoutée
/// au groupe apparaît, une retirée disparaît.
pub async fn effective_items(pool: &SqlitePool, page_id: i64) -> Result<Vec<PageItem>> {
    let explicit = list_items(pool, page_id).await?;
    let groups = list_groups(pool, page_id).await?;
    if groups.is_empty() {
        return Ok(explicit);
    }
    let members: Vec<GroupMember> = sqlx::query_as(
        "SELECT t.id AS target_id, t.name, t.group_name,
                COALESCE(l.label, '') AS public_label
         FROM targets t
         LEFT JOIN status_page_group_labels l ON l.page_id = ?1 AND l.target_id = t.id
         WHERE t.group_name != ''
           AND t.group_name IN (SELECT group_name FROM status_page_groups WHERE page_id = ?1)
         ORDER BY t.position, t.id",
    )
    .bind(page_id)
    .fetch_all(pool)
    .await
    .context("membres des groupes d'une page de statut")?;
    Ok(merge_items(page_id, explicit, &groups, &members))
}

/// Fusionne services choisis et membres de groupes, sans doublon.
///
/// Un service choisi un à un garde son libellé ; s'il n'a pas de groupe à lui
/// et appartient à un groupe coché, il s'affiche sous ce groupe. Les membres
/// viennent ensuite, groupe par groupe dans l'ordre des cases cochées.
pub fn merge_items(
    page_id: i64,
    explicit: Vec<PageItem>,
    groups: &[String],
    members: &[GroupMember],
) -> Vec<PageItem> {
    let folder_of: std::collections::HashMap<TargetId, &str> =
        members.iter().map(|member| (member.target_id, member.group_name.as_str())).collect();
    let mut seen: std::collections::HashSet<TargetId> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(explicit.len() + members.len());
    for mut item in explicit {
        if !seen.insert(item.target_id) {
            continue;
        }
        if item.group_name.is_empty()
            && let Some(folder) = folder_of.get(&item.target_id)
        {
            item.group_name = (*folder).to_string();
        }
        out.push(item);
    }
    for group in groups {
        for member in members.iter().filter(|member| &member.group_name == group) {
            if !seen.insert(member.target_id) {
                continue;
            }
            out.push(PageItem {
                id: 0,
                page_id,
                target_id: member.target_id,
                label: if member.public_label.trim().is_empty() {
                    member.name.clone()
                } else {
                    member.public_label.trim().to_string()
                },
                group_name: member.group_name.clone(),
                position: out.len() as i64,
            });
        }
    }
    out
}

/// Remplace d'un bloc les services d'une page, dans l'ordre donné.
///
/// Tout ou rien : une cible inconnue fait échouer la transaction entière, et la
/// page garde alors sa liste précédente.
pub async fn set_items(pool: &SqlitePool, page_id: i64, items: &[PageItemInput]) -> Result<()> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    sqlx::query("DELETE FROM status_page_items WHERE page_id = ?")
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .context("purge des services de la page")?;
    for (position, item) in items.iter().enumerate() {
        sqlx::query(
            "INSERT INTO status_page_items (page_id, target_id, label, group_name, position)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(page_id)
        .bind(item.target_id)
        .bind(&item.label)
        .bind(&item.group_name)
        .bind(position as i64)
        .execute(&mut *tx)
        .await
        .context("insertion d'un service de page")?;
    }
    sqlx::query("UPDATE status_pages SET updated_at = ? WHERE id = ?")
        .bind(crate::db::now_iso_z())
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .context("horodatage de la page de statut")?;
    tx.commit().await.context("validation des services de la page")?;
    Ok(())
}

// --------------------------------------------------------------------------
// Incidents
// --------------------------------------------------------------------------

pub async fn list_incidents(pool: &SqlitePool) -> Result<Vec<Incident>> {
    sqlx::query_as(
        "SELECT id, page_id, title, kind, status, severity, starts_at, ends_at, created_at, updated_at FROM incidents ORDER BY starts_at DESC, id DESC"
    )
    .fetch_all(pool)
    .await
    .context("liste des incidents")
}

/// Incidents visibles par une page : les siens et ceux qui valent pour toutes,
/// ouverts ou terminés depuis `since` (horodatage au format de la base).
pub async fn incidents_for_page(
    pool: &SqlitePool,
    page_id: i64,
    since: &str,
) -> Result<Vec<Incident>> {
    sqlx::query_as(
        "SELECT id, page_id, title, kind, status, severity, starts_at, ends_at, created_at, updated_at FROM incidents
         WHERE (page_id IS NULL OR page_id = ?)
           AND (ends_at IS NULL OR ends_at >= ? OR starts_at >= ?)
         ORDER BY starts_at DESC, id DESC"
    )
    .bind(page_id)
    .bind(since)
    .bind(since)
    .fetch_all(pool)
    .await
    .context("incidents d'une page de statut")
}

/// Annonces terminées avant un curseur `(fin, id)`, les plus récentes d'abord :
/// la suite de la liste des incidents passés d'une page. `limit` lignes au plus.
pub async fn older_incidents_for_page(
    pool: &SqlitePool,
    page_id: i64,
    before_end: &str,
    before_id: i64,
    limit: i64,
) -> Result<Vec<Incident>> {
    sqlx::query_as(
        "SELECT id, page_id, title, kind, status, severity, starts_at, ends_at, created_at, updated_at FROM incidents
         WHERE (page_id IS NULL OR page_id = ?1)
           AND ends_at IS NOT NULL
           AND (ends_at < ?2 OR (ends_at = ?2 AND id < ?3))
         ORDER BY ends_at DESC, id DESC
         LIMIT ?4"
    )
    .bind(page_id)
    .bind(before_end)
    .bind(before_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .context("incidents plus anciens d'une page de statut")
}

pub async fn get_incident(pool: &SqlitePool, id: i64) -> Result<Option<Incident>> {
    sqlx::query_as("SELECT id, page_id, title, kind, status, severity, starts_at, ends_at, created_at, updated_at FROM incidents WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture d'un incident")
}

pub async fn create_incident(pool: &SqlitePool, input: &IncidentInput) -> Result<i64> {
    create_incident_with_thread(pool, input, &[]).await
}

/// Un message du fil d'une annonce créée d'un bloc.
#[derive(Debug, Clone)]
pub struct ThreadEntry {
    pub status: String,
    pub body: String,
    /// Date du message, format de la base.
    pub at: String,
}

/// Crée une annonce et son fil dans une même transaction : une saisie
/// d'historique est enregistrée entière ou pas du tout.
pub async fn create_incident_with_thread(
    pool: &SqlitePool,
    input: &IncidentInput,
    thread: &[ThreadEntry],
) -> Result<i64> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO incidents (page_id, title, kind, status, severity, starts_at, ends_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         RETURNING id",
    )
    .bind(input.page_id)
    .bind(&input.title)
    .bind(&input.kind)
    .bind(&input.status)
    .bind(&input.severity)
    .bind(&input.starts_at)
    .bind(&input.ends_at)
    .fetch_one(&mut *tx)
    .await
    .context("création de l'incident")?;
    for entry in thread {
        sqlx::query(
            "INSERT INTO incident_updates (incident_id, status, body, created_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&entry.status)
        .bind(&entry.body)
        .bind(&entry.at)
        .execute(&mut *tx)
        .await
        .context("ajout au fil de l'incident")?;
    }
    tx.commit().await.context("validation de l'incident")?;
    if let Some(page_id) = input.page_id {
        touch_page(pool, page_id).await?;
    }
    Ok(id)
}

pub async fn update_incident(pool: &SqlitePool, id: i64, input: &IncidentInput) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE incidents SET
             page_id = ?, title = ?, kind = ?, status = ?, severity = ?, starts_at = ?,
             ends_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(input.page_id)
    .bind(&input.title)
    .bind(&input.kind)
    .bind(&input.status)
    .bind(&input.severity)
    .bind(&input.starts_at)
    .bind(&input.ends_at)
    .bind(crate::db::now_iso_z())
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour de l'incident")?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete_incident(pool: &SqlitePool, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM incidents WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression de l'incident")?;
    Ok(result.rows_affected() > 0)
}

pub async fn list_updates(pool: &SqlitePool, incident_id: i64) -> Result<Vec<IncidentUpdate>> {
    sqlx::query_as(
        "SELECT id, incident_id, status, body, created_at FROM incident_updates
         WHERE incident_id = ? ORDER BY created_at, id",
    )
    .bind(incident_id)
    .fetch_all(pool)
    .await
    .context("fil d'un incident")
}

/// Fils de tous les incidents donnés.
///
/// Les incidents visibles sur une page se comptent en dizaines au plus : une
/// requête par incident reste dérisoire, et évite d'assembler du SQL à la volée.
pub async fn list_updates_for(
    pool: &SqlitePool,
    incident_ids: &[i64],
) -> Result<Vec<IncidentUpdate>> {
    let mut all = Vec::new();
    for &id in incident_ids {
        all.extend(list_updates(pool, id).await?);
    }
    Ok(all)
}

/// Ajoute un message au fil et fait passer l'incident au statut correspondant.
///
/// `ends_at` n'est posé que pour une fin (résolu, terminé) et seulement s'il
/// était vide : une maintenance garde sa fin prévue.
pub async fn add_update(
    pool: &SqlitePool,
    incident_id: i64,
    status: &str,
    body: &str,
    closes: bool,
) -> Result<IncidentUpdate> {
    add_update_at(pool, incident_id, status, body, closes, None).await
}

/// Comme [`add_update`], à une date donnée (format de la base) : saisie d'un
/// historique. Le statut de l'annonce suit alors le message *le plus récent* du
/// fil, pas le dernier saisi ; la fin, si l'annonce n'en avait pas, est la date
/// du message de clôture.
pub async fn add_update_at(
    pool: &SqlitePool,
    incident_id: i64,
    status: &str,
    body: &str,
    closes: bool,
    at: Option<&str>,
) -> Result<IncidentUpdate> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    let update: IncidentUpdate = sqlx::query_as(
        "INSERT INTO incident_updates (incident_id, status, body, created_at)
         VALUES (?, ?, ?, COALESCE(?, ?))
         RETURNING id, incident_id, status, body, created_at",
    )
    .bind(incident_id)
    .bind(status)
    .bind(body)
    .bind(at)
    .bind(crate::db::now_iso_z())
    .fetch_one(&mut *tx)
    .await
    .context("ajout au fil de l'incident")?;
    sqlx::query(
        "UPDATE incidents SET updated_at = ?2,
             status = (SELECT status FROM incident_updates WHERE incident_id = ?1
                       ORDER BY created_at DESC, id DESC LIMIT 1)
         WHERE id = ?1",
    )
    .bind(incident_id)
    .bind(crate::db::now_iso_z())
    .execute(&mut *tx)
    .await
    .context("changement de statut de l'incident")?;
    if closes {
        sqlx::query("UPDATE incidents SET ends_at = COALESCE(ends_at, ?2) WHERE id = ?1")
            .bind(incident_id)
            .bind(&update.created_at)
            .execute(&mut *tx)
            .await
            .context("fin de l'incident")?;
    }
    tx.commit().await.context("validation du fil de l'incident")?;
    Ok(update)
}

// --------------------------------------------------------------------------
// Logo
// --------------------------------------------------------------------------

/// Enregistre (ou efface, avec `None`) le type du logo et date la page : le
/// document public porte cette date, qui sert aussi à invalider le cache du logo.
pub async fn set_logo_type(pool: &SqlitePool, id: i64, logo_type: Option<&str>) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE status_pages SET logo_type = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(logo_type)
    .bind(crate::db::now_iso_z())
    .bind(id)
    .execute(pool)
    .await
    .context("logo de la page de statut")?;
    Ok(result.rows_affected() > 0)
}

// --------------------------------------------------------------------------
// Abonnés
// --------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Subscriber {
    pub id: i64,
    pub page_id: i64,
    /// Destination de l'abonné, quel que soit son canal : adresse, numéro E.164
    /// ou URL (voir `kind`).
    pub email: String,
    /// Jamais renvoyé par l'API : il vaut désabonnement.
    #[serde(skip)]
    pub token: String,
    pub confirmed_at: Option<String>,
    pub created_at: String,
    /// `email`, `sms`, `webhook` ou `slack`.
    pub kind: String,
    /// Identifiants d'équipement suivis (JSON) ; `None` : tous.
    #[serde(skip)]
    pub components: Option<String>,
    /// Secret HMAC du webhook, chiffré.
    #[serde(skip)]
    pub secret: Option<Vec<u8>>,
    #[serde(skip)]
    pub code_hash: Option<String>,
    #[serde(skip)]
    pub code_attempts: i64,
}

impl Subscriber {
    /// Services suivis ; `None` : tous.
    pub fn component_ids(&self) -> Option<Vec<i64>> {
        self.components.as_deref().and_then(|raw| serde_json::from_str(raw).ok())
    }
}

/// Colonnes lues d'un abonné, dans l'ordre de [`Subscriber`].
macro_rules! select_subscriber {
    ($tail:literal) => {
        concat!(
            "SELECT id, page_id, email, token, confirmed_at, created_at, kind, components, ",
            "secret, code_hash, code_attempts FROM status_subscribers ",
            $tail
        )
    };
}

pub async fn list_subscribers(pool: &SqlitePool, page_id: i64) -> Result<Vec<Subscriber>> {
    sqlx::query_as(select_subscriber!("WHERE page_id = ? ORDER BY email"))
        .bind(page_id)
        .fetch_all(pool)
        .await
        .context("liste des abonnés")
}

/// Abonnés confirmés d'une page : ceux qui reçoivent les annonces.
pub async fn confirmed_subscribers(pool: &SqlitePool, page_id: i64) -> Result<Vec<Subscriber>> {
    sqlx::query_as(select_subscriber!("WHERE page_id = ? AND confirmed_at IS NOT NULL ORDER BY id"))
        .bind(page_id)
        .fetch_all(pool)
        .await
        .context("abonnés confirmés")
}

pub async fn count_subscribers(pool: &SqlitePool, page_id: i64) -> Result<i64> {
    let (count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM status_subscribers WHERE page_id = ?")
            .bind(page_id)
            .fetch_one(pool)
            .await
            .context("compte des abonnés")?;
    Ok(count)
}

pub async fn find_subscriber(
    pool: &SqlitePool,
    page_id: i64,
    email: &str,
) -> Result<Option<Subscriber>> {
    sqlx::query_as(select_subscriber!("WHERE page_id = ? AND email = ?"))
        .bind(page_id)
        .bind(email)
        .fetch_optional(pool)
        .await
        .context("recherche d'un abonné")
}

pub async fn subscriber_by_token(
    pool: &SqlitePool,
    page_id: i64,
    token: &str,
) -> Result<Option<Subscriber>> {
    sqlx::query_as(select_subscriber!("WHERE page_id = ? AND token = ?"))
        .bind(page_id)
        .bind(token)
        .fetch_optional(pool)
        .await
        .context("abonné par jeton")
}

/// Données d'une demande d'abonnement non confirmée.
pub struct PendingSubscriber<'a> {
    pub page_id: i64,
    pub kind: &'a str,
    pub destination: &'a str,
    pub token: &'a str,
    pub components: Option<&'a str>,
    pub secret: Option<&'a [u8]>,
    pub code_hash: Option<&'a str>,
}

/// Crée un abonné non confirmé, ou renouvelle le jeton et la date d'une demande
/// restée sans confirmation.
pub async fn upsert_pending_subscriber(
    pool: &SqlitePool,
    pending: &PendingSubscriber<'_>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO status_subscribers
             (page_id, email, token, kind, components, secret, code_hash)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (page_id, email) DO UPDATE SET
             token = excluded.token,
             kind = excluded.kind,
             components = excluded.components,
             secret = excluded.secret,
             code_hash = excluded.code_hash,
             code_attempts = 0,
             created_at = ?
         WHERE status_subscribers.confirmed_at IS NULL",
    )
    .bind(pending.page_id)
    .bind(pending.destination)
    .bind(pending.token)
    .bind(pending.kind)
    .bind(pending.components)
    .bind(pending.secret)
    .bind(pending.code_hash)
    .bind(crate::db::now_iso_z())
    .execute(pool)
    .await
    .context("enregistrement d'un abonné")?;
    Ok(())
}

/// Compte un essai de code SMS et rend le nombre d'essais déjà faits avant lui.
pub async fn bump_code_attempts(pool: &SqlitePool, id: i64) -> Result<i64> {
    let (before,): (i64,) = sqlx::query_as(
        "UPDATE status_subscribers SET code_attempts = code_attempts + 1 WHERE id = ?
         RETURNING code_attempts - 1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .context("essais de code")?;
    Ok(before)
}

pub async fn confirm_subscriber(pool: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE status_subscribers
         SET confirmed_at = COALESCE(confirmed_at, ?),
             code_hash = NULL
         WHERE id = ?",
    )
    .bind(crate::db::now_iso_z())
    .bind(id)
    .execute(pool)
    .await
    .context("confirmation d'un abonné")?;
    Ok(())
}

pub async fn delete_subscriber(pool: &SqlitePool, page_id: i64, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM status_subscribers WHERE page_id = ? AND id = ?")
        .bind(page_id)
        .bind(id)
        .execute(pool)
        .await
        .context("suppression d'un abonné")?;
    Ok(result.rows_affected() > 0)
}

/// Oublie les demandes jamais confirmées plus anciennes que `before` : une
/// adresse saisie par un tiers ne reste pas en base.
pub async fn purge_unconfirmed(pool: &SqlitePool, before: &str) -> Result<u64> {
    let result =
        sqlx::query("DELETE FROM status_subscribers WHERE confirmed_at IS NULL AND created_at < ?")
            .bind(before)
            .execute(pool)
            .await
            .context("purge des abonnés non confirmés")?;
    Ok(result.rows_affected())
}

// --------------------------------------------------------------------------
// Canaux d'abonnement d'une page, services d'une annonce, file d'envoi
// --------------------------------------------------------------------------

/// Canaux d'abonnement ouverts sur une page, hors courriel (réglé par
/// `subscribe_channel_id`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubscriptionChannels {
    pub sms_channel_id: Option<i64>,
    pub webhook: bool,
    pub slack: bool,
}

pub async fn subscription_channels(
    pool: &SqlitePool,
    page_id: i64,
) -> Result<SubscriptionChannels> {
    let row: Option<(Option<i64>, i64, i64)> = sqlx::query_as(
        "SELECT subscribe_sms_channel_id, subscribe_webhook, subscribe_slack
         FROM status_pages WHERE id = ?",
    )
    .bind(page_id)
    .fetch_optional(pool)
    .await
    .context("canaux d'abonnement")?;
    Ok(row
        .map(|(sms_channel_id, webhook, slack)| SubscriptionChannels {
            sms_channel_id,
            webhook: webhook != 0,
            slack: slack != 0,
        })
        .unwrap_or_default())
}

pub async fn set_subscription_channels(
    pool: &SqlitePool,
    page_id: i64,
    channels: &SubscriptionChannels,
) -> Result<()> {
    sqlx::query(
        "UPDATE status_pages SET subscribe_sms_channel_id = ?, subscribe_webhook = ?,
             subscribe_slack = ? WHERE id = ?",
    )
    .bind(channels.sms_channel_id)
    .bind(i64::from(channels.webhook))
    .bind(i64::from(channels.slack))
    .bind(page_id)
    .execute(pool)
    .await
    .context("enregistrement des canaux d'abonnement")?;
    Ok(())
}

/// Services touchés par une annonce ; vide : toute la page.
pub async fn incident_components(pool: &SqlitePool, incident_id: i64) -> Result<Vec<i64>> {
    sqlx::query_scalar(
        "SELECT target_id FROM incident_components WHERE incident_id = ? ORDER BY target_id",
    )
    .bind(incident_id)
    .fetch_all(pool)
    .await
    .context("services d'une annonce")
}

/// Toutes les liaisons annonce → équipement.
pub async fn incident_component_rows(pool: &SqlitePool) -> Result<Vec<(i64, i64)>> {
    sqlx::query_as("SELECT incident_id, target_id FROM incident_components ORDER BY target_id")
        .fetch_all(pool)
        .await
        .context("services des annonces")
}

pub async fn set_incident_components(
    pool: &SqlitePool,
    incident_id: i64,
    targets: &[i64],
) -> Result<()> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    sqlx::query("DELETE FROM incident_components WHERE incident_id = ?")
        .bind(incident_id)
        .execute(&mut *tx)
        .await
        .context("services d'une annonce")?;
    for target in targets {
        sqlx::query(
            "INSERT INTO incident_components (incident_id, target_id)
             SELECT ?, id FROM targets WHERE id = ?
             ON CONFLICT DO NOTHING",
        )
        .bind(incident_id)
        .bind(target)
        .execute(&mut *tx)
        .await
        .context("services d'une annonce")?;
    }
    tx.commit().await.context("validation des services d'une annonce")?;
    Ok(())
}

/// Une ligne de la file d'envoi.
#[derive(Debug, Clone, FromRow)]
pub struct Delivery {
    pub id: i64,
    pub subscriber_id: i64,
    pub payload: String,
    pub attempts: i64,
}

pub async fn enqueue_delivery(pool: &SqlitePool, subscriber_id: i64, payload: &str) -> Result<()> {
    sqlx::query("INSERT INTO status_deliveries (subscriber_id, payload) VALUES (?, ?)")
        .bind(subscriber_id)
        .bind(payload)
        .execute(pool)
        .await
        .context("mise en file d'un envoi")?;
    Ok(())
}

/// Envois à tenter maintenant, les plus anciens d'abord.
pub async fn due_deliveries(pool: &SqlitePool, now: &str, limit: i64) -> Result<Vec<Delivery>> {
    sqlx::query_as(
        "SELECT id, subscriber_id, payload, attempts FROM status_deliveries
         WHERE next_attempt_at <= ? ORDER BY id LIMIT ?",
    )
    .bind(now)
    .bind(limit)
    .fetch_all(pool)
    .await
    .context("file d'envoi")
}

pub async fn finish_delivery(pool: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM status_deliveries WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("fin d'un envoi")?;
    Ok(())
}

pub async fn retry_delivery(pool: &SqlitePool, id: i64, next_attempt_at: &str) -> Result<()> {
    sqlx::query(
        "UPDATE status_deliveries SET attempts = attempts + 1, next_attempt_at = ? WHERE id = ?",
    )
    .bind(next_attempt_at)
    .bind(id)
    .execute(pool)
    .await
    .context("report d'un envoi")?;
    Ok(())
}

pub async fn subscriber_by_id(pool: &SqlitePool, id: i64) -> Result<Option<Subscriber>> {
    sqlx::query_as(select_subscriber!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture d'un abonné")
}

// --------------------------------------------------------------------------
// Post-mortems
// --------------------------------------------------------------------------

/// Une étape de la chronologie d'un post-mortem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineEntry {
    /// Horodatage UTC (`%Y-%m-%dT%H:%M:%SZ`).
    pub at: String,
    pub text: String,
}

/// Une action décidée après l'incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

/// Le post-mortem d'un incident (migration 0261).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Postmortem {
    pub incident_id: i64,
    pub summary: String,
    pub impact: String,
    pub root_cause: String,
    pub timeline: Vec<TimelineEntry>,
    pub actions: Vec<ActionItem>,
    pub published: bool,
    pub published_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Post-mortem validé, prêt à être écrit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostmortemInput {
    pub summary: String,
    pub impact: String,
    pub root_cause: String,
    pub timeline: Vec<TimelineEntry>,
    pub actions: Vec<ActionItem>,
    pub published: bool,
}

const SELECT_POSTMORTEM: &str = "SELECT incident_id, summary, impact, root_cause, timeline, \
                                 actions, published, published_at, created_at, updated_at \
                                 FROM incident_postmortems";

fn postmortem_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Postmortem> {
    use sqlx::Row;
    let timeline: String = row.try_get("timeline")?;
    let actions: String = row.try_get("actions")?;
    Ok(Postmortem {
        incident_id: row.try_get("incident_id")?,
        summary: row.try_get("summary")?,
        impact: row.try_get("impact")?,
        root_cause: row.try_get("root_cause")?,
        timeline: serde_json::from_str(&timeline).unwrap_or_default(),
        actions: serde_json::from_str(&actions).unwrap_or_default(),
        published: row.try_get::<i64, _>("published")? != 0,
        published_at: row.try_get("published_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn get_postmortem(pool: &SqlitePool, incident_id: i64) -> Result<Option<Postmortem>> {
    let row =
        sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT_POSTMORTEM} WHERE incident_id = ?")))
            .bind(incident_id)
            .fetch_optional(pool)
            .await
            .context("lecture d'un post-mortem")?;
    row.as_ref().map(postmortem_from_row).transpose()
}

/// Les post-mortems de plusieurs incidents, par incident.
pub async fn postmortems_for(
    pool: &SqlitePool,
    incident_ids: &[i64],
) -> Result<std::collections::HashMap<i64, Postmortem>> {
    let mut found = std::collections::HashMap::new();
    for &id in incident_ids {
        if let Some(postmortem) = get_postmortem(pool, id).await? {
            found.insert(id, postmortem);
        }
    }
    Ok(found)
}

/// Crée ou remplace le post-mortem d'un incident. La date de publication est
/// posée à la première publication, gardée tant qu'il reste publié, effacée
/// quand il repasse en brouillon.
pub async fn save_postmortem(
    pool: &SqlitePool,
    incident_id: i64,
    input: &PostmortemInput,
) -> Result<()> {
    let now = crate::db::now_iso_z();
    sqlx::query(
        "INSERT INTO incident_postmortems
             (incident_id, summary, impact, root_cause, timeline, actions, published, published_at)
         VALUES (?, ?, ?, ?, ?, ?, ?,
                 CASE WHEN ? THEN ? END)
         ON CONFLICT (incident_id) DO UPDATE SET
             summary = excluded.summary,
             impact = excluded.impact,
             root_cause = excluded.root_cause,
             timeline = excluded.timeline,
             actions = excluded.actions,
             published = excluded.published,
             published_at = CASE
                 WHEN excluded.published = 0 THEN NULL
                 WHEN incident_postmortems.published = 1 THEN incident_postmortems.published_at
                 ELSE excluded.published_at
             END,
             updated_at = ?",
    )
    .bind(incident_id)
    .bind(&input.summary)
    .bind(&input.impact)
    .bind(&input.root_cause)
    .bind(serde_json::to_string(&input.timeline)?)
    .bind(serde_json::to_string(&input.actions)?)
    .bind(input.published)
    .bind(input.published)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await
    .context("enregistrement d'un post-mortem")?;
    Ok(())
}

/// Tous les post-mortems publiés, par incident (la page publique en filtre
/// ensuite les siens).
pub async fn published_postmortems(
    pool: &SqlitePool,
) -> Result<std::collections::HashMap<i64, Postmortem>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT_POSTMORTEM} WHERE published = 1")))
        .fetch_all(pool)
        .await
        .context("lecture des post-mortems publiés")?;
    rows.iter().map(|row| postmortem_from_row(row).map(|p| (p.incident_id, p))).collect()
}

pub async fn delete_postmortem(pool: &SqlitePool, incident_id: i64) -> Result<bool> {
    let done = sqlx::query("DELETE FROM incident_postmortems WHERE incident_id = ?")
        .bind(incident_id)
        .execute(pool)
        .await
        .context("suppression d'un post-mortem")?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(target_id: TargetId, label: &str, group: &str) -> PageItem {
        PageItem {
            id: 1,
            page_id: 7,
            target_id,
            label: label.into(),
            group_name: group.into(),
            position: 0,
        }
    }

    fn member(target_id: TargetId, name: &str, group: &str) -> GroupMember {
        GroupMember {
            target_id,
            name: name.into(),
            group_name: group.into(),
            public_label: String::new(),
        }
    }

    #[test]
    fn group_members_follow_the_group_and_are_not_duplicated() {
        let groups = vec!["Rack".to_string()];
        let members = vec![member(1, "NAS", "Rack"), member(2, "Switch", "Rack")];
        // Le NAS est aussi coché seul, avec son propre libellé.
        let merged = merge_items(7, vec![item(1, "Storage", "")], &groups, &members);
        assert_eq!(merged.len(), 2, "une seule ligne par surveillance");
        assert_eq!((merged[0].target_id, merged[0].label.as_str()), (1, "Storage"));
        assert_eq!(merged[0].group_name, "Rack", "il s'affiche sous le groupe");
        assert_eq!((merged[1].target_id, merged[1].label.as_str()), (2, "Switch"));
        assert_eq!(merged[1].group_name, "Rack");
    }

    #[test]
    fn a_group_member_shows_its_public_name_not_the_private_one() {
        let groups = vec!["Rack".to_string()];
        let mut named = member(1, "SRV-CRM01", "Rack");
        named.public_label = " Customer portal ".into();
        let merged = merge_items(7, vec![], &groups, &[named, member(2, "SRV-DB02", "Rack")]);
        assert_eq!(merged[0].label, "Customer portal");
        assert_eq!(merged[1].label, "SRV-DB02", "no public name: the monitor name");
    }

    #[test]
    fn an_own_group_name_is_kept_and_a_removed_member_disappears() {
        let groups = vec!["Rack".to_string()];
        let members = vec![member(1, "NAS", "Rack")];
        let merged = merge_items(7, vec![item(1, "NAS", "Storage")], &groups, &members);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].group_name, "Storage");
        // Le groupe n'a plus de membres : seul le choix individuel reste.
        assert_eq!(merge_items(7, vec![item(1, "NAS", "")], &groups, &[]).len(), 1);
        assert!(merge_items(7, vec![], &groups, &[]).is_empty());
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;

    #[test]
    fn every_legacy_scene_folds_onto_a_kept_one() {
        for (old, kept) in LEGACY_SCENES {
            assert!(SCENES.contains(kept), "{old} -> {kept} is not a kept scene");
            assert!(!SCENES.contains(old), "{old} is both kept and retired");
            assert_eq!(canonical_scene(old), Some(*kept));
        }
        assert_eq!(canonical_scene("atlantis"), None);
    }

    #[test]
    fn split_scenes_folds_and_drops_duplicates_keeping_order() {
        assert_eq!(split_scenes("venice, tokyo,london,kyoto"), vec!["paris", "tokyo"]);
        assert_eq!(split_scenes("chalet,newyork"), vec!["dubai", "newyork"]);
        // Le Cervin est retiré au profit de Dubaï ; Dubaï n'est plus replié sur Tokyo.
        assert_eq!(split_scenes("matterhorn,dubai,tokyo"), vec!["dubai", "tokyo"]);
        assert_eq!(canonical_scene("dubai"), Some("dubai"));
        assert!(split_scenes("").is_empty());
    }
}
