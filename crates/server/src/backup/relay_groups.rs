//! Section `relay_groups` du lot : groupes de relais (migration 0480), leurs
//! relais et les moniteurs qu'on leur a confiés, désignés par référence
//! (`type|adresse`) comme partout dans le lot.
//!
//! Le relais que chaque groupe a choisi pour un moniteur n'y est pas : c'est
//! un état du moment, recalculé par le serveur restauré dès que ses relais se
//! manifestent. Un groupe déjà présent (même client, même nom) garde ses
//! relais et ses moniteurs ; ceux du lot s'y ajoutent.

use std::collections::HashMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::db::relay_groups::{MAX_FAILOVER_SECS, MIN_FAILOVER_SECS};
use crate::db::{self, Db};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleRelayGroup {
    pub name: String,
    /// Mode MSP : nom du client ; `None` : le client par défaut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    pub failover_delay_secs: u64,
    /// Références des agents relais du groupe.
    #[serde(default)]
    pub relays: Vec<String>,
    /// Références des moniteurs confiés au groupe.
    #[serde(default)]
    pub monitors: Vec<String>,
}

pub async fn collect(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleRelayGroup>> {
    let groups = db::relay_groups::list(pool).await?;
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let clients: HashMap<i64, String> =
        db::query_as::<(i64, String)>("SELECT id, name FROM clients")
            .fetch_all(pool)
            .await
            .context("lecture des clients")?
            .into_iter()
            .collect();
    let monitors = db::relay_groups::targets(pool).await?;
    Ok(groups
        .into_iter()
        .map(|group| BundleRelayGroup {
            client: clients
                .get(&group.client_id)
                .filter(|_| group.client_id != crate::auth::clients::DEFAULT_CLIENT)
                .cloned(),
            failover_delay_secs: group.failover_delay_secs,
            relays: group.members.iter().filter_map(|id| refs.get(id).cloned()).collect(),
            monitors: monitors
                .iter()
                .filter(|m| m.group_id == group.id)
                .filter_map(|m| refs.get(&m.target_id).cloned())
                .collect(),
            name: group.name,
        })
        .collect())
}

pub(crate) async fn restore(
    tx: &mut db::Tx,
    groups: &[BundleRelayGroup],
    refs: &HashMap<String, i64>,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("relay_groups");
    for group in groups {
        let what = format!("Relay group \"{}\"", group.name);
        let name = group.name.trim();
        if name.is_empty()
            || !(MIN_FAILOVER_SECS..=MAX_FAILOVER_SECS).contains(&group.failover_delay_secs)
        {
            report.skipped += 1;
            report.notes.push(format!("{what}: invalid name or failover delay, skipped."));
            continue;
        }
        let client = match &group.client {
            None => crate::auth::clients::DEFAULT_CLIENT,
            Some(client) => {
                let found: Option<i64> = db::query_scalar("SELECT id FROM clients WHERE name = ?")
                    .bind(client)
                    .fetch_optional(&mut **tx)
                    .await
                    .context("recherche du client d'un groupe de relais")?;
                match found {
                    Some(id) => id,
                    None => {
                        report.skipped += 1;
                        report.notes.push(format!("{what}: client \"{client}\" not found."));
                        continue;
                    }
                }
            }
        };
        let existing: Option<(i64, i64)> = db::query_as(
            "SELECT id, failover_delay_secs FROM relay_groups WHERE client_id = ? AND name = ?",
        )
        .bind(client)
        .bind(name)
        .fetch_optional(&mut **tx)
        .await
        .context("recherche d'un groupe de relais")?;
        let delay = i64::try_from(group.failover_delay_secs).unwrap_or(i64::MAX);
        let mut changed = false;
        let (id, created) = match existing {
            Some((id, current)) => {
                if current != delay {
                    db::query("UPDATE relay_groups SET failover_delay_secs = ? WHERE id = ?")
                        .bind(delay)
                        .bind(id)
                        .execute(&mut **tx)
                        .await
                        .context("délai de bascule d'un groupe de relais")?;
                    changed = true;
                }
                (id, false)
            }
            None => {
                tx.savepoint().await?;
                let result = db::query_scalar::<i64>(
                    "INSERT INTO relay_groups (name, client_id, failover_delay_secs, created_at)
                     VALUES (?, ?, ?, ?) RETURNING id",
                )
                .bind(name)
                .bind(client)
                .bind(delay)
                .bind(db::now())
                .fetch_one(&mut **tx)
                .await;
                match tx.settle(result).await? {
                    Ok(id) => (id, true),
                    Err(error) => {
                        report.refused(&what, &error.into());
                        continue;
                    }
                }
            }
        };
        for relay in &group.relays {
            let Some(agent) = refs.get(relay) else {
                report.notes.push(format!("{what}: relay {relay} is not in this backup."));
                continue;
            };
            // Un relais déjà membre d'un autre groupe y reste.
            let done = db::query(
                "INSERT INTO relay_group_members (agent_id, group_id) VALUES (?, ?)
                 ON CONFLICT(agent_id) DO NOTHING",
            )
            .bind(agent)
            .bind(id)
            .execute(&mut **tx)
            .await
            .context("membre d'un groupe de relais")?;
            changed |= done.rows_affected() > 0;
        }
        for monitor in &group.monitors {
            let Some(target) = refs.get(monitor) else {
                report.notes.push(format!("{what}: monitor {monitor} is not in this backup."));
                continue;
            };
            let done = db::query(
                "INSERT INTO relay_group_targets (target_id, group_id) VALUES (?, ?)
                 ON CONFLICT(target_id) DO NOTHING",
            )
            .bind(target)
            .bind(id)
            .execute(&mut **tx)
            .await
            .context("moniteur d'un groupe de relais")?;
            changed |= done.rows_affected() > 0;
        }
        if created {
            report.created += 1;
        } else if changed {
            report.updated += 1;
        } else {
            report.skipped += 1;
        }
    }
    Ok(report)
}
