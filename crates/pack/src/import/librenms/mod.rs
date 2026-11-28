//! Définitions LibreNMS : le YAML d'un OS (`includes/definitions/<os>.yaml`) et
//! son YAML de découverte (`includes/definitions/discovery/<os>.yaml`).
//!
//! Le fichier d'OS donne le nom du paquet et les préfixes `sysObjectID` ; la
//! découverte donne les mesures : capteurs (`sensors`), mémoires (`mempools`) et
//! processeurs (`processors`). Un OID n'est repris que s'il est numérique
//! (`num_oid`, ou un champ déjà numérique) : les noms de MIB ne sont pas résolus.
//! Les définitions LibreNMS sont sous licence GPL : rien n'est embarqué,
//! l'utilisateur apporte ses fichiers.

mod pools;
mod sensors;

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use super::ImportError;
use super::out::{Draft, clean_text, numeric_oid};

/// Modules de découverte dont on lit les mesures.
const HANDLED_MODULES: [&str; 3] = ["sensors", "mempools", "processors"];

/// Clés du fichier d'OS dont on se sert ou que l'on sait inutiles à lister.
const OS_KEYS: [&str; 7] = ["os", "text", "type", "group", "icon", "mib_dir", "discovery"];

static TEMPLATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{[^}]*\}\}").expect("expression valide"));
static INDEX_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.?\{\{\s*\$index\s*\}\}$").expect("expression valide"));

/// Vrai si la racine ressemble à un fichier d'OS LibreNMS.
pub(super) fn is_os_definition(root: &Map<String, Value>) -> bool {
    root.get("os").is_some_and(Value::is_string)
        && (root.contains_key("text")
            || root.contains_key("type")
            || root.contains_key("discovery"))
}

/// Vrai si la racine ressemble à un fichier de découverte LibreNMS.
pub(super) fn is_discovery(root: &Map<String, Value>) -> bool {
    let Some(modules) = root.get("modules").and_then(Value::as_object) else { return false };
    let exporter = modules.values().any(|m| m.get("walk").is_some() || m.get("metrics").is_some());
    !exporter && HANDLED_MODULES.iter().any(|name| modules.contains_key(*name))
}

/// Texte d'un champ, qu'il soit chaîne ou nombre.
pub(super) fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// Nombre d'un champ, qu'il soit écrit en chaîne ou en nombre.
pub(super) fn number(value: &Value, key: &str) -> Option<f64> {
    match value.get(key)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Vrai si le texte contient un gabarit `{{ $var }}`.
pub(super) fn has_template(raw: &str) -> bool {
    TEMPLATE.is_match(raw)
}

/// Un libellé sans gabarit : `Fan {{ $name }}` donne `Fan`.
pub(super) fn plain(raw: &str) -> String {
    clean_text(&TEMPLATE.replace_all(raw, ""))
}

/// Où lire un OID : l'OID numérique, et si c'est une colonne de tableau.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Located {
    pub oid: String,
    pub walk: bool,
    /// Vrai si la forme (colonne ou scalaire) est déduite, pas écrite.
    pub guessed: bool,
}

/// Lit un OID LibreNMS : `.1.3.6.1.4.1.99999.2.1.3.{{ $index }}` est une
/// colonne, un OID numérique finissant par `.0` est un scalaire.
pub(super) fn locate(raw: &str) -> Result<Located, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("no OID".into());
    }
    if has_template(raw) {
        let column = INDEX_SUFFIX.replace(raw, "");
        if has_template(&column) {
            return Err(format!("OID \"{raw}\" uses a template other than $index"));
        }
        let oid = numeric_oid(&column).ok_or_else(|| format!("OID \"{raw}\" is not numeric"))?;
        return Ok(Located { oid, walk: true, guessed: false });
    }
    let oid = numeric_oid(raw).ok_or_else(|| {
        format!(
            "needs a numeric OID (num_oid): \"{raw}\" is a MIB name, and DumbMonit does not read \
             MIB files"
        )
    })?;
    if oid.ends_with(".0") {
        Ok(Located { oid, walk: false, guessed: false })
    } else {
        Ok(Located { oid, walk: true, guessed: true })
    }
}

pub(super) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// Facteur d'échelle : `multiplier / divisor`, sans bruit flottant.
pub(super) fn scale(entry: &Value) -> Option<f64> {
    let multiplier = number(entry, "multiplier").unwrap_or(1.0);
    let divisor = number(entry, "divisor").filter(|d| *d != 0.0).unwrap_or(1.0);
    let factor = (multiplier / divisor * 1e9).round() / 1e9;
    ((factor - 1.0).abs() > f64::EPSILON && factor != 0.0).then_some(factor)
}

// ---------------------------------------------------------------------------
// Conversion
// ---------------------------------------------------------------------------

/// Convertit un ou plusieurs fichiers (OS et découverte), déjà lus en arbre.
pub(super) fn convert(docs: &[Value], draft: &mut Draft) -> Result<(), ImportError> {
    let mut os = Vec::new();
    let mut discovery = Vec::new();
    for doc in docs {
        let Some(root) = doc.as_object() else {
            return Err(ImportError("a LibreNMS file must be a YAML mapping".into()));
        };
        if is_discovery(root) {
            discovery.push(doc);
        } else if is_os_definition(root) {
            os.push(doc);
        } else {
            return Err(ImportError(
                "unrecognised LibreNMS file: expected an OS definition (os, text, discovery…) \
                 or a discovery file (modules: sensors, mempools, processors)"
                    .into(),
            ));
        }
    }
    let name = os
        .first()
        .map(|doc| {
            let label = text(doc, "text");
            if label.is_empty() { text(doc, "os") } else { label }
        })
        .or_else(|| discovery.iter().map(|doc| text(doc, "mib")).find(|mib| !mib.is_empty()))
        .unwrap_or_else(|| "librenms".into());
    draft.identify(&name, &format!("Imported from the LibreNMS definition \"{name}\"."));

    for doc in &os {
        os_definition(doc, draft);
    }
    for doc in &discovery {
        discovery_file(doc, draft, &name);
    }
    if discovery.is_empty() {
        draft.ignored(
            "file",
            &name,
            "an OS definition holds no measurement: add its discovery file \
             (includes/definitions/discovery/<os>.yaml)",
        );
    }
    Ok(())
}

fn os_definition(doc: &Value, draft: &mut Draft) {
    let os = text(doc, "os");
    let mut prefixes = Vec::new();
    let mut unmatched = 0usize;
    for rule in list(doc, "discovery") {
        let ids: Vec<String> = match rule.get("sysObjectId") {
            Some(Value::String(one)) => vec![one.clone()],
            Some(Value::Array(many)) => {
                many.iter().filter_map(Value::as_str).map(String::from).collect()
            }
            _ => Vec::new(),
        };
        let before = prefixes.len();
        for id in ids {
            // LibreNMS écrit un préfixe, souvent avec un point final.
            match numeric_oid(id.trim().trim_end_matches('.')) {
                Some(oid) => prefixes.push(oid),
                None => unmatched += 1,
            }
        }
        if prefixes.len() == before {
            unmatched += 1;
        }
    }
    prefixes.sort();
    prefixes.dedup();
    if prefixes.is_empty() {
        draft.partial(
            "os",
            &os,
            "no sysObjectID in the discovery rules: choose the profile on each device, or give \
             a prefix",
        );
    } else {
        draft.converted("sysobjectid", &os, format!("profile matches {}", prefixes.join(", ")));
        draft.suggest_sysobjectid(prefixes);
    }
    if unmatched > 0 {
        draft.ignored(
            "discovery rule",
            &os,
            format!(
                "{unmatched} rules match on sysDescr or another test, which DumbMonit cannot \
                 evaluate: only sysObjectID prefixes are kept"
            ),
        );
    }
    let extra: Vec<&str> = doc
        .as_object()
        .into_iter()
        .flat_map(Map::keys)
        .map(String::as_str)
        .filter(|key| !OS_KEYS.contains(key))
        .collect();
    if !extra.is_empty() {
        draft.ignored("os settings", &os, format!("not used by DumbMonit: {}", extra.join(", ")));
    }
}

fn discovery_file(doc: &Value, draft: &mut Draft, profile: &str) {
    let Some(modules) = doc.get("modules").and_then(Value::as_object) else { return };
    let index = draft.profile(profile);
    for (module, body) in modules {
        match module.as_str() {
            "sensors" => sensors::convert(draft, index, body),
            "mempools" => pools::mempools(draft, index, body),
            "processors" => pools::processors(draft, index, body),
            other => draft.ignored(
                "module",
                other,
                "only sensors, mempools and processors are converted",
            ),
        }
    }
}

/// Une règle d'alerte sur une série : `op` et seuil, sévérité et unité.
pub(super) fn alert(
    draft: &mut Draft,
    title: &str,
    expr: String,
    op: &str,
    threshold: f64,
    severity: &str,
    unit: &str,
) -> bool {
    let mut rule = Map::new();
    rule.insert("title".into(), json!(title));
    rule.insert("expr".into(), json!(expr));
    rule.insert("op".into(), json!(op));
    rule.insert("threshold".into(), json!(threshold));
    rule.insert("severity".into(), json!(severity));
    if !unit.is_empty() {
        rule.insert("unit".into(), json!(unit));
    }
    draft.push_rule(title, rule, "alert rule")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_oid_se_lisent() {
        let column = locate(".1.3.6.1.4.1.99999.2.1.3.{{ $index }}").unwrap();
        assert_eq!(column.oid, "1.3.6.1.4.1.99999.2.1.3");
        assert!(column.walk && !column.guessed);
        let scalar = locate(".1.3.6.1.4.1.99999.1.2.0").unwrap();
        assert!(!scalar.walk);
        assert!(locate("ACME-MIB::temp").is_err());
        assert!(locate(".1.3.6.1.4.1.99999.{{ $a }}.{{ $index }}").is_err());
        assert_eq!(plain("Fan {{ $name }} speed"), "Fan speed");
    }
}
