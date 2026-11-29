//! Section `telegraf` du lot : jetons de réception (empreintes seulement,
//! migration 0340) et table de correspondance des hôtes (réglage `telegraf`).
//!
//! Un équipement de la table est désigné par sa référence (`type|adresse`),
//! comme partout dans le lot. Un jeton déjà présent (même empreinte) est
//! laissé tel quel ; la table du lot remplace celle de l'instance, sans les
//! correspondances dont l'équipement manque.

use std::collections::HashMap;

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::db::{self, Db};
use crate::telegraf::{HostMapping, SETTINGS_KEY, Settings};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleTelegraf {
    #[serde(default)]
    pub tokens: Vec<BundleTelegrafToken>,
    #[serde(default)]
    pub hosts: Vec<BundleTelegrafHost>,
}

impl BundleTelegraf {
    pub fn count(&self) -> usize {
        self.tokens.len() + self.hosts.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleTelegrafToken {
    pub name: String,
    pub prefix: String,
    /// Empreinte SHA-256 en base64 : le jeton lui-même n'est jamais conservé.
    pub token_hash: String,
    #[serde(default)]
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleTelegrafHost {
    pub host: String,
    /// Référence de l'équipement (`type|adresse`).
    pub target: String,
}

pub async fn collect(pool: &Db, refs: &HashMap<i64, String>) -> Result<BundleTelegraf> {
    let rows = db::query(
        "SELECT name, prefix, token_hash, created_by, created_at FROM telegraf_tokens ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des jetons Telegraf")?;
    let tokens = rows
        .iter()
        .map(|row| {
            Ok(BundleTelegrafToken {
                name: row.try_get("name")?,
                prefix: row.try_get("prefix")?,
                token_hash: BASE64.encode(row.try_get::<Vec<u8>, _>("token_hash")?),
                created_by: row.try_get("created_by")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let hosts = crate::telegraf::load(pool)
        .await?
        .hosts
        .into_iter()
        .filter_map(|m| {
            refs.get(&m.target_id).map(|r| BundleTelegrafHost { host: m.host, target: r.clone() })
        })
        .collect();
    Ok(BundleTelegraf { tokens, hosts })
}

pub(crate) async fn restore(
    tx: &mut db::Tx,
    bundle: &BundleTelegraf,
    refs: &HashMap<String, i64>,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("telegraf");
    for token in &bundle.tokens {
        let what = format!("Telegraf token \"{}\"", token.name);
        let Ok(hash) = BASE64.decode(&token.token_hash) else {
            report.refused(&what, &anyhow::anyhow!("its fingerprint is not valid base64"));
            continue;
        };
        let known: Option<i64> =
            db::query_scalar("SELECT id FROM telegraf_tokens WHERE token_hash = ?")
                .bind(&hash)
                .fetch_optional(&mut **tx)
                .await
                .context("recherche du jeton Telegraf")?;
        if known.is_some() {
            report.skipped += 1;
            continue;
        }
        tx.savepoint().await?;
        let result = db::query(
            "INSERT INTO telegraf_tokens (name, prefix, token_hash, created_by, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&token.name)
        .bind(&token.prefix)
        .bind(&hash)
        .bind(&token.created_by)
        .bind(&token.created_at)
        .execute(&mut **tx)
        .await;
        match tx.settle(result).await? {
            Ok(_) => report.created += 1,
            Err(error) => report.refused(&what, &error.into()),
        }
    }

    if bundle.hosts.is_empty() {
        return Ok(report);
    }
    let mut hosts = Vec::new();
    for item in &bundle.hosts {
        match refs.get(&item.target) {
            Some(id) => hosts.push(HostMapping { host: item.host.clone(), target_id: *id }),
            None => {
                report.skipped += 1;
                report.notes.push(format!(
                    "Telegraf host \"{}\": its device is not in this backup; mapping skipped.",
                    item.host
                ));
            }
        }
    }
    let settings = match (Settings { hosts }).normalized() {
        Ok(settings) => settings,
        Err(error) => {
            report.skipped += 1;
            report.notes.push(format!("The Telegraf host mappings are unreadable: {error}"));
            return Ok(report);
        }
    };
    db::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(SETTINGS_KEY)
    .bind(serde_json::to_vec(&settings)?)
    .execute(&mut **tx)
    .await
    .context("réglage des hôtes Telegraf")?;
    report.updated += 1;
    Ok(report)
}
