//! Section `variables` du lot : variables globales (migration 0382), leur
//! valeur en clair dans le lot — lui-même chiffré par la phrase de passe — et
//! rechiffrée par la clé de l'instance restaurée ; tables de valeurs et les
//! familles qu'elles décrivent.
//!
//! Une variable ou une table déjà présente sous le même nom est remplacée :
//! c'est la sauvegarde qui fait foi, comme pour les réglages.

use anyhow::{Context, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::crypto::Cipher;
use crate::db::{self, Db};
use crate::value_maps::{Mapping, ValueMap};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BundleVariables {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<BundleVariable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value_maps: Vec<BundleValueMap>,
}

impl BundleVariables {
    pub fn count(&self) -> usize {
        self.variables.len() + self.value_maps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleVariable {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub secret: bool,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BundleValueMap {
    pub name: String,
    pub mappings: Vec<Mapping>,
    #[serde(default)]
    pub metrics: Vec<String>,
}

pub async fn collect(pool: &Db, cipher: &Cipher) -> Result<BundleVariables> {
    let variables = crate::variables::list(pool, cipher)
        .await?
        .into_iter()
        .map(|variable| BundleVariable {
            name: variable.name,
            description: variable.description,
            secret: variable.secret,
            value: variable.value,
        })
        .collect();
    let value_maps = crate::value_maps::list(pool)
        .await?
        .into_iter()
        .map(|map| BundleValueMap { name: map.name, mappings: map.mappings, metrics: map.metrics })
        .collect();
    Ok(BundleVariables { variables, value_maps })
}

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) async fn restore(
    tx: &mut db::Tx,
    cipher: &Cipher,
    bundle: &BundleVariables,
) -> Result<SectionReport> {
    let mut report = SectionReport::new("variables");
    for variable in &bundle.variables {
        let what = format!("Variable {}", crate::variables::reference(&variable.name));
        let input = crate::variables::VariableInput {
            name: variable.name.clone(),
            description: variable.description.clone(),
            secret: variable.secret,
            value: Some(variable.value.clone()),
        };
        let input = match input.validated() {
            Ok(input) => input,
            Err(why) => {
                report.skipped += 1;
                report.notes.push(format!("{what}: {why}"));
                continue;
            }
        };
        let value = input.value.as_deref().unwrap_or_default();
        let known: Option<i64> = db::query_scalar("SELECT id FROM global_variables WHERE name = ?")
            .bind(&input.name)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche de la variable")?;
        tx.savepoint().await?;
        let result = match known {
            Some(id) => {
                db::query(
                    "UPDATE global_variables
                 SET description = ?, secret = ?, value_enc = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&input.description)
                .bind(i64::from(input.secret))
                .bind(cipher.encrypt(value.as_bytes())?)
                .bind(now_text())
                .bind(id)
                .execute(&mut **tx)
                .await
            }
            None => db::query(
                "INSERT INTO global_variables (name, description, secret, value_enc, updated_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&input.name)
            .bind(&input.description)
            .bind(i64::from(input.secret))
            .bind(cipher.encrypt(value.as_bytes())?)
            .bind(now_text())
            .execute(&mut **tx)
            .await,
        };
        match tx.settle(result).await? {
            Ok(_) if known.is_some() => report.updated += 1,
            Ok(_) => report.created += 1,
            Err(error) => report.refused(&what, &error.into()),
        }
    }

    for item in &bundle.value_maps {
        let what = format!("Value map \"{}\"", item.name);
        let candidate = ValueMap {
            id: 0,
            name: item.name.clone(),
            mappings: item.mappings.clone(),
            metrics: item.metrics.clone(),
            updated_at: String::new(),
        };
        let map = match candidate.validated() {
            Ok(map) => map,
            Err(why) => {
                report.skipped += 1;
                report.notes.push(format!("{what}: {why}"));
                continue;
            }
        };
        let known: Option<i64> = db::query_scalar("SELECT id FROM value_maps WHERE name = ?")
            .bind(&map.name)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche de la table de valeurs")?;
        tx.savepoint().await?;
        let result = match known {
            Some(id) => {
                db::query(
                    "UPDATE value_maps SET mappings = ?, metrics = ?, updated_at = ? WHERE id = ?",
                )
                .bind(serde_json::to_string(&map.mappings)?)
                .bind(serde_json::to_string(&map.metrics)?)
                .bind(now_text())
                .bind(id)
                .execute(&mut **tx)
                .await
            }
            None => db::query(
                "INSERT INTO value_maps (name, mappings, metrics, updated_at) VALUES (?, ?, ?, ?)",
            )
            .bind(&map.name)
            .bind(serde_json::to_string(&map.mappings)?)
            .bind(serde_json::to_string(&map.metrics)?)
            .bind(now_text())
            .execute(&mut **tx)
            .await,
        };
        match tx.settle(result).await? {
            Ok(_) if known.is_some() => report.updated += 1,
            Ok(_) => report.created += 1,
            Err(error) => report.refused(&what, &error.into()),
        }
    }
    Ok(report)
}
