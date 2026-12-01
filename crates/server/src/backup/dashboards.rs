//! Section `dashboards` du lot : les tableaux de bord personnalisés
//! (migration 0400).
//!
//! Un tableau se retrouve par son propriétaire (l'identifiant du compte) et son
//! nom, unique pour ce compte. Les identifiants numériques ne voyagent pas ; un
//! tableau dont le compte manque sur l'instance restaurée est écarté et
//! signalé. La grille est revalidée comme à l'enregistrement.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backup::import::{RestoreOutcome, SectionReport};
use crate::dashboards::{self, Payload, Widget, store};
use crate::db::{self, Db};

/// Un tableau dans le lot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BundleDashboard {
    /// Identifiant du compte propriétaire.
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub shared: bool,
    #[serde(default = "default_range")]
    pub range_secs: i64,
    #[serde(default)]
    pub widgets: Vec<Widget>,
}

fn default_range() -> i64 {
    dashboards::DEFAULT_RANGE
}

/// Tous les tableaux, par propriétaire puis par nom.
pub async fn collect(pool: &Db) -> Result<Vec<BundleDashboard>> {
    Ok(store::all(pool)
        .await?
        .into_iter()
        .map(|d| BundleDashboard {
            owner: d.owner,
            name: d.name,
            shared: d.shared,
            range_secs: d.range_secs,
            widgets: d.widgets,
        })
        .collect())
}

/// Restaure les tableaux dans la transaction de l'appelant : créés s'ils
/// manquent, mis à jour d'après le lot s'ils diffèrent, laissés tels quels sinon.
pub(crate) async fn restore(tx: &mut db::Tx, items: &[BundleDashboard]) -> Result<SectionReport> {
    let mut report = SectionReport::new("dashboards");
    for item in items {
        let payload = Payload {
            name: item.name.clone(),
            shared: item.shared,
            range_secs: item.range_secs,
            widgets: item.widgets.clone(),
        };
        let draft = match dashboards::validate(payload) {
            Ok(draft) => draft,
            Err(why) => {
                report.skipped += 1;
                report.notes.push(format!("Dashboard \"{}\": {why} It was skipped.", item.name));
                continue;
            }
        };
        let owner: Option<i64> = db::query_scalar("SELECT id FROM users WHERE username = ?")
            .bind(&item.owner)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche du propriétaire d'un tableau")?;
        let Some(owner) = owner else {
            report.skipped += 1;
            report.notes.push(format!(
                "Dashboard \"{}\": account \"{}\" not found, it was skipped.",
                item.name, item.owner
            ));
            continue;
        };
        let widgets = serde_json::to_string(&draft.widgets)?;
        let existing: Option<(i64, i64, i64, String)> = db::query_as(
            "SELECT id, shared, range_secs, widgets FROM custom_dashboards
             WHERE owner_id = ? AND name = ?",
        )
        .bind(owner)
        .bind(&draft.name)
        .fetch_optional(&mut **tx)
        .await
        .context("recherche d'un tableau")?;
        let now = db::now();
        match existing {
            Some((id, shared, range, saved)) => {
                let same = (shared != 0) == draft.shared
                    && range == draft.range_secs
                    && serde_json::from_str::<Vec<Widget>>(&saved)
                        .is_ok_and(|saved| saved == draft.widgets);
                if same {
                    report.count(RestoreOutcome::Skipped);
                    continue;
                }
                db::query(
                    "UPDATE custom_dashboards SET shared = ?, range_secs = ?, widgets = ?,
                         updated_at = ?
                     WHERE id = ?",
                )
                .bind(i64::from(draft.shared))
                .bind(draft.range_secs)
                .bind(&widgets)
                .bind(&now)
                .bind(id)
                .execute(&mut **tx)
                .await
                .context("mise à jour d'un tableau")?;
                report.count(RestoreOutcome::Updated);
            }
            None => {
                db::query(
                    "INSERT INTO custom_dashboards
                         (owner_id, name, shared, range_secs, widgets, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(owner)
                .bind(&draft.name)
                .bind(i64::from(draft.shared))
                .bind(draft.range_secs)
                .bind(&widgets)
                .bind(&now)
                .bind(&now)
                .execute(&mut **tx)
                .await
                .context("création d'un tableau")?;
                report.count(RestoreOutcome::Created);
            }
        }
    }
    Ok(report)
}
