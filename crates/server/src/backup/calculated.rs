//! Section `calculated_metrics` du lot : les métriques calculées (migration
//! 0540). Une définition se retrouve par son nom ; elle ne désigne aucun
//! équipement, rien à convertir.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::alerting::calc_store;
use crate::alerting::calculated::{self, Calculation};
use crate::backup::import::{RestoreOutcome, SectionReport};
use crate::db::{self, Db};

/// Une métrique calculée dans le lot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BundleCalculated {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub unit: String,
    pub calculation: Value,
}

/// Les définitions, par nom.
pub async fn collect(pool: &Db) -> Result<Vec<BundleCalculated>> {
    calc_store::list(pool)
        .await?
        .into_iter()
        .map(|stored| {
            Ok(BundleCalculated {
                name: stored.name,
                description: stored.description,
                unit: stored.unit,
                calculation: serde_json::to_value(&stored.calculation)?,
            })
        })
        .collect()
}

/// Restaure les définitions : créées si elles manquent, mises à jour d'après le
/// lot si elles diffèrent, laissées telles quelles sinon. Une définition qui ne
/// passe pas la validation est écartée et signalée.
pub async fn restore(tx: &mut db::Tx, items: &[BundleCalculated]) -> Result<SectionReport> {
    let mut report = SectionReport::new("calculated_metrics");
    for item in items {
        let parsed = serde_json::from_value::<Calculation>(item.calculation.clone()).ok();
        let calculation = match parsed {
            Some(calculation)
                if calculation.validate().is_ok() && calculated::valid_name(&item.name) =>
            {
                calculation
            }
            _ => {
                report.skipped += 1;
                report.notes.push(format!(
                    "Calculated metric \"{}\": the definition is not valid, it was skipped.",
                    item.name
                ));
                continue;
            }
        };
        let json = serde_json::to_string(&calculation)?;
        let existing: Option<(i64, String, String, String)> = db::query_as(
            "SELECT id, description, unit, calculation FROM calculated_metrics WHERE name = ?",
        )
        .bind(&item.name)
        .fetch_optional(&mut **tx)
        .await
        .context("recherche d'une métrique calculée")?;
        let outcome = match existing {
            Some((id, description, unit, saved)) => {
                let same = description == item.description
                    && unit == item.unit
                    && serde_json::from_str::<Calculation>(&saved).is_ok_and(|c| c == calculation);
                if same {
                    RestoreOutcome::Skipped
                } else {
                    db::query(
                        "UPDATE calculated_metrics
                         SET description = ?, unit = ?, calculation = ?, updated_at = ?
                         WHERE id = ?",
                    )
                    .bind(&item.description)
                    .bind(&item.unit)
                    .bind(&json)
                    .bind(db::now())
                    .bind(id)
                    .execute(&mut **tx)
                    .await
                    .context("mise à jour d'une métrique calculée")?;
                    RestoreOutcome::Updated
                }
            }
            None => {
                let now = db::now();
                db::query(
                    "INSERT INTO calculated_metrics
                         (name, description, unit, calculation, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&item.name)
                .bind(&item.description)
                .bind(&item.unit)
                .bind(&json)
                .bind(&now)
                .bind(&now)
                .execute(&mut **tx)
                .await
                .context("création d'une métrique calculée")?;
                RestoreOutcome::Created
            }
        };
        report.count(outcome);
    }
    Ok(report)
}
