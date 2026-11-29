//! Modules `mempools` et `processors` de la découverte LibreNMS.
//!
//! Une mémoire donne son pourcentage utilisé (`percent_used`) ou, à défaut, ses
//! octets utilisés, libres et totaux ; un processeur donne son taux d'usage.

use serde_json::{Value, json};

use super::{Located, alert, has_template, list, locate, number, plain, text};
use crate::MAX_METRICS;
use crate::import::out::Draft;

/// L'OID d'un champ de mémoire : `<champ>_num_oid`, sinon le champ lui-même.
fn field(entry: &Value, key: &str) -> Option<String> {
    let numeric = text(entry, &format!("{key}_num_oid"));
    let raw = if numeric.is_empty() { text(entry, key) } else { numeric };
    (!raw.is_empty()).then_some(raw)
}

/// Ajoute une mesure ; renvoie son nom de série.
#[allow(clippy::too_many_arguments)]
fn push(
    draft: &mut Draft,
    profile: usize,
    element: &str,
    base: &str,
    label: &str,
    place: &Located,
    unit: &str,
    scale: Option<f64>,
) -> Option<String> {
    // Plafond atteint : inutile de réserver un nom (recherche quadratique).
    if draft.profiles[profile].metrics.len() >= MAX_METRICS {
        draft.ignored("metric", element, format!("more than {MAX_METRICS} metrics in one profile"));
        return None;
    }
    let name = draft.metric_name(base);
    let mut metric = json!({
        "name": name,
        "oid": place.oid,
        "kind": "gauge",
        "label": label,
        "view": if place.walk { "timeseries" } else { "stat" },
    });
    if place.walk {
        metric["walk"] = json!(true);
        metric["view_title"] = json!(label);
    }
    if let Some(factor) = scale {
        metric["scale"] = json!(factor);
    }
    if !unit.is_empty() {
        metric["unit"] = json!(unit);
    }
    draft.push_snmp(profile, metric, "metric", element).then(|| format!("dumbmonit_{name}"))
}

fn finish(draft: &mut Draft, element: &str, name: &str, notes: Vec<String>, done: String) {
    if notes.is_empty() {
        draft.converted(element, name, done);
    } else {
        draft.partial(element, name, notes.join("; "));
    }
}

pub(super) fn mempools(draft: &mut Draft, profile: usize, body: &Value) {
    let entries = list(body, "data");
    if entries.is_empty() {
        draft.ignored("module", "mempools", "no data entries");
    }
    for entry in entries {
        let descr = text(entry, "descr");
        let label = Some(plain(&descr)).filter(|l| !l.is_empty()).unwrap_or("Memory".into());
        let element = format!("mempool: {}", if descr.is_empty() { "Memory" } else { &descr });
        let mut notes = Vec::new();
        if has_template(&descr) {
            notes.push("label template simplified".to_string());
        }
        // `precision` multiplie les octets lus (LibreNMS : taille d'unité d'allocation).
        let precision = number(entry, "precision").filter(|p| *p > 0.0 && *p != 1.0);

        let mut made = Vec::new();
        if let Some(raw) = field(entry, "percent_used") {
            match locate(&raw) {
                Ok(place) => {
                    let base = format!("mempool_{label}_used_percent");
                    let text_label = format!("{label} used");
                    if let Some(series) =
                        push(draft, profile, &element, &base, &text_label, &place, "%", None)
                    {
                        made.push(format!("percent used as {series}"));
                        if let Some(warn) = number(entry, "warn_percent") {
                            let title = format!("{label}: usage high");
                            if alert(draft, &title, series, ">", warn, "warning", "%") {
                                made.push(format!("warn_percent {warn} as an alert rule"));
                            }
                        }
                    }
                }
                Err(reason) => notes.push(format!("percent_used: {reason}")),
            }
        } else {
            for (key, what) in [("used", "used"), ("free", "free"), ("total", "total")] {
                let Some(raw) = field(entry, key) else { continue };
                match locate(&raw) {
                    Ok(place) => {
                        let base = format!("mempool_{label}_{what}_bytes");
                        let text_label = format!("{label} {what}");
                        if let Some(series) = push(
                            draft,
                            profile,
                            &element,
                            &base,
                            &text_label,
                            &place,
                            "B",
                            precision,
                        ) {
                            made.push(format!("{what} bytes as {series}"));
                        }
                    }
                    Err(reason) => notes.push(format!("{key}: {reason}")),
                }
            }
            if !made.is_empty() {
                notes.push("no percent_used: usage percentage is not computed".into());
            }
        }
        if made.is_empty() {
            let why = if notes.is_empty() { "no usable OID".to_string() } else { notes.join("; ") };
            draft.ignored("mempool", &element, why);
        } else {
            finish(draft, "mempool", &element, notes, made.join(", "));
        }
    }
}

pub(super) fn processors(draft: &mut Draft, profile: usize, body: &Value) {
    let entries = list(body, "data");
    if entries.is_empty() {
        draft.ignored("module", "processors", "no data entries");
    }
    for entry in entries {
        let descr = text(entry, "descr");
        let label = Some(plain(&descr)).filter(|l| !l.is_empty()).unwrap_or("CPU".into());
        let element = format!("processor: {}", if descr.is_empty() { "CPU" } else { &descr });
        let raw = field(entry, "num_oid").or_else(|| field(entry, "oid")).unwrap_or_default();
        let place = match locate(&raw) {
            Ok(place) => place,
            Err(reason) => {
                draft.ignored("processor", &element, reason);
                continue;
            }
        };
        let mut notes = Vec::new();
        if place.guessed {
            notes.push("OID not ending in .0 nor {{ $index }}: read as a table column".into());
        }
        if has_template(&descr) {
            notes.push("label template simplified: rows are told apart by their index".into());
        }
        // `precision` : positif, on multiplie ; négatif, on divise.
        let scale = number(entry, "precision").filter(|p| *p != 0.0 && *p != 1.0).map(|p| {
            let factor = if p > 0.0 { p } else { 1.0 / -p };
            (factor * 1e9).round() / 1e9
        });
        let base = format!("processor_{label}_usage");
        let text_label = format!("{label} usage");
        let series = push(draft, profile, &element, &base, &text_label, &place, "%", scale);
        if let Some(series) = series {
            finish(draft, "processor", &element, notes, format!("CPU usage as {series}"));
        }
    }
}
