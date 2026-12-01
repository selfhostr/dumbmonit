//! Section `dashboards` du lot : les tableaux de bord personnalisés
//! (migration 0400) et les pages d'accueil (migration 0620, champ
//! `dashboard_homes` du lot).
//!
//! Un tableau se retrouve par son propriétaire (l'identifiant du compte) et son
//! nom, unique pour ce compte. Les identifiants numériques ne voyagent pas ; un
//! tableau dont le compte manque sur l'instance restaurée est écarté et
//! signalé. La grille est revalidée comme à l'enregistrement. Une page
//! d'accueil désigne son tableau de la même façon ; elle est restaurée après
//! les tableaux.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backup::import::{RestoreOutcome, SectionReport};
use crate::dashboards::{self, Payload, Widget, home, store};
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

/// Un tableau désigné dans le lot : son propriétaire et son nom.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardRef {
    pub owner: String,
    pub name: String,
}

/// Le choix d'un compte : un tableau, ou la vue d'ensemble (`dashboard` absent).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleAccountHome {
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<DashboardRef>,
}

/// Les pages d'accueil : celle de l'instance et le choix de chaque compte qui
/// en a fait un.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleHomes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<DashboardRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<BundleAccountHome>,
}

impl BundleHomes {
    pub fn is_empty(&self) -> bool {
        self.instance.is_none() && self.accounts.is_empty()
    }
}

/// Les pages d'accueil, leurs tableaux désignés par propriétaire et nom.
pub async fn collect_homes(pool: &Db) -> Result<BundleHomes> {
    let refs: std::collections::HashMap<i64, DashboardRef> = store::all(pool)
        .await?
        .into_iter()
        .map(|d| (d.id, DashboardRef { owner: d.owner, name: d.name }))
        .collect();
    let instance = home::instance(pool).await?.and_then(|id| refs.get(&id).cloned());
    let accounts = home::all_accounts(pool)
        .await?
        .into_iter()
        .filter_map(|(username, dashboard_id)| match dashboard_id {
            None => Some(BundleAccountHome { username, dashboard: None }),
            // Une référence perdue ne se sauvegarde pas : le compte suivra
            // l'accueil de l'instance.
            Some(id) => refs
                .get(&id)
                .map(|found| BundleAccountHome { username, dashboard: Some(found.clone()) }),
        })
        .collect();
    Ok(BundleHomes { instance, accounts })
}

async fn find_dashboard(tx: &mut db::Tx, found: &DashboardRef) -> Result<Option<(i64, bool)>> {
    let row: Option<(i64, i64)> = db::query_as(
        "SELECT d.id, d.shared FROM custom_dashboards d JOIN users u ON u.id = d.owner_id
         WHERE u.username = ? AND d.name = ?",
    )
    .bind(&found.owner)
    .bind(&found.name)
    .fetch_optional(&mut **tx)
    .await
    .context("recherche du tableau d'une page d'accueil")?;
    Ok(row.map(|(id, shared)| (id, shared != 0)))
}

/// Restaure les pages d'accueil, après les comptes et les tableaux. Un compte
/// ou un tableau introuvable est écarté et signalé ; l'accueil de l'instance
/// doit être un tableau partagé. Ce que le lot ne nomme pas reste tel quel.
pub(crate) async fn restore_homes(tx: &mut db::Tx, homes: &BundleHomes) -> Result<SectionReport> {
    let mut report = SectionReport::new("dashboard_homes");
    if let Some(wanted) = &homes.instance {
        match find_dashboard(tx, wanted).await? {
            Some((id, true)) => {
                let current: Option<i64> = db::query_scalar(
                    "SELECT dashboard_id FROM dashboard_home_instance WHERE id = 1",
                )
                .fetch_optional(&mut **tx)
                .await
                .context("lecture de l'accueil de l'instance")?;
                if current == Some(id) {
                    report.count(RestoreOutcome::Skipped);
                } else {
                    db::query(
                        "INSERT INTO dashboard_home_instance (id, dashboard_id) VALUES (1, ?)
                         ON CONFLICT (id) DO UPDATE SET dashboard_id = excluded.dashboard_id",
                    )
                    .bind(id)
                    .execute(&mut **tx)
                    .await
                    .context("restauration de l'accueil de l'instance")?;
                    let outcome = match current {
                        Some(_) => RestoreOutcome::Updated,
                        None => RestoreOutcome::Created,
                    };
                    report.count(outcome);
                }
            }
            _ => {
                report.skipped += 1;
                report.notes.push(format!(
                    "Home page of every account: shared dashboard \"{}\" of \"{}\" not found, \
                     the Overview stays.",
                    wanted.name, wanted.owner
                ));
            }
        }
    }
    for item in &homes.accounts {
        let user: Option<i64> = db::query_scalar("SELECT id FROM users WHERE username = ?")
            .bind(&item.username)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche du compte d'une page d'accueil")?;
        let Some(user) = user else {
            report.skipped += 1;
            report.notes.push(format!(
                "Home page of \"{}\": account not found, it was skipped.",
                item.username
            ));
            continue;
        };
        let dashboard = match &item.dashboard {
            None => None,
            Some(wanted) => match find_dashboard(tx, wanted).await? {
                // Le sien, ou un tableau partagé : ce que le compte peut ouvrir.
                Some((id, shared)) if shared || wanted.owner == item.username => Some(id),
                _ => {
                    report.skipped += 1;
                    report.notes.push(format!(
                        "Home page of \"{}\": dashboard \"{}\" of \"{}\" not found, it was \
                         skipped.",
                        item.username, wanted.name, wanted.owner
                    ));
                    continue;
                }
            },
        };
        let current: Option<Option<i64>> =
            db::query_scalar("SELECT dashboard_id FROM dashboard_home_accounts WHERE user_id = ?")
                .bind(user)
                .fetch_optional(&mut **tx)
                .await
                .context("lecture de la page d'accueil d'un compte")?;
        if current == Some(dashboard) {
            report.count(RestoreOutcome::Skipped);
            continue;
        }
        db::query(
            "INSERT INTO dashboard_home_accounts (user_id, dashboard_id) VALUES (?, ?)
             ON CONFLICT (user_id) DO UPDATE SET dashboard_id = excluded.dashboard_id",
        )
        .bind(user)
        .bind(dashboard)
        .execute(&mut **tx)
        .await
        .context("restauration de la page d'accueil d'un compte")?;
        let outcome =
            if current.is_some() { RestoreOutcome::Updated } else { RestoreOutcome::Created };
        report.count(outcome);
    }
    Ok(report)
}
