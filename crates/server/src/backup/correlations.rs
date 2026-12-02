//! Section `alert_correlations` du lot : les règles de corrélation
//! d'événements (migration 0420).
//!
//! Une règle ne désigne aucun équipement par son numéro — ses filtres parlent
//! de règles, de collecteurs et d'étiquettes —, elle passe donc telle quelle
//! d'une instance à l'autre. Elle est retrouvée par son nom, unique : une
//! règle du même nom est réécrite avec ce que dit le lot.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::alerting::correlate::{CorrelationRule, CorrelationScope};
use crate::alerting::matcher::ChannelMatcher;
use crate::backup::import::SectionReport;
use crate::db::{self, Db};

/// Une règle dans le lot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BundleCorrelation {
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    pub cause: ChannelMatcher,
    pub symptom: ChannelMatcher,
    pub scope: CorrelationScope,
    pub window_secs: u32,
    /// Retenue des symptômes (migration 0600) ; absente des lots antérieurs.
    #[serde(default)]
    pub hold_secs: u32,
}

fn enabled() -> bool {
    true
}

pub async fn collect(pool: &Db) -> Result<Vec<BundleCorrelation>> {
    Ok(db::correlations::list(pool)
        .await?
        .into_iter()
        .map(|rule| BundleCorrelation {
            name: rule.name,
            enabled: rule.enabled,
            cause: rule.cause,
            symptom: rule.symptom,
            scope: rule.scope,
            window_secs: rule.window_secs,
            hold_secs: rule.hold_secs,
        })
        .collect())
}

/// Restaure les règles dans la transaction de l'appelant.
pub(crate) async fn restore(tx: &mut db::Tx, items: &[BundleCorrelation]) -> Result<SectionReport> {
    let mut report = SectionReport::new("alert_correlations");
    for item in items {
        let window = item.window_secs.clamp(
            crate::alerting::correlate::MIN_WINDOW_SECS,
            crate::alerting::correlate::MAX_WINDOW_SECS,
        );
        let rule = CorrelationRule {
            id: 0,
            name: item.name.clone(),
            enabled: item.enabled,
            cause: item.cause.clone(),
            symptom: item.symptom.clone(),
            scope: item.scope.clone(),
            window_secs: window,
            hold_secs: item.hold_secs.min(crate::alerting::correlate::MAX_HOLD_SECS),
        };
        let (scope, tag) = db::correlations::scope_columns(&rule.scope);
        let cause = serde_json::to_string(&rule.cause)?;
        let symptom = serde_json::to_string(&rule.symptom)?;
        let now = db::now();

        #[allow(clippy::type_complexity)]
        let known: Option<(i64, i64, String, String, String, String, i64, i64)> = db::query_as(
            "SELECT id, enabled, cause, symptom, scope, scope_tag, window_secs, hold_secs
             FROM alert_correlations WHERE name = ?",
        )
        .bind(&rule.name)
        .fetch_optional(&mut **tx)
        .await
        .context("recherche d'une règle de corrélation")?;
        let wanted = (
            i64::from(rule.enabled),
            cause.clone(),
            symptom.clone(),
            scope.to_string(),
            tag.to_string(),
            i64::from(rule.window_secs),
            i64::from(rule.hold_secs),
        );
        match known {
            // Relire le même lot ne change rien.
            Some((
                _,
                enabled,
                stored_cause,
                stored_symptom,
                stored_scope,
                stored_tag,
                window,
                hold,
            )) if (
                enabled,
                stored_cause.clone(),
                stored_symptom.clone(),
                stored_scope.clone(),
                stored_tag.clone(),
                window,
                hold,
            ) == wanted =>
            {
                report.skipped += 1;
            }
            Some((id, ..)) => {
                db::query(
                    "UPDATE alert_correlations
                     SET enabled = ?, cause = ?, symptom = ?, scope = ?, scope_tag = ?,
                         window_secs = ?, hold_secs = ?, updated_at = ?
                     WHERE id = ?",
                )
                .bind(i64::from(rule.enabled))
                .bind(&cause)
                .bind(&symptom)
                .bind(scope)
                .bind(tag)
                .bind(i64::from(rule.window_secs))
                .bind(i64::from(rule.hold_secs))
                .bind(&now)
                .bind(id)
                .execute(&mut **tx)
                .await
                .context("réécriture d'une règle de corrélation")?;
                report.updated += 1;
            }
            None => {
                db::query(
                    "INSERT INTO alert_correlations
                         (name, enabled, cause, symptom, scope, scope_tag, window_secs,
                          hold_secs, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&rule.name)
                .bind(i64::from(rule.enabled))
                .bind(&cause)
                .bind(&symptom)
                .bind(scope)
                .bind(tag)
                .bind(i64::from(rule.window_secs))
                .bind(i64::from(rule.hold_secs))
                .bind(&now)
                .bind(&now)
                .execute(&mut **tx)
                .await
                .context("création d'une règle de corrélation")?;
                report.created += 1;
            }
        }
    }
    Ok(report)
}
