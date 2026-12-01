//! Section `business_services` du lot : les services métier (migration 0460).
//!
//! Un service est aussi une cible (type `business`), exportée avec les autres
//! équipements : la section ne garde que ce qui la complète, la règle
//! d'agrégation et les composants. Le service et ses composants sont désignés
//! par référence (`type|adresse`), comme partout dans le lot ; l'alerte coupée
//! voyage avec les surcharges de règles (`rule_overrides`).

use std::collections::HashMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::business::{Aggregation, store};
use crate::db::{self, Db};

/// Un service métier dans le lot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleBusinessService {
    /// Référence de la cible qui porte le service.
    pub target: String,
    #[serde(default)]
    pub description: String,
    pub aggregation: String,
    #[serde(default = "one")]
    pub min_ok: u32,
    #[serde(default = "yes")]
    pub alert: bool,
    /// Références des composants, dans l'ordre d'affichage.
    #[serde(default)]
    pub components: Vec<String>,
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
}

/// Les services ; un composant supprimé depuis n'a pas de référence et sort de la liste.
pub async fn collect(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleBusinessService>> {
    Ok(store::list(pool)
        .await?
        .into_iter()
        .filter_map(|service| {
            Some(BundleBusinessService {
                target: refs.get(&service.target_id)?.clone(),
                description: service.description,
                aggregation: service.aggregation.as_str().to_string(),
                min_ok: service.min_ok,
                alert: service.alert,
                components: service
                    .components
                    .iter()
                    .filter_map(|id| refs.get(id).cloned())
                    .collect(),
            })
        })
        .collect())
}

/// Restaure les services dans la transaction de l'appelant, après les équipements.
pub(crate) async fn restore(
    tx: &mut db::Tx,
    items: &[BundleBusinessService],
    refs: &HashMap<String, i64>,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("business_services");
    for item in items {
        let Some(target_id) = refs.get(&item.target).copied() else {
            report.skipped += 1;
            report.notes.push(format!(
                "Business service \"{}\": its monitor is not in this backup; it was skipped.",
                item.target
            ));
            continue;
        };
        let Some(aggregation) = Aggregation::parse(&item.aggregation) else {
            report.skipped += 1;
            report.notes.push(format!(
                "Business service \"{}\": unknown aggregation \"{}\"; it was skipped.",
                item.target, item.aggregation
            ));
            continue;
        };
        let mut components = Vec::new();
        for reference in &item.components {
            match refs.get(reference) {
                Some(id) if *id != target_id && !components.contains(id) => components.push(*id),
                Some(_) => {}
                None => report.notes.push(format!(
                    "Business service \"{}\": the component \"{reference}\" is not in this \
                     backup and was left out.",
                    item.target
                )),
            }
        }
        if components.is_empty() {
            report.skipped += 1;
            report.notes.push(format!(
                "Business service \"{}\": none of its components is in this backup; it was \
                 skipped.",
                item.target
            ));
            continue;
        }
        let min_ok = if aggregation == Aggregation::AtLeast {
            item.min_ok.clamp(1, components.len() as u32)
        } else {
            1
        };
        let existing: Option<i64> =
            db::query_scalar("SELECT id FROM business_services WHERE target_id = ?")
                .bind(target_id)
                .fetch_optional(&mut **tx)
                .await
                .context("recherche d'un service métier")?;
        let id = match existing {
            Some(id) => {
                db::query(
                    "UPDATE business_services SET description = ?, aggregation = ?, min_ok = ?,
                         alert = ?, updated_at = ?
                     WHERE id = ?",
                )
                .bind(&item.description)
                .bind(aggregation.as_str())
                .bind(i64::from(min_ok))
                .bind(i64::from(item.alert))
                .bind(db::now_iso_z())
                .bind(id)
                .execute(&mut **tx)
                .await
                .context("mise à jour d'un service métier")?;
                report.updated += 1;
                id
            }
            None => {
                let id: i64 = db::query_scalar(
                    "INSERT INTO business_services (target_id, description, aggregation, min_ok,
                         alert)
                     VALUES (?, ?, ?, ?, ?) RETURNING id",
                )
                .bind(target_id)
                .bind(&item.description)
                .bind(aggregation.as_str())
                .bind(i64::from(min_ok))
                .bind(i64::from(item.alert))
                .fetch_one(&mut **tx)
                .await
                .context("création d'un service métier")?;
                report.created += 1;
                id
            }
        };
        db::query("DELETE FROM business_components WHERE service_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await
            .context("remise à zéro des composants")?;
        for (position, component) in components.iter().enumerate() {
            db::query(
                "INSERT INTO business_components (service_id, component_target_id, position)
                 VALUES (?, ?, ?)",
            )
            .bind(id)
            .bind(*component)
            .bind(position as i64)
            .execute(&mut **tx)
            .await
            .context("ajout d'un composant")?;
        }
    }
    Ok(report)
}
