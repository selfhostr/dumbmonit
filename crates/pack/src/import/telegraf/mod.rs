//! Import d'un `telegraf.conf` : les entrées que DumbMonit sait interroger
//! lui-même deviennent des moniteurs natifs, les autres continuent d'arriver
//! par la réception Telegraf (`/api/telegraf/write`).
//!
//! Contrairement aux modèles Zabbix, le résultat n'est pas un paquet : une
//! entrée `[[inputs.ping]]` décrit déjà une sonde que DumbMonit possède. On
//! produit donc des brouillons de moniteurs (type, adresse, options), que le
//! serveur valide et crée comme n'importe quel import (aperçu, puis lignes
//! cochées). Chaque entrée figure au rapport : reprise, approchée (une partie
//! des réglages n'a pas d'équivalent) ou laissée à la réception.
//!
//! Aucun secret n'est repris : communauté SNMP, identifiants HTTP, en-têtes,
//! jetons restent dans le fichier de l'utilisateur.

mod inputs;

use std::collections::BTreeMap;

use serde::Serialize;
use toml::{Table, Value};

pub use super::{ImportError, Outcome, ReportEntry};

/// Moniteurs produits au plus par un fichier ; au-delà, le rapport le dit.
pub const MAX_MONITORS: usize = 2_000;

/// Période d'interrogation quand ni l'entrée ni `[agent]` n'en donnent.
const DEFAULT_INTERVAL_SECS: u64 = 10;

/// Type de l'équipement qui reçoit les séries d'un hôte Telegraf.
pub const HOST_KIND: &str = "telegraf";

/// Un moniteur à créer.
#[derive(Debug, Clone, Serialize)]
pub struct Monitor {
    /// Entrée d'origine : `inputs.ping`.
    pub input: String,
    pub name: String,
    /// Type DumbMonit : `ping`, `http`, `tcp`, `udp`, `dns`, `tls`, `snmp`, `telegraf`.
    pub kind: &'static str,
    pub address: String,
    pub interval_secs: u64,
    /// Options du type (étiquettes de la cible).
    pub options: BTreeMap<String, String>,
    /// Réglages approchés ou laissés de côté, en anglais.
    pub notes: Vec<String>,
}

/// Une entrée sans sonde équivalente : ses séries passent par la réception.
#[derive(Debug, Clone, Serialize)]
pub struct Ingested {
    pub input: String,
    pub reason: String,
}

/// Résultat de la lecture d'un `telegraf.conf`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TelegrafImport {
    /// `[agent] hostname`, s'il est renseigné.
    pub hostname: Option<String>,
    pub monitors: Vec<Monitor>,
    pub ingested: Vec<Ingested>,
    pub report: Vec<ReportEntry>,
    /// Sorties déclarées (`outputs.influxdb`…), pour rappeler où pointer.
    pub outputs: Vec<String>,
}

impl TelegrafImport {
    fn entry(&mut self, name: &str, outcome: Outcome, reason: impl Into<String>) {
        self.report.push(ReportEntry {
            element: "input".into(),
            name: name.to_string(),
            outcome,
            reason: reason.into(),
        });
    }
}

/// Contexte commun aux entrées : période par défaut, hôte.
pub(crate) struct Defaults {
    pub interval_secs: u64,
    pub hostname: Option<String>,
}

/// Lit un `telegraf.conf` et le convertit.
pub fn convert(text: &str) -> Result<TelegrafImport, ImportError> {
    if text.len() > super::MAX_INPUT_BYTES {
        return Err(ImportError(format!(
            "the file is {} KiB, more than the {} KiB allowed",
            text.len() / 1024,
            super::MAX_INPUT_BYTES / 1024
        )));
    }
    let text = text.trim_start_matches('\u{feff}');
    let root: Table = toml::from_str(text)
        .map_err(|error| ImportError(format!("this is not a valid telegraf.conf: {error}")))?;
    let inputs = match root.get("inputs") {
        Some(Value::Table(inputs)) => inputs,
        _ => {
            return Err(ImportError(
                "this is not a telegraf.conf: it declares no [[inputs.*]] section".into(),
            ));
        }
    };

    let agent = root.get("agent").and_then(Value::as_table);
    let hostname = agent
        .and_then(|agent| agent.get("hostname"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.contains('$'))
        .map(str::to_string);
    let interval_secs = agent
        .and_then(|agent| agent.get("interval"))
        .and_then(Value::as_str)
        .and_then(parse_duration)
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    let defaults = Defaults { interval_secs, hostname: hostname.clone() };

    let mut out = TelegrafImport { hostname, ..TelegrafImport::default() };
    if let Some(Value::Table(outputs)) = root.get("outputs") {
        out.outputs = outputs.keys().map(|name| format!("outputs.{name}")).collect();
    }

    // Les entrées locales (processeur, mémoire, disques…) se regroupent sur un
    // seul équipement : celui qui reçoit les séries de cet hôte.
    let mut host_inputs: Vec<String> = Vec::new();
    for (plugin, value) in inputs {
        let sections: Vec<&Table> = match value {
            Value::Array(items) => items.iter().filter_map(Value::as_table).collect(),
            Value::Table(table) => vec![table],
            _ => Vec::new(),
        };
        let several = sections.len() > 1;
        for (index, section) in sections.into_iter().enumerate() {
            let label = if several {
                format!("inputs.{plugin} #{}", index + 1)
            } else {
                format!("inputs.{plugin}")
            };
            if inputs::HOST_INPUTS.contains(&plugin.as_str()) {
                host_inputs.push(plugin.clone());
                out.entry(
                    &label,
                    Outcome::Converted,
                    "Host metric: kept on the Telegraf host device, received through ingestion.",
                );
                continue;
            }
            inputs::convert(plugin, &label, section, &defaults, &mut out);
        }
    }
    if !host_inputs.is_empty() {
        host_inputs.dedup();
        out.monitors.insert(0, inputs::host_device(&host_inputs, &defaults));
    }
    if out.monitors.len() > MAX_MONITORS {
        let extra = out.monitors.len() - MAX_MONITORS;
        out.monitors.truncate(MAX_MONITORS);
        out.entry(
            "monitors",
            Outcome::Ignored,
            format!("{extra} monitors beyond the {MAX_MONITORS} allowed in one import."),
        );
    }
    Ok(out)
}

/// Durée Telegraf (`10s`, `1m30s`, `500ms`, `2h`) en secondes entières ;
/// `None` si illisible ou nulle.
pub fn parse_duration(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut total_ms: u64 = 0;
    let mut rest = raw;
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
        if digits == 0 {
            return None;
        }
        let number: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit_len = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
        let factor = match &rest[..unit_len] {
            "ms" => 1.0,
            "s" | "" => 1_000.0,
            "m" => 60_000.0,
            "h" => 3_600_000.0,
            "d" => 86_400_000.0,
            "us" | "µs" | "ns" => 0.0,
            _ => return None,
        };
        rest = &rest[unit_len..];
        total_ms = total_ms.saturating_add((number * factor) as u64);
    }
    let secs = total_ms.div_ceil(1_000);
    (secs > 0).then_some(secs)
}

#[cfg(test)]
mod tests {
    use super::parse_duration;

    #[test]
    fn durees_telegraf() {
        assert_eq!(parse_duration("10s"), Some(10));
        assert_eq!(parse_duration("1m30s"), Some(90));
        assert_eq!(parse_duration("2h"), Some(7_200));
        assert_eq!(parse_duration("500ms"), Some(1));
        assert_eq!(parse_duration("1.5s"), Some(2));
        assert_eq!(parse_duration("0s"), None);
        assert_eq!(parse_duration("abc"), None);
        assert_eq!(parse_duration(""), None);
    }
}
