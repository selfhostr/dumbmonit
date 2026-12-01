//! Table `alert_correlations` (migrations 0420 et 0600, retenue des
//! symptômes) : les règles de corrélation d'événements
//! ([`crate::alerting::correlate`]).
//!
//! Les deux filtres (cause, symptômes) sont du JSON au format du filtre d'un
//! canal ([`crate::alerting::matcher::ChannelMatcher`]) ; le périmètre tient
//! en deux colonnes, son genre et, pour une étiquette, son nom.

use anyhow::{Context, Result};

use crate::alerting::correlate::{CorrelationRule, CorrelationScope, MAX_HOLD_SECS};
use crate::alerting::matcher::ChannelMatcher;
use crate::db::{self, Db};

const COLUMNS: &str =
    "id, name, enabled, cause, symptom, scope, scope_tag, window_secs, hold_secs";

fn read(row: &db::Row) -> Result<CorrelationRule> {
    let cause: String = row.try_get("cause")?;
    let symptom: String = row.try_get("symptom")?;
    let scope: String = row.try_get("scope")?;
    let tag: String = row.try_get("scope_tag")?;
    Ok(CorrelationRule {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        // Un filtre illisible ne doit rien désigner : vide, il ne correspond à
        // aucune alerte (voir `correlate`), et la règle ne fait plus rien.
        cause: serde_json::from_str(&cause).unwrap_or_default(),
        symptom: serde_json::from_str(&symptom).unwrap_or_default(),
        scope: scope_from(&scope, tag),
        window_secs: row.try_get::<i64, _>("window_secs")?.clamp(0, i64::from(u32::MAX)) as u32,
        hold_secs: row.try_get::<i64, _>("hold_secs")?.clamp(0, i64::from(MAX_HOLD_SECS)) as u32,
    })
}

/// Genre et étiquette du périmètre, tels qu'ils sont rangés.
pub fn scope_columns(scope: &CorrelationScope) -> (&'static str, &str) {
    match scope {
        CorrelationScope::Device => ("device", ""),
        CorrelationScope::Site => ("site", ""),
        CorrelationScope::Tag { key } => ("tag", key.as_str()),
    }
}

fn scope_from(kind: &str, tag: String) -> CorrelationScope {
    match kind {
        "site" => CorrelationScope::Site,
        "tag" => CorrelationScope::Tag { key: tag },
        _ => CorrelationScope::Device,
    }
}

fn matcher_json(matcher: &ChannelMatcher) -> Result<String> {
    serde_json::to_string(matcher).context("filtre de corrélation")
}

/// Toutes les règles, par identifiant croissant (l'ordre où le moteur les
/// applique).
pub async fn list(pool: &Db) -> Result<Vec<CorrelationRule>> {
    let rows = db::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM alert_correlations ORDER BY id"
    )))
    .fetch_all(pool)
    .await
    .context("lecture des règles de corrélation")?;
    rows.iter().map(read).collect()
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<CorrelationRule>> {
    let row = db::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM alert_correlations WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("lecture d'une règle de corrélation")?;
    row.as_ref().map(read).transpose()
}

/// Crée la règle et renvoie son identifiant. Un nom déjà pris est une
/// violation d'unicité ([`db::is_unique_violation`]).
pub async fn insert(pool: &Db, rule: &CorrelationRule) -> Result<i64> {
    let (scope, tag) = scope_columns(&rule.scope);
    let now = db::now();
    db::query_scalar(
        "INSERT INTO alert_correlations
             (name, enabled, cause, symptom, scope, scope_tag, window_secs, hold_secs,
              created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&rule.name)
    .bind(i64::from(rule.enabled))
    .bind(matcher_json(&rule.cause)?)
    .bind(matcher_json(&rule.symptom)?)
    .bind(scope)
    .bind(tag)
    .bind(i64::from(rule.window_secs))
    .bind(i64::from(rule.hold_secs.min(MAX_HOLD_SECS)))
    .bind(&now)
    .bind(&now)
    .fetch_one(pool)
    .await
    .context("création d'une règle de corrélation")
}

/// Réécrit la règle `rule.id`. Faux si elle n'existe pas.
pub async fn update(pool: &Db, rule: &CorrelationRule) -> Result<bool> {
    let (scope, tag) = scope_columns(&rule.scope);
    let result = db::query(
        "UPDATE alert_correlations
         SET name = ?, enabled = ?, cause = ?, symptom = ?, scope = ?, scope_tag = ?,
             window_secs = ?, hold_secs = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&rule.name)
    .bind(i64::from(rule.enabled))
    .bind(matcher_json(&rule.cause)?)
    .bind(matcher_json(&rule.symptom)?)
    .bind(scope)
    .bind(tag)
    .bind(i64::from(rule.window_secs))
    .bind(i64::from(rule.hold_secs.min(MAX_HOLD_SECS)))
    .bind(db::now())
    .bind(rule.id)
    .execute(pool)
    .await
    .context("modification d'une règle de corrélation")?;
    Ok(result.rows_affected() > 0)
}

/// Supprime la règle. Les symptômes qu'elle faisait taire reparlent au cycle
/// suivant, la corrélation étant recalculée à chaque fois.
pub async fn delete(pool: &Db, id: i64) -> Result<bool> {
    let result = db::query("DELETE FROM alert_correlations WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression d'une règle de corrélation")?;
    Ok(result.rows_affected() > 0)
}
