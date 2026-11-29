//! Module `sensors` de la découverte LibreNMS : une classe par type de capteur
//! (`temperature`, `state`, `fanspeed`…), chacune avec une liste `data`.
//!
//! Un capteur devient une mesure SNMP (colonne parcourue si l'OID porte
//! `{{ $index }}`, scalaire sinon) ; ses limites deviennent des règles
//! d'alerte, et les états d'un capteur `state` des règles par gravité.

use serde_json::{Value, json};

use super::{Located, alert, has_template, list, locate, number, plain, scale, text};
use crate::MAX_METRICS;
use crate::import::out::{Draft, numeric_oid, with_states};

/// Unité DumbMonit d'une classe de capteur LibreNMS (vide : sans unité).
fn unit_of(class: &str) -> &'static str {
    match class {
        "temperature" => "C",
        "voltage" => "V",
        "current" => "A",
        "power" => "W",
        "apparent_power" => "VA",
        "frequency" => "Hz",
        "fanspeed" => "rpm",
        "humidity" | "percent" | "load" | "charge" => "%",
        "dbm" => "dBm",
        "airflow" => "cfm",
        "pressure" => "kPa",
        "runtime" => "min",
        "power_consumed" => "kWh",
        "snr" => "dB",
        "signal" => "dBm",
        _ => "",
    }
}

pub(super) fn convert(draft: &mut Draft, profile: usize, body: &Value) {
    let Some(classes) = body.as_object() else {
        draft.ignored("module", "sensors", "not a mapping of sensor classes");
        return;
    };
    for (class, content) in classes {
        if class == "pre-cache" {
            draft.ignored(
                "pre-cache",
                class,
                "LibreNMS pre-fetches these tables; DumbMonit reads each OID itself",
            );
            continue;
        }
        let entries = list(content, "data");
        if entries.is_empty() {
            draft.ignored("sensor class", class, "no data entries");
            continue;
        }
        for entry in entries {
            one(draft, profile, class, entry);
        }
    }
}

/// Le texte de l'OID à lire : `num_oid`, sinon un champ déjà numérique.
fn source(entry: &Value) -> String {
    for key in ["num_oid", "value", "oid"] {
        let raw = text(entry, key);
        if key == "num_oid" && !raw.is_empty() {
            return raw;
        }
        if has_template(&raw) || numeric_oid(&raw).is_some() {
            return raw;
        }
    }
    let name = text(entry, "value");
    if name.is_empty() { text(entry, "oid") } else { name }
}

/// Les états d'un capteur : (valeur, gravité LibreNMS, texte).
fn states(entry: &Value) -> Vec<(String, i64, String)> {
    list(entry, "states")
        .iter()
        .map(|state| {
            let generic = number(state, "generic").map_or(3, |g| g as i64);
            (text(state, "value"), generic, text(state, "descr"))
        })
        .filter(|(value, _, _)| !value.is_empty())
        .collect()
}

fn one(draft: &mut Draft, profile: usize, class: &str, entry: &Value) {
    let descr = text(entry, "descr");
    let label = Some(plain(&descr)).filter(|l| !l.is_empty()).unwrap_or_else(|| class.to_string());
    let shown = if descr.is_empty() { text(entry, "oid") } else { descr.clone() };
    let element = format!("{class}: {shown}");

    let Located { oid, walk, guessed } = match locate(&source(entry)) {
        Ok(found) => found,
        Err(reason) => {
            draft.ignored("sensor", &element, reason);
            return;
        }
    };
    let mut notes = Vec::new();
    if guessed {
        notes.push("OID not ending in .0 nor {{ $index }}: read as a table column".to_string());
    }
    if walk && has_template(&descr) {
        notes.push("label template simplified: rows are told apart by their index".into());
    }
    for (key, note) in [
        ("user_func", "user_func (a PHP conversion) ignored: raw value kept"),
        ("offset", "offset ignored: raw value kept"),
        ("skip_values", "skip_values ignored: every row is kept"),
    ] {
        if entry.get(key).is_some() {
            notes.push(note.to_string());
        }
    }

    let is_state = class == "state";
    let pairs = if is_state { states(entry) } else { Vec::new() };
    if is_state && pairs.is_empty() {
        notes.push("no states listed: the value is kept as a raw code".into());
    }
    let texts: Vec<(String, String)> =
        pairs.iter().map(|(value, _, descr)| (value.clone(), descr.clone())).collect();
    let unit = unit_of(class);
    let shown_label = with_states(&label, &texts);
    if !texts.is_empty() {
        notes.push("state texts are written in the label; the series keeps the code".into());
    }

    // Plafond atteint : inutile de réserver un nom (la recherche d'un nom libre
    // est linéaire, donc quadratique sur des milliers de capteurs identiques).
    if draft.profiles[profile].metrics.len() >= MAX_METRICS {
        draft.ignored(
            "sensor",
            &element,
            format!("more than {MAX_METRICS} metrics in one profile"),
        );
        return;
    }
    let name = draft.metric_name(&format!("{class}_{label}"));
    let mut metric = json!({
        "name": name,
        "oid": oid,
        "kind": "gauge",
        "label": shown_label,
        "view": if walk { "timeseries" } else { "stat" },
    });
    if walk {
        metric["walk"] = json!(true);
        metric["view_title"] = json!(label);
    }
    if let Some(factor) = scale(entry) {
        metric["scale"] = json!(factor);
    }
    if !unit.is_empty() {
        metric["unit"] = json!(unit);
    }
    if !draft.push_snmp(profile, metric, "sensor", &element) {
        return;
    }

    let mut made = Vec::new();
    let series = format!("dumbmonit_{name}");
    if is_state {
        state_rules(draft, &label, &series, &pairs, &mut notes, &mut made);
    } else {
        limit_rules(draft, &label, &series, unit, entry, &mut notes, &mut made);
    }
    if notes.is_empty() {
        let extra = if made.is_empty() { String::new() } else { format!(", {}", made.join(", ")) };
        draft.converted("sensor", &element, format!("SNMP metric {name}{extra}"));
    } else {
        notes.extend(made);
        draft.partial("sensor", &element, notes.join("; "));
    }
}

/// `high_limit`, `warn_limit`, `low_limit`, `low_warn_limit` → règles.
fn limit_rules(
    draft: &mut Draft,
    label: &str,
    series: &str,
    unit: &str,
    entry: &Value,
    notes: &mut Vec<String>,
    made: &mut Vec<String>,
) {
    let limits = [
        ("high_limit", ">", "critical", "critical high"),
        ("warn_limit", ">", "warning", "high"),
        ("low_limit", "<", "critical", "critical low"),
        ("low_warn_limit", "<", "warning", "low"),
    ];
    for (key, op, severity, what) in limits {
        if entry.get(key).is_none() {
            continue;
        }
        let Some(threshold) = number(entry, key) else {
            notes.push(format!("{key} is not a number: no alert rule"));
            continue;
        };
        let title = format!("{label}: {what}");
        if alert(draft, &title, series.to_string(), op, threshold, severity, unit) {
            made.push(format!("{key} {threshold} as an alert rule"));
        }
    }
}

/// Une règle par gravité : `generic` 1 avertit, 2 est critique, 0 est normal,
/// 3 (inconnu) n'alerte pas.
fn state_rules(
    draft: &mut Draft,
    label: &str,
    series: &str,
    pairs: &[(String, i64, String)],
    notes: &mut Vec<String>,
    made: &mut Vec<String>,
) {
    for (generic, severity) in [(1, "warning"), (2, "critical")] {
        let terms: Vec<String> = pairs
            .iter()
            .filter(|(_, g, _)| *g == generic)
            .filter_map(|(value, _, _)| value.parse::<f64>().ok())
            .map(|value| format!("({series} == bool {value})"))
            .collect();
        if terms.is_empty() {
            continue;
        }
        let title = format!("{label}: state {severity}");
        if alert(draft, &title, terms.join(" + "), ">", 0.0, severity, "") {
            made.push(format!("generic {generic} states as a {severity} rule"));
        }
    }
    if pairs.iter().any(|(_, g, _)| *g == 3) {
        notes.push("generic 3 (unknown) states raise no alert".into());
    }
}
