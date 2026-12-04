//! Tables de valeurs réutilisables : `1` → « OK », `2` → « Degraded ».
//!
//! Une table donne un mot, et un ton, à chaque code d'une mesure ; elle
//! s'applique aux familles qu'on lui rattache, à l'affichage seulement : les
//! séries gardent le code, les règles comparent toujours des nombres. Le
//! mécanisme est celui des mesures `state` du catalogue (`StateMap`) : servir
//! la table dans la description de la famille (`GET /api/collectors`,
//! [`apply`]) suffit pour que la rangée de chiffres d'un équipement écrive le
//! mot et colore la case.
//!
//! L'import d'un export Zabbix en crée une par table de valeurs du modèle
//! (`dumbmonit_pack::import::zabbix_value_maps`), comme l'import de modèle les
//! écrit déjà dans le libellé.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use chrono::{SecondsFormat, Utc};
use dumbmonit_proto::{KindDescription, StateMap};
use serde::{Deserialize, Serialize};

use crate::db::{self, Db};

/// Tables au plus sur une instance.
pub const MAX_MAPS: i64 = 500;
/// Codes au plus par table.
pub const MAX_MAPPINGS: usize = 256;
/// Familles au plus rattachées à une table.
pub const MAX_METRICS: usize = 64;
/// Longueur maximale d'un nom de table ou d'un mot.
pub const MAX_TEXT_LEN: usize = 80;
/// Tons acceptés, ceux du catalogue.
pub const TONES: [&str; 4] = ["ok", "warning", "critical", "neutral"];

/// Un code et son sens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub value: f64,
    pub label: String,
    /// `ok`, `warning`, `critical` ou `neutral` (défaut).
    #[serde(default)]
    pub tone: String,
}

/// Une table, telle que l'API la lit et l'écrit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValueMap {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub mappings: Vec<Mapping>,
    /// Familles où elle s'applique, sans le préfixe `dumbmonit_`.
    #[serde(default)]
    pub metrics: Vec<String>,
    #[serde(default)]
    pub updated_at: String,
}

impl ValueMap {
    /// Vérifie et normalise une saisie : noms bornés, codes uniques, tons
    /// connus, familles sans préfixe ni doublon.
    pub fn validated(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            return Err("The value map needs a name.".into());
        }
        if self.name.chars().count() > MAX_TEXT_LEN {
            return Err(format!("A name has at most {MAX_TEXT_LEN} characters."));
        }
        if self.mappings.is_empty() {
            return Err("Give at least one value and its meaning.".into());
        }
        if self.mappings.len() > MAX_MAPPINGS {
            return Err(format!("A value map holds at most {MAX_MAPPINGS} values."));
        }
        let mut seen = Vec::new();
        for mapping in &mut self.mappings {
            if !mapping.value.is_finite() {
                return Err("Each value must be a number.".into());
            }
            if seen.contains(&mapping.value) {
                return Err(format!("The value {} appears twice.", mapping.value));
            }
            seen.push(mapping.value);
            mapping.label = mapping.label.trim().to_string();
            if mapping.label.is_empty() || mapping.label.chars().count() > MAX_TEXT_LEN {
                return Err(format!(
                    "The meaning of {} must be 1 to {MAX_TEXT_LEN} characters.",
                    mapping.value
                ));
            }
            mapping.tone = mapping.tone.trim().to_ascii_lowercase();
            if mapping.tone.is_empty() {
                mapping.tone = "neutral".into();
            }
            if !TONES.contains(&mapping.tone.as_str()) {
                return Err(format!(
                    "\"{}\" is not a tone: use ok, warning, critical or neutral.",
                    mapping.tone
                ));
            }
        }
        let mut metrics = BTreeSet::new();
        for raw in &self.metrics {
            let name = raw.trim().trim_start_matches("dumbmonit_");
            if name.is_empty() {
                continue;
            }
            let valid = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
            if !valid {
                return Err(format!("\"{raw}\" is not a metric name."));
            }
            metrics.insert(name.to_string());
        }
        if metrics.len() > MAX_METRICS {
            return Err(format!("A value map applies to at most {MAX_METRICS} metrics."));
        }
        self.metrics = metrics.into_iter().collect();
        Ok(self)
    }

    /// Les codes au format du catalogue.
    pub fn states(&self) -> Vec<StateMap> {
        self.mappings
            .iter()
            .map(|m| StateMap {
                value: m.value,
                label: m.label.clone().into(),
                tone: m.tone.clone().into(),
            })
            .collect()
    }
}

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn decode(row: &db::Row) -> Result<ValueMap> {
    let mappings: String = row.try_get("mappings")?;
    let metrics: String = row.try_get("metrics")?;
    Ok(ValueMap {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        mappings: serde_json::from_str(&mappings).unwrap_or_default(),
        metrics: serde_json::from_str(&metrics).unwrap_or_default(),
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn list(pool: &Db) -> Result<Vec<ValueMap>> {
    let rows =
        db::query("SELECT id, name, mappings, metrics, updated_at FROM value_maps ORDER BY name")
            .fetch_all(pool)
            .await
            .context("lecture des tables de valeurs")?;
    rows.iter().map(decode).collect()
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<ValueMap>> {
    let row =
        db::query("SELECT id, name, mappings, metrics, updated_at FROM value_maps WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("lecture d'une table de valeurs")?;
    row.as_ref().map(decode).transpose()
}

/// Le nom est-il déjà pris (par une autre table que `except`) ?
pub async fn name_taken(pool: &Db, name: &str, except: Option<i64>) -> Result<bool> {
    let found: Option<i64> = db::query_scalar("SELECT id FROM value_maps WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await
        .context("recherche d'une table de valeurs")?;
    Ok(found.is_some_and(|id| Some(id) != except))
}

/// Crée une table déjà validée.
pub async fn create(pool: &Db, map: &ValueMap) -> Result<i64> {
    let count: i64 = db::query_scalar("SELECT COUNT(*) FROM value_maps")
        .fetch_one(pool)
        .await
        .context("comptage des tables de valeurs")?;
    if count >= MAX_MAPS {
        bail!("at most {MAX_MAPS} value maps");
    }
    let id: i64 = db::query_scalar(
        "INSERT INTO value_maps (name, mappings, metrics, updated_at) VALUES (?, ?, ?, ?)
         RETURNING id",
    )
    .bind(&map.name)
    .bind(serde_json::to_string(&map.mappings)?)
    .bind(serde_json::to_string(&map.metrics)?)
    .bind(now_text())
    .fetch_one(pool)
    .await
    .context("création de la table de valeurs")?;
    Ok(id)
}

/// Remplace une table déjà validée ; `false` si elle n'existe pas.
pub async fn update(pool: &Db, id: i64, map: &ValueMap) -> Result<bool> {
    let updated = db::query(
        "UPDATE value_maps SET name = ?, mappings = ?, metrics = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&map.name)
    .bind(serde_json::to_string(&map.mappings)?)
    .bind(serde_json::to_string(&map.metrics)?)
    .bind(now_text())
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour de la table de valeurs")?;
    Ok(updated.rows_affected() > 0)
}

/// Efface une table ; renvoie son nom si elle existait.
pub async fn delete(pool: &Db, id: i64) -> Result<Option<String>> {
    let name: Option<String> =
        db::query_scalar("DELETE FROM value_maps WHERE id = ? RETURNING name")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("suppression de la table de valeurs")?;
    Ok(name)
}

/// Applique les tables aux familles décrites : une famille rattachée devient
/// une mesure `state` dont les codes sont ceux de la table. Une famille que
/// plusieurs tables revendiquent prend la première par nom.
pub fn apply(kinds: &mut [KindDescription], maps: &[ValueMap]) {
    if maps.is_empty() {
        return;
    }
    let mut by_metric: HashMap<&str, &ValueMap> = HashMap::new();
    for map in maps {
        for metric in &map.metrics {
            by_metric.entry(metric.as_str()).or_insert(map);
        }
    }
    for kind in kinds {
        for metric in &mut kind.metrics {
            if let Some(map) = by_metric.get(&*metric.name) {
                metric.kind = "state".into();
                metric.states = map.states();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dumbmonit_proto::MetricDescription;

    fn map(metrics: &[&str]) -> ValueMap {
        ValueMap {
            id: 0,
            name: " UPS status ".into(),
            mappings: vec![
                Mapping { value: 1.0, label: " OK ".into(), tone: "ok".into() },
                Mapping { value: 2.0, label: "Degraded".into(), tone: String::new() },
            ],
            metrics: metrics.iter().map(|m| m.to_string()).collect(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn a_value_map_is_normalised_and_checked() {
        let ok = map(&["dumbmonit_ups_status", "ups_status", " "]).validated().unwrap();
        assert_eq!(ok.name, "UPS status");
        assert_eq!(ok.metrics, vec!["ups_status"]);
        assert_eq!(ok.mappings[0].label, "OK");
        assert_eq!(ok.mappings[1].tone, "neutral");

        let mut twice = map(&[]);
        twice.mappings[1].value = 1.0;
        assert!(twice.validated().is_err());
        let mut tone = map(&[]);
        tone.mappings[0].tone = "pink".into();
        assert!(tone.validated().is_err());
        assert!(map(&["bad name"]).validated().is_err());
        let mut empty = map(&[]);
        empty.mappings.clear();
        assert!(empty.validated().is_err());
    }

    #[test]
    fn an_attached_metric_becomes_a_state_with_the_map_codes() {
        let mut kinds = vec![KindDescription {
            metrics: vec![
                MetricDescription { name: "ups_status".into(), ..Default::default() },
                MetricDescription { name: "ups_load_percent".into(), ..Default::default() },
            ],
            ..Default::default()
        }];
        apply(&mut kinds, &[map(&["ups_status"]).validated().unwrap()]);
        let status = &kinds[0].metrics[0];
        assert_eq!(status.kind, "state");
        assert_eq!(status.states.len(), 2);
        assert_eq!(status.states[1].label, "Degraded");
        assert_ne!(kinds[0].metrics[1].kind, "state", "the others are untouched");
        assert!(kinds[0].metrics[1].states.is_empty());
    }
}
