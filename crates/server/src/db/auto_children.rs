//! Moniteurs enfants créés automatiquement : réglage par moniteur parent et
//! enfants connus.
//!
//! Tables `auto_children_settings` et `auto_children` (migration 0440), tenues
//! par `api::auto_children` (dans `dumbmonit-api`) et voyageant dans la
//! sauvegarde ([`crate::backup::auto_children`]).
//!
//! Aucun doublon n'est permis par le schéma lui-même : la clé d'origine d'un
//! enfant est unique (deux cycles simultanés retombent sur la même ligne), et
//! un moniteur ne représente qu'un enfant. [`insert_link`] le dit à l'appelant
//! plutôt que d'échouer : c'est à lui de défaire ce qu'il a préparé.

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};

use crate::db::{self, Db};

/// Délai par défaut, en jours, entre la disparition d'un enfant et la
/// suppression du moniteur créé pour lui.
pub const DEFAULT_GRACE_DAYS: u32 = 7;

/// Délai le plus long accepté, en jours.
pub const MAX_GRACE_DAYS: u32 = 365;

/// Motifs ou étiquettes acceptés par liste.
pub const MAX_PATTERNS: usize = 50;

/// Longueur maximale d'un motif, d'une étiquette ou du dossier.
pub const MAX_TEXT: usize = 200;

/// Refus d'un réglage qui ne retiendrait rien.
const NO_KIND: &str = "Choose at least one kind of child: nodes, virtual machines or containers.";

/// Ce qu'un parent crée, et comment il range et nettoie ses enfants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Nœuds d'un cluster (Proxmox VE, hôtes ESXi, nœuds Kubernetes).
    pub nodes: bool,
    /// Machines virtuelles.
    pub vms: bool,
    /// Conteneurs (LXC).
    pub containers: bool,
    /// Motifs de nom acceptés (`*` et `?`, sans casse) ; vide : tous.
    pub include: Vec<String>,
    /// Motifs de nom écartés, qui l'emportent sur `include`.
    pub exclude: Vec<String>,
    /// Étiquettes de l'hyperviseur dont un invité doit porter au moins une ;
    /// vide : aucun tri. Les nœuds n'en ont pas et n'y sont pas soumis.
    pub tags: Vec<String>,
    /// Ne crée ni ne lie un invité arrêté (un enfant déjà connu qui s'arrête
    /// reste, et son moniteur dit qu'il est arrêté).
    pub running_only: bool,
    /// Jours entre la disparition d'un enfant et la suppression de son moniteur.
    pub grace_days: u32,
    /// Dossier des moniteurs créés ; vide : celui du parent.
    pub folder: String,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            nodes: true,
            vms: true,
            containers: true,
            include: Vec::new(),
            exclude: Vec::new(),
            tags: Vec::new(),
            running_only: false,
            grace_days: DEFAULT_GRACE_DAYS,
            folder: String::new(),
        }
    }
}

impl Rules {
    /// Règles nettoyées (blancs retirés, listes sans vide ni doublon), ou la
    /// raison du refus, en anglais pour l'interface.
    pub fn validated(mut self) -> std::result::Result<Self, String> {
        if self.grace_days == 0 || self.grace_days > MAX_GRACE_DAYS {
            return Err(format!("The delay before removal must be 1 to {MAX_GRACE_DAYS} days."));
        }
        for list in [&mut self.include, &mut self.exclude, &mut self.tags] {
            let mut clean: Vec<String> = Vec::new();
            // Un motif vide ne filtre rien : `include: [""]` voudrait dire « tous »
            // sans le dire. Refusé plutôt que retiré en silence.
            if list.iter().any(|item| item.trim().is_empty()) {
                return Err("A pattern or tag cannot be empty: remove the blank entry.".into());
            }
            for item in list.iter().map(|item| item.trim()) {
                if item.chars().count() > MAX_TEXT {
                    return Err(format!("A pattern or tag is longer than {MAX_TEXT} characters."));
                }
                if !clean.iter().any(|known| known.eq_ignore_ascii_case(item)) {
                    clean.push(item.to_string());
                }
            }
            if clean.len() > MAX_PATTERNS {
                return Err(format!("At most {MAX_PATTERNS} patterns or tags per list."));
            }
            *list = clean;
        }
        self.folder = self.folder.trim().to_string();
        if self.folder.chars().count() > MAX_TEXT {
            return Err(format!("The folder name is longer than {MAX_TEXT} characters."));
        }
        if !(self.nodes || self.vms || self.containers) {
            return Err(NO_KIND.into());
        }
        Ok(self)
    }
}

/// Le réglage d'un parent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    pub target_id: TargetId,
    pub enabled: bool,
    pub rules: Rules,
    /// Dernière synchronisation (UTC, sans suffixe).
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
}

fn settings_from_row(row: &db::Row) -> Result<Settings> {
    let rules: String = row.try_get("rules")?;
    Ok(Settings {
        target_id: row.try_get("target_id")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        // Une règle illisible (écrite à la main) vaut les règles par défaut,
        // et le parent reste désactivé tant qu'on ne l'a pas réenregistré.
        rules: serde_json::from_str(&rules).unwrap_or_default(),
        last_sync_at: row.try_get("last_sync_at")?,
        last_error: row.try_get("last_error")?,
    })
}

/// Le réglage d'un parent, `None` s'il n'en a jamais eu.
pub async fn get(pool: &Db, target_id: TargetId) -> Result<Option<Settings>> {
    let row = db::query(
        "SELECT target_id, enabled, rules, last_sync_at, last_error
         FROM auto_children_settings WHERE target_id = ?",
    )
    .bind(target_id)
    .fetch_optional(pool)
    .await
    .context("lecture du réglage des enfants automatiques")?;
    row.as_ref().map(settings_from_row).transpose()
}

/// Tous les réglages, actifs ou non (sauvegarde, synchronisation).
pub async fn list(pool: &Db) -> Result<Vec<Settings>> {
    let rows = db::query(
        "SELECT target_id, enabled, rules, last_sync_at, last_error
         FROM auto_children_settings ORDER BY target_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des réglages des enfants automatiques")?;
    rows.iter().map(settings_from_row).collect()
}

/// Enregistre le réglage d'un parent.
pub async fn save(pool: &Db, target_id: TargetId, enabled: bool, rules: &Rules) -> Result<()> {
    db::query(
        "INSERT INTO auto_children_settings (target_id, enabled, rules, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT (target_id) DO UPDATE SET
            enabled = excluded.enabled,
            rules = excluded.rules,
            updated_at = excluded.updated_at",
    )
    .bind(target_id)
    .bind(i64::from(enabled))
    .bind(serde_json::to_string(rules)?)
    .bind(db::now())
    .execute(pool)
    .await
    .context("enregistrement du réglage des enfants automatiques")?;
    Ok(())
}

/// Note l'issue d'une synchronisation.
pub async fn record_sync(pool: &Db, target_id: TargetId, error: Option<&str>) -> Result<()> {
    db::query(
        "UPDATE auto_children_settings SET last_sync_at = ?, last_error = ? WHERE target_id = ?",
    )
    .bind(db::now())
    .bind(error)
    .bind(target_id)
    .execute(pool)
    .await
    .context("compte rendu de synchronisation")?;
    Ok(())
}

/// Un enfant connu et le moniteur qui le représente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    pub id: i64,
    pub origin_key: String,
    /// Parent dont la synchronisation l'a trouvé (`None` : parent supprimé).
    pub source_id: Option<TargetId>,
    /// `None` : moniteur supprimé à la main, enfant écarté.
    pub target_id: Option<TargetId>,
    /// `node`, `vm` ou `container`.
    pub item_kind: String,
    pub external_name: String,
    /// Adresse donnée au moniteur à sa création (vide pour un moniteur lié).
    pub address: String,
    /// Moniteur qui existait déjà : jamais supprimé, seulement délié.
    pub adopted: bool,
    pub parent_set: Option<TargetId>,
    pub paused: bool,
    pub missing_since: Option<String>,
}

fn link_from_row(row: &db::Row) -> Result<Link> {
    Ok(Link {
        id: row.try_get("id")?,
        origin_key: row.try_get("origin_key")?,
        source_id: row.try_get("source_id")?,
        target_id: row.try_get("target_id")?,
        item_kind: row.try_get("item_kind")?,
        external_name: row.try_get("external_name")?,
        address: row.try_get("address")?,
        adopted: row.try_get::<i64, _>("adopted")? != 0,
        parent_set: row.try_get("parent_set")?,
        paused: row.try_get::<i64, _>("paused")? != 0,
        missing_since: row.try_get("missing_since")?,
    })
}

/// Tous les enfants connus.
pub async fn links(pool: &Db) -> Result<Vec<Link>> {
    let rows = db::query(
        "SELECT id, origin_key, source_id, target_id, item_kind, external_name, address,
                adopted, parent_set, paused, missing_since
         FROM auto_children ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des enfants automatiques")?;
    rows.iter().map(link_from_row).collect()
}

/// Un enfant à enregistrer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLink<'a> {
    pub origin_key: &'a str,
    pub source_id: Option<TargetId>,
    pub target_id: Option<TargetId>,
    pub item_kind: &'a str,
    pub external_name: &'a str,
    pub address: &'a str,
    pub adopted: bool,
    pub parent_set: Option<TargetId>,
    pub missing_since: Option<&'a str>,
}

/// Enregistre un enfant. Faux quand sa clé d'origine ou son moniteur est déjà
/// pris : un autre cycle est passé avant, rien n'est écrit.
pub async fn insert_link(pool: &Db, link: &NewLink<'_>) -> Result<bool> {
    let now = db::now();
    let result = db::query(
        "INSERT INTO auto_children
             (origin_key, source_id, target_id, item_kind, external_name, address, adopted,
              parent_set, missing_since, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(link.origin_key)
    .bind(link.source_id)
    .bind(link.target_id)
    .bind(link.item_kind)
    .bind(link.external_name)
    .bind(link.address)
    .bind(i64::from(link.adopted))
    .bind(link.parent_set)
    .bind(link.missing_since)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await
    .context("enregistrement d'un enfant automatique")?;
    Ok(result.rows_affected() > 0)
}

/// L'enfant est vu : nom, adresse, parent posé et parent d'origine à jour, et
/// plus marqué disparu. Faux si la ligne n'existe plus.
pub async fn touch(
    pool: &Db,
    id: i64,
    source_id: TargetId,
    external_name: &str,
    address: &str,
    parent_set: Option<TargetId>,
) -> Result<bool> {
    let result = db::query(
        "UPDATE auto_children SET source_id = ?, external_name = ?, address = ?, parent_set = ?,
                missing_since = NULL, paused = 0, updated_at = ?
         WHERE id = ?",
    )
    .bind(source_id)
    .bind(external_name)
    .bind(address)
    .bind(parent_set)
    .bind(db::now())
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour d'un enfant automatique")?;
    Ok(result.rows_affected() > 0)
}

/// Rattache une ligne existante (enfant disparu) à une nouvelle clé : la
/// machine recréée sous un autre identifiant garde son moniteur. Faux si la
/// nouvelle clé est déjà prise.
pub async fn rekey(
    pool: &Db,
    id: i64,
    origin_key: &str,
    source_id: TargetId,
    item_kind: &str,
) -> Result<bool> {
    let result = db::query(
        "UPDATE auto_children SET origin_key = ?, source_id = ?, item_kind = ?, updated_at = ?
         WHERE id = ? AND NOT EXISTS (SELECT 1 FROM auto_children o WHERE o.origin_key = ?)",
    )
    .bind(origin_key)
    .bind(source_id)
    .bind(item_kind)
    .bind(db::now())
    .bind(id)
    .bind(origin_key)
    .execute(pool)
    .await;
    match result {
        Ok(done) => Ok(done.rows_affected() > 0),
        // La contrainte d'unicité a vu passer un autre cycle entre-temps.
        Err(error) if error.as_database_error().is_some_and(|e| e.is_unique_violation()) => {
            Ok(false)
        }
        Err(error) => Err(anyhow::Error::from(error).context("nouvelle clé d'un enfant")),
    }
}

/// Marque un enfant disparu (une seule fois : la date de départ ne bouge plus)
/// et note si son moniteur a été mis en pause pour cela.
pub async fn mark_missing(pool: &Db, id: i64, paused: bool) -> Result<()> {
    db::query(
        "UPDATE auto_children SET missing_since = ?, paused = ?, updated_at = ?
         WHERE id = ? AND missing_since IS NULL",
    )
    .bind(db::now())
    .bind(i64::from(paused))
    .bind(db::now())
    .bind(id)
    .execute(pool)
    .await
    .context("enfant automatique marqué disparu")?;
    Ok(())
}

/// Oublie un enfant (son moniteur, lui, n'est pas touché ici).
pub async fn delete_link(pool: &Db, id: i64) -> Result<()> {
    db::query("DELETE FROM auto_children WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression d'un enfant automatique")?;
    Ok(())
}
