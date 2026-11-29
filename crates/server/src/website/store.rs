//! Ce que le collecteur `website` garde en base : la référence des
//! métadonnées, le dernier résultat, le cache `robots.txt` / plan de site et
//! l'historique des changements confirmés.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;
use sqlx::FromRow;

use super::changes::{Change, Tracker};

use crate::db::{self, Db};

/// Changements gardés par cible.
pub const KEEP_CHANGES: i64 = 200;

#[derive(Debug, Clone, FromRow)]
pub struct StateRow {
    pub fingerprint: String,
    pub tracker: String,
    pub changed_at: String,
    pub last_probe: Option<String>,
    pub last_probe_at: Option<String>,
    pub last_error: Option<String>,
    pub robots_checked_at: Option<String>,
    /// Âge de la lecture de `robots.txt`, en secondes (calculé après lecture).
    #[sqlx(skip)]
    pub robots_age: Option<i64>,
    pub robots_blocks_all: Option<bool>,
    pub sitemap_ok: Option<bool>,
    /// Dernière comparaison des métadonnées.
    pub changes_checked_at: Option<String>,
    /// Son âge, en secondes (calculé après lecture).
    #[sqlx(skip)]
    pub check_age: Option<i64>,
}

impl StateRow {
    pub fn tracker(&self) -> Tracker {
        serde_json::from_str(&self.tracker).unwrap_or_default()
    }

    /// Champ → date du dernier changement confirmé.
    pub fn changed_at(&self) -> BTreeMap<String, String> {
        serde_json::from_str(&self.changed_at).unwrap_or_default()
    }
}

pub async fn state(pool: &Db, target: TargetId) -> Result<Option<StateRow>> {
    let row: Option<StateRow> = db::query_as(
        "SELECT fingerprint, tracker, changed_at, last_probe, last_probe_at, last_error,
                robots_checked_at, (robots_blocks_all <> 0) AS robots_blocks_all,
                (sitemap_ok <> 0) AS sitemap_ok, changes_checked_at
         FROM website_state WHERE target_id = ?",
    )
    .bind(target)
    .fetch_optional(pool)
    .await
    .context("lecture de l'état du site")?;
    Ok(row.map(|mut row| {
        row.robots_age = crate::db::seconds_since(row.robots_checked_at.as_deref());
        row.check_age = crate::db::seconds_since(row.changes_checked_at.as_deref());
        row
    }))
}

/// Ce qu'une lecture réussie enregistre.
pub struct Saved<'a> {
    pub fingerprint: &'a str,
    pub tracker: &'a Tracker,
    pub changes: &'a [Change],
    pub last_probe: &'a str,
    /// `Some` quand `robots.txt` et le plan de site viennent d'être relus.
    pub robots: Option<(bool, bool)>,
    /// Les métadonnées ont été comparées à la référence (sonde de
    /// changement) ; sinon `tracker` est rendu tel quel.
    pub checked: bool,
}

/// Enregistre une lecture et ses changements, d'un bloc.
pub async fn save(pool: &Db, target: TargetId, saved: Saved<'_>) -> Result<()> {
    let mut tx = pool.begin().await?;
    let mut changed_at: BTreeMap<String, String> =
        db::query_scalar::<String>("SELECT changed_at FROM website_state WHERE target_id = ?")
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    let now = crate::db::now();
    if !saved.changes.is_empty() {
        for change in saved.changes {
            db::query(
                "INSERT INTO website_changes (target_id, detected_at, field, before, after)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(target)
            .bind(&now)
            .bind(&change.field)
            .bind(&change.before)
            .bind(&change.after)
            .execute(&mut *tx)
            .await?;
            changed_at.insert(change.field.clone(), now.clone());
        }
        db::query(
            "DELETE FROM website_changes WHERE target_id = ? AND id NOT IN
               (SELECT id FROM website_changes WHERE target_id = ? ORDER BY id DESC LIMIT ?)",
        )
        .bind(target)
        .bind(target)
        .bind(KEEP_CHANGES)
        .execute(&mut *tx)
        .await?;
    }
    db::query(
        "INSERT INTO website_state (target_id, fingerprint, tracker, changed_at, last_probe,
                                    last_probe_at, last_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)
         ON CONFLICT (target_id) DO UPDATE SET
            fingerprint = excluded.fingerprint, tracker = excluded.tracker,
            changed_at = excluded.changed_at, last_probe = excluded.last_probe,
            last_probe_at = excluded.last_probe_at, last_error = NULL",
    )
    .bind(target)
    .bind(saved.fingerprint)
    .bind(serde_json::to_string(saved.tracker)?)
    .bind(serde_json::to_string(&changed_at)?)
    .bind(saved.last_probe)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if saved.checked {
        db::query("UPDATE website_state SET changes_checked_at = ? WHERE target_id = ?")
            .bind(&now)
            .bind(target)
            .execute(&mut *tx)
            .await?;
    }
    if let Some((blocks_all, sitemap_ok)) = saved.robots {
        db::query(
            "UPDATE website_state SET robots_checked_at = ?,
                    robots_blocks_all = ?, sitemap_ok = ? WHERE target_id = ?",
        )
        .bind(&now)
        .bind(blocks_all)
        .bind(sitemap_ok)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await.context("enregistrement de la lecture du site")
}

/// Repart d'une référence neuve : réglages changés, ou numéro de cible repris.
pub async fn reset(pool: &Db, target: TargetId) -> Result<()> {
    db::query("DELETE FROM website_state WHERE target_id = ?").bind(target).execute(pool).await?;
    Ok(())
}

/// Note l'échec d'une lecture, sans toucher à la référence.
pub async fn save_error(pool: &Db, target: TargetId, message: &str) -> Result<()> {
    db::query(
        "UPDATE website_state SET last_error = ?, last_probe_at = ?
         WHERE target_id = ?",
    )
    .bind(message)
    .bind(crate::db::now())
    .bind(target)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, FromRow, serde::Serialize)]
pub struct ChangeRow {
    pub id: i64,
    pub detected_at: String,
    pub field: String,
    pub before: String,
    pub after: String,
}

/// Les derniers changements, du plus récent au plus ancien.
pub async fn changes(pool: &Db, target: TargetId, limit: i64) -> Result<Vec<ChangeRow>> {
    db::query_as(
        "SELECT id, detected_at, field, before, after FROM website_changes
         WHERE target_id = ? ORDER BY id DESC LIMIT ?",
    )
    .bind(target)
    .bind(limit)
    .fetch_all(pool)
    .await
    .context("lecture des changements du site")
}
