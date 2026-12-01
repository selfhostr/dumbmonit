//! Section `auto_children` du lot : le réglage des moniteurs enfants
//! automatiques de chaque parent, et les enfants connus (migration 0440).
//!
//! Les enfants voyagent avec leur clé d'origine : sans elle, l'instance
//! restaurée rapprocherait chaque moniteur créé d'un enfant comme un moniteur
//! « adopté », que le nettoyage ne supprimerait plus jamais. Les moniteurs sont
//! désignés par référence (`type|adresse`), comme partout dans le lot. Relire
//! le même lot ne crée rien de plus : une clé déjà connue est laissée telle
//! quelle.

use std::collections::HashMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::db::auto_children::{self as store, Rules};
use crate::db::{self, Db};

/// La section entière.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleAutoChildren {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<BundleSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<BundleLink>,
}

impl BundleAutoChildren {
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.links.is_empty()
    }

    /// Décompte affiché dans l'enveloppe : les parents réglés.
    pub fn count(&self) -> usize {
        self.settings.len()
    }
}

/// Le réglage d'un parent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleSettings {
    pub target: String,
    pub enabled: bool,
    #[serde(default)]
    pub rules: Rules,
}

/// Un enfant connu.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleLink {
    pub origin_key: String,
    /// Parent qui l'a trouvé.
    #[serde(default)]
    pub source: Option<String>,
    /// Moniteur qui le représente ; absent : écarté (supprimé à la main).
    #[serde(default)]
    pub target: Option<String>,
    pub item_kind: String,
    #[serde(default)]
    pub external_name: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub adopted: bool,
    #[serde(default)]
    pub parent_set: Option<String>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub missing_since: Option<String>,
}

/// Réglages et enfants, moniteurs désignés par référence. Un enfant dont le
/// moniteur n'est pas dans le lot est laissé de côté.
pub async fn collect(pool: &Db, refs: &HashMap<i64, String>) -> Result<BundleAutoChildren> {
    let settings = store::list(pool)
        .await?
        .into_iter()
        .filter_map(|item| {
            Some(BundleSettings {
                target: refs.get(&item.target_id)?.clone(),
                enabled: item.enabled,
                rules: item.rules,
            })
        })
        .collect();
    let named = |id: Option<i64>| id.and_then(|id| refs.get(&id).cloned());
    let links = store::links(pool)
        .await?
        .into_iter()
        .filter(|link| link.target_id.is_none_or(|id| refs.contains_key(&id)))
        .map(|link| BundleLink {
            source: named(link.source_id),
            target: named(link.target_id),
            parent_set: named(link.parent_set),
            origin_key: link.origin_key,
            item_kind: link.item_kind,
            external_name: link.external_name,
            address: link.address,
            adopted: link.adopted,
            paused: link.paused,
            missing_since: link.missing_since,
        })
        .collect();
    Ok(BundleAutoChildren { settings, links })
}

/// Restaure la section dans la transaction de l'appelant.
pub(crate) async fn restore(
    tx: &mut db::Tx,
    section: &BundleAutoChildren,
    refs: &HashMap<String, i64>,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("auto_children");
    for item in &section.settings {
        let Some(&target_id) = refs.get(&item.target) else {
            report.skipped += 1;
            report.notes.push(format!(
                "Child monitor settings of \"{}\": this monitor is not in the backup; skipped.",
                item.target
            ));
            continue;
        };
        let rules = match item.rules.clone().validated() {
            Ok(rules) => rules,
            Err(reason) => {
                report.skipped += 1;
                let target = &item.target;
                report.notes.push(format!("Child monitor settings of \"{target}\": {reason}"));
                continue;
            }
        };
        let known: Option<i64> =
            db::query_scalar("SELECT target_id FROM auto_children_settings WHERE target_id = ?")
                .bind(target_id)
                .fetch_optional(&mut **tx)
                .await
                .context("recherche du réglage des enfants")?;
        db::query(
            "INSERT INTO auto_children_settings (target_id, enabled, rules, updated_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT (target_id) DO UPDATE SET
                enabled = excluded.enabled,
                rules = excluded.rules,
                updated_at = excluded.updated_at",
        )
        .bind(target_id)
        .bind(i64::from(item.enabled))
        .bind(serde_json::to_string(&rules)?)
        .bind(db::now())
        .execute(&mut **tx)
        .await
        .context("restauration du réglage des enfants")?;
        if known.is_some() {
            report.updated += 1;
        } else {
            report.created += 1;
        }
    }

    for link in &section.links {
        if !matches!(link.item_kind.as_str(), "node" | "vm" | "container") {
            report.skipped += 1;
            continue;
        }
        let target_id = match &link.target {
            Some(reference) => match refs.get(reference) {
                Some(&id) => Some(id),
                None => {
                    report.skipped += 1;
                    continue;
                }
            },
            None => None,
        };
        let resolve = |reference: &Option<String>| reference.as_ref().and_then(|r| refs.get(r));
        // Clé ou moniteur déjà pris : la ligne de l'instance reste telle quelle.
        let result = db::query(
            "INSERT INTO auto_children
                 (origin_key, source_id, target_id, item_kind, external_name, address, adopted,
                  parent_set, paused, missing_since, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT DO NOTHING",
        )
        .bind(&link.origin_key)
        .bind(resolve(&link.source).copied())
        .bind(target_id)
        .bind(&link.item_kind)
        .bind(&link.external_name)
        .bind(&link.address)
        .bind(i64::from(link.adopted))
        .bind(resolve(&link.parent_set).copied())
        .bind(i64::from(link.paused))
        .bind(&link.missing_since)
        .bind(db::now())
        .bind(db::now())
        .execute(&mut **tx)
        .await
        .context("restauration d'un enfant automatique")?;
        if result.rows_affected() > 0 {
            report.created += 1;
        } else {
            report.skipped += 1;
        }
    }
    Ok(report)
}
