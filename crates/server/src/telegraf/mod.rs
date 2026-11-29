//! Réception Telegraf : le protocole de ligne InfluxDB, écrit dans
//! VictoriaMetrics sous l'identité d'un équipement DumbMonit.
//!
//! - [`line`] lit le protocole ;
//! - [`tokens`] gère les jetons de réception (`dmi_…`) ;
//! - ce module rattache chaque ligne à un équipement et la convertit en
//!   échantillons.
//!
//! # Rattachement
//!
//! L'étiquette `host` (que Telegraf pose d'office) désigne l'équipement :
//!
//! 1. d'abord la table de correspondance (réglage `telegraf`, sauvegardé) ;
//! 2. sinon l'équipement dont l'adresse ou le nom vaut `host`, sans tenir
//!    compte de la casse, en préférant un équipement « hôte Telegraf », puis
//!    un agent.
//!
//! Une ligne sans équipement est refusée et l'hôte noté (en mémoire) pour que
//! l'interface propose de le rattacher.
//!
//! # Noms
//!
//! Chaque champ numérique devient `telegraf_<mesure>_<champ>` (le champ `value`
//! seul : `telegraf_<mesure>`), puis le préfixe `dumbmonit_` de toute série :
//! le préfixe imposé `telegraf_` interdit de heurter une série interne.

pub mod line;
pub mod tokens;

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result};
use dumbmonit_proto::{MetricKind, Sample, TargetId};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::collectors::{MAX_BACKFILL_MS, MAX_SKEW_AHEAD_MS};
use line::{FieldValue, Line, Precision};

/// Clé du réglage dans la table `settings`.
pub const SETTINGS_KEY: &str = "telegraf";
/// Préfixe imposé de toute série reçue.
pub const METRIC_PREFIX: &str = "telegraf_";
/// Correspondances au plus.
pub const MAX_MAPPINGS: usize = 1_000;
/// Longueur maximale d'un nom d'hôte Telegraf.
pub const MAX_HOST_LEN: usize = 253;
/// Lignes par requête, au plus (Telegraf en envoie 1 000 par défaut).
pub const MAX_LINES: usize = 10_000;
/// Échantillons par requête, au plus : une ligne porte plusieurs champs.
pub const MAX_SAMPLES: usize = 50_000;
/// Longueur maximale d'un nom de série, préfixe compris.
const MAX_NAME_LEN: usize = 200;
/// Étiquettes conservées par série.
const MAX_LABELS: usize = 32;
/// Longueur maximale d'une valeur d'étiquette.
const MAX_LABEL_VALUE: usize = 256;
/// Hôtes inconnus retenus pour l'interface.
const MAX_UNMATCHED: usize = 100;

/// Une correspondance : l'hôte Telegraf et l'équipement qui reçoit ses séries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostMapping {
    pub host: String,
    pub target_id: TargetId,
}

/// Réglage `telegraf`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    #[serde(default)]
    pub hosts: Vec<HostMapping>,
}

impl Settings {
    /// Vérifie et normalise (hôte en minuscules, sans doublon).
    pub fn normalized(mut self) -> Result<Self, String> {
        if self.hosts.len() > MAX_MAPPINGS {
            return Err(format!("At most {MAX_MAPPINGS} host mappings are allowed."));
        }
        let mut seen = std::collections::HashSet::new();
        for mapping in &mut self.hosts {
            mapping.host = mapping.host.trim().to_lowercase();
            if mapping.host.is_empty() || mapping.host.len() > MAX_HOST_LEN {
                return Err(format!(
                    "A host name must be between 1 and {MAX_HOST_LEN} characters."
                ));
            }
            if mapping.host.chars().any(char::is_control) {
                return Err("A host name cannot contain control characters.".into());
            }
            if !seen.insert(mapping.host.clone()) {
                return Err(format!("The host \"{}\" is mapped twice.", mapping.host));
            }
        }
        Ok(self)
    }
}

pub async fn load(pool: &SqlitePool) -> Result<Settings> {
    Ok(crate::auth::settings::get::<Settings>(pool, SETTINGS_KEY).await?.unwrap_or_default())
}

pub async fn save(pool: &SqlitePool, settings: &Settings) -> Result<()> {
    crate::auth::settings::set(pool, SETTINGS_KEY, settings).await
}

/// L'équipement qui reçoit les séries de `host`, s'il y en a un.
pub async fn resolve(
    pool: &SqlitePool,
    settings: &Settings,
    host: &str,
) -> Result<Option<TargetId>> {
    let host = host.trim().to_lowercase();
    if let Some(mapping) = settings.hosts.iter().find(|m| m.host == host) {
        let exists: Option<TargetId> = sqlx::query_scalar("SELECT id FROM targets WHERE id = ?")
            .bind(mapping.target_id)
            .fetch_optional(pool)
            .await
            .context("looking up a mapped device")?;
        if exists.is_some() {
            return Ok(exists);
        }
    }
    sqlx::query_scalar(
        "SELECT id FROM targets WHERE LOWER(address) = ? OR LOWER(name) = ?
         ORDER BY CASE kind WHEN 'telegraf' THEN 0 WHEN 'agent' THEN 1 ELSE 2 END, id
         LIMIT 1",
    )
    .bind(&host)
    .bind(&host)
    .fetch_optional(pool)
    .await
    .context("looking up the device of a Telegraf host")
}

/// Un hôte inconnu, tel que l'interface le montre.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Unmatched {
    pub host: String,
    pub last_seen_ms: i64,
    pub lines: u64,
}

static UNMATCHED: LazyLock<Mutex<HashMap<String, (i64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Note des lignes refusées faute d'équipement pour `host`.
pub fn note_unmatched(host: &str, lines: u64, now_ms: i64) {
    let host: String = host.trim().to_lowercase().chars().take(MAX_HOST_LEN).collect();
    let mut map = UNMATCHED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !map.contains_key(&host)
        && map.len() >= MAX_UNMATCHED
        && let Some(oldest) = map.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone())
    {
        map.remove(&oldest);
    }
    let entry = map.entry(host).or_insert((now_ms, 0));
    entry.0 = now_ms;
    entry.1 += lines;
}

/// Hôtes inconnus, du plus récent au plus ancien, sans ceux rattachés depuis.
pub fn unmatched(settings: &Settings) -> Vec<Unmatched> {
    let mut map = UNMATCHED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    map.retain(|host, _| !settings.hosts.iter().any(|m| &m.host == host));
    let mut list: Vec<Unmatched> = map
        .iter()
        .map(|(host, (at, lines))| Unmatched {
            host: host.clone(),
            last_seen_ms: *at,
            lines: *lines,
        })
        .collect();
    list.sort_by(|a, b| b.last_seen_ms.cmp(&a.last_seen_ms).then(a.host.cmp(&b.host)));
    list
}

/// Oublie un hôte inconnu (rattaché depuis, par nom ou par table).
pub fn forget_unmatched(host: &str) {
    UNMATCHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&host.trim().to_lowercase());
}

/// Nom ou étiquette valide pour Prometheus, en minuscules.
fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '_' })
        .collect();
    if out.chars().next().is_none_or(|c| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// Nom de série d'un champ, ou `None` s'il est trop long.
pub fn series_name(measurement: &str, field: &str) -> Option<String> {
    let measurement = sanitize(measurement);
    let measurement = measurement.trim_start_matches('_');
    let name = if field == "value" {
        format!("{METRIC_PREFIX}{measurement}")
    } else {
        format!("{METRIC_PREFIX}{measurement}_{}", sanitize(field).trim_start_matches('_'))
    };
    (name.len() <= MAX_NAME_LEN).then_some(name)
}

fn truncate(mut value: String) -> String {
    if value.len() > MAX_LABEL_VALUE {
        let mut end = MAX_LABEL_VALUE;
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
    }
    value
}

/// Étiquettes d'une ligne : clés assainies, réservées écartées, bornées.
fn labels(line: &Line) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in &line.tags {
        if out.len() >= MAX_LABELS {
            break;
        }
        let key = sanitize(key);
        // `__name__` et consorts sont des noms internes de Prometheus.
        if key.starts_with("__") || value.is_empty() {
            continue;
        }
        out.insert(key, truncate(value.clone()));
    }
    out
}

/// Ce qu'une ligne a donné.
pub enum Converted {
    Samples(Vec<Sample>),
    /// Refusée, avec la raison.
    Rejected(String),
}

/// Convertit une ligne (déjà rattachée) en échantillons.
pub fn convert(line: &Line, precision: Precision, now_ms: i64) -> Converted {
    let ts = match line.timestamp {
        None => now_ms,
        Some(raw) => match precision.to_ms(raw) {
            Some(ms) if ms >= now_ms - MAX_BACKFILL_MS && ms <= now_ms + MAX_SKEW_AHEAD_MS => ms,
            _ => return Converted::Rejected("timestamp out of the accepted window".into()),
        },
    };
    let labels = labels(line);
    let mut samples = Vec::new();
    for (field, value) in &line.fields {
        let FieldValue::Number(value) = value else { continue };
        let Some(name) = series_name(&line.measurement, field) else {
            return Converted::Rejected(format!("series name too long for field \"{field}\""));
        };
        let mut sample = Sample::new(name, *value, MetricKind::Gauge, ts);
        sample.labels = labels.clone();
        samples.push(sample);
    }
    Converted::Samples(samples)
}

/// L'étiquette `host` d'une ligne.
pub fn host_of(line: &Line) -> Option<&str> {
    line.tags.iter().find(|(key, _)| key == "host").map(|(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_de_series_prefixes() {
        assert_eq!(series_name("cpu", "usage_idle").as_deref(), Some("telegraf_cpu_usage_idle"));
        assert_eq!(series_name("ping", "value").as_deref(), Some("telegraf_ping"));
        assert_eq!(
            series_name("Net.IO", "bytes-recv").as_deref(),
            Some("telegraf_net_io_bytes_recv")
        );
        // Une mesure qui se dirait interne reste sous le préfixe imposé.
        assert_eq!(series_name("dumbmonit_up", "value").as_deref(), Some("telegraf_dumbmonit_up"));
        assert!(series_name(&"x".repeat(300), "y").is_none());
    }

    #[test]
    fn conversion_d_une_ligne() {
        let line = line::parse_line(
            "cpu,host=web01,__name__=evil,cpu=total idle=98,label=\"x\" 1700000000",
        )
        .unwrap();
        let now = 1_700_000_000_000;
        let Converted::Samples(samples) = convert(&line, Precision::Seconds, now) else {
            panic!("ligne refusée")
        };
        assert_eq!(samples.len(), 1, "la chaîne est sautée");
        assert_eq!(samples[0].metric, "telegraf_cpu_idle");
        assert_eq!(samples[0].ts_ms, now);
        assert_eq!(samples[0].labels.get("cpu").map(String::as_str), Some("total"));
        assert!(!samples[0].labels.contains_key("__name__"));
        assert!(matches!(convert(&line, Precision::Nanoseconds, now), Converted::Rejected(_)));
    }

    #[test]
    fn correspondances_normalisees() {
        let settings =
            Settings { hosts: vec![HostMapping { host: " Web01 ".into(), target_id: 3 }] };
        assert_eq!(settings.normalized().unwrap().hosts[0].host, "web01");
        let twice = Settings {
            hosts: vec![
                HostMapping { host: "a".into(), target_id: 1 },
                HostMapping { host: "A".into(), target_id: 2 },
            ],
        };
        assert!(twice.normalized().is_err());
    }

    #[test]
    fn hotes_inconnus_retenus_puis_oublies() {
        note_unmatched("Ghost-Host-Test", 3, 1);
        note_unmatched("ghost-host-test", 2, 5);
        let found = unmatched(&Settings::default());
        let ghost = found.iter().find(|u| u.host == "ghost-host-test").unwrap();
        assert_eq!((ghost.lines, ghost.last_seen_ms), (5, 5));
        forget_unmatched("GHOST-HOST-TEST");
        assert!(!unmatched(&Settings::default()).iter().any(|u| u.host == "ghost-host-test"));
    }
}
