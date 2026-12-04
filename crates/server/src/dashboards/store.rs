//! Table `custom_dashboards` (migration 0400).

use anyhow::{Context, Result};
use serde::Serialize;

use super::{Draft, Widget};
use crate::db;
use crate::db::Db;

/// Un tableau tel qu'il est enregistré.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Dashboard {
    pub id: i64,
    pub name: String,
    pub shared: bool,
    pub owner_id: i64,
    /// Identifiant du compte propriétaire.
    pub owner: String,
    pub range_secs: i64,
    pub widgets: Vec<Widget>,
    /// UTC, sans suffixe.
    pub created_at: String,
    pub updated_at: String,
}

fn read(row: &db::Row) -> Result<Dashboard> {
    let widgets: String = row.try_get("widgets")?;
    Ok(Dashboard {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        shared: row.try_get::<i64, _>("shared")? != 0,
        owner_id: row.try_get("owner_id")?,
        owner: row.try_get("owner")?,
        range_secs: row.try_get("range_secs")?,
        // Une grille illisible s'affiche vide plutôt que de cacher le tableau.
        widgets: serde_json::from_str(&widgets).unwrap_or_default(),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Les tableaux d'un compte, puis, si `with_shared`, ceux que les autres
/// partagent ; par nom.
pub async fn list_for(pool: &Db, user_id: i64, with_shared: bool) -> Result<Vec<Dashboard>> {
    let rows = db::query(
        "SELECT d.id, d.name, d.shared, d.owner_id, u.username AS owner, d.range_secs,
                d.widgets, d.created_at, d.updated_at
         FROM custom_dashboards d JOIN users u ON u.id = d.owner_id
         WHERE d.owner_id = ? OR (? = 1 AND d.shared = 1)
         ORDER BY CASE WHEN d.owner_id = ? THEN 0 ELSE 1 END, d.name, d.id",
    )
    .bind(user_id)
    .bind(i64::from(with_shared))
    .bind(user_id)
    .fetch_all(pool)
    .await
    .context("liste des tableaux de bord")?;
    rows.iter().map(read).collect()
}

/// Tous les tableaux, pour la sauvegarde : par propriétaire puis par nom.
pub async fn all(pool: &Db) -> Result<Vec<Dashboard>> {
    let rows = db::query(
        "SELECT d.id, d.name, d.shared, d.owner_id, u.username AS owner, d.range_secs,
                d.widgets, d.created_at, d.updated_at
         FROM custom_dashboards d JOIN users u ON u.id = d.owner_id
         ORDER BY u.username, d.name, d.id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des tableaux de bord")?;
    rows.iter().map(read).collect()
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<Dashboard>> {
    let row = db::query(
        "SELECT d.id, d.name, d.shared, d.owner_id, u.username AS owner, d.range_secs,
                d.widgets, d.created_at, d.updated_at
         FROM custom_dashboards d JOIN users u ON u.id = d.owner_id
         WHERE d.id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("lecture d'un tableau de bord")?;
    row.as_ref().map(read).transpose()
}

/// Tableaux que possède un compte.
pub async fn count_owned(pool: &Db, user_id: i64) -> Result<i64> {
    db::query_scalar("SELECT COUNT(*) FROM custom_dashboards WHERE owner_id = ?")
        .bind(user_id)
        .fetch_one(pool)
        .await
        .context("comptage des tableaux de bord")
}

/// Crée un tableau ; un nom déjà pris par ce compte remonte l'erreur `UNIQUE`.
pub async fn insert(pool: &Db, owner_id: i64, draft: &Draft) -> Result<i64> {
    let now = db::now();
    db::query_scalar(
        "INSERT INTO custom_dashboards
             (owner_id, name, shared, range_secs, widgets, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(owner_id)
    .bind(&draft.name)
    .bind(i64::from(draft.shared))
    .bind(draft.range_secs)
    .bind(serde_json::to_string(&draft.widgets)?)
    .bind(&now)
    .bind(&now)
    .fetch_one(pool)
    .await
    .context("création d'un tableau de bord")
}

/// Remplace un tableau (il garde son propriétaire). Faux s'il n'existe pas.
pub async fn update(pool: &Db, id: i64, draft: &Draft) -> Result<bool> {
    let done = db::query(
        "UPDATE custom_dashboards SET name = ?, shared = ?, range_secs = ?, widgets = ?,
             updated_at = ?
         WHERE id = ?",
    )
    .bind(&draft.name)
    .bind(i64::from(draft.shared))
    .bind(draft.range_secs)
    .bind(serde_json::to_string(&draft.widgets)?)
    .bind(db::now())
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour d'un tableau de bord")?;
    Ok(done.rows_affected() > 0)
}

/// Supprime un tableau. Faux s'il n'existait pas.
pub async fn delete(pool: &Db, id: i64) -> Result<bool> {
    let done = db::query("DELETE FROM custom_dashboards WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression d'un tableau de bord")?;
    Ok(done.rows_affected() > 0)
}
