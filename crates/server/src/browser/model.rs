//! Étapes d'un scénario de navigateur : le schéma du conteneur (`POST /v1/run`,
//! `deploy/browser/src/schema.mjs`), vérifié ici avant tout envoi.
//!
//! Les étapes sont rangées dans l'étiquette `steps` de la cible, en tableau
//! JSON, telles que le conteneur les lit. Une étape mal écrite est une erreur
//! de configuration : rien n'est envoyé.
//!
//! | Action | Champs |
//! |---|---|
//! | `goto` | `url` (absolue, ou relative à l'adresse du moniteur) |
//! | `click` | `selector` |
//! | `fill`, `select` | `selector`, `value`, `secret` facultatif |
//! | `press` | `key`, `selector` facultatif |
//! | `wait_for` | `selector` ou `text` (exactement un), `state` (`visible`, `hidden`) |
//! | `assert_text` | `text`, `selector` et `negate` facultatifs |
//! | `assert_url` | exactement un de `equals`, `contains`, `regex` |
//! | `sleep` | `ms` (0 à 10 000) |
//!
//! Chaque étape peut porter un `name`. La première doit être un `goto`.

use reqwest::Url;
use serde_json::{Map, Value};

use super::template::{self, Secrets};

/// Étapes au plus.
pub const MAX_STEPS: usize = 30;
/// Longueur maximale d'un texte d'étape, en caractères.
pub const MAX_STRING: usize = 2048;
/// Longueur maximale d'une expression régulière (`assert_url`).
pub const MAX_REGEX: usize = 512;
/// Pause maximale (`sleep`), en millisecondes.
pub const MAX_SLEEP_MS: u64 = 10_000;

/// Champs admis par action, en plus de `action` et `name`.
const FIELDS: &[(&str, &[&str])] = &[
    ("goto", &["url"]),
    ("click", &["selector"]),
    ("fill", &["selector", "value", "secret"]),
    ("press", &["selector", "key"]),
    ("select", &["selector", "value", "secret"]),
    ("wait_for", &["selector", "text", "state"]),
    ("assert_text", &["text", "selector", "negate"]),
    ("assert_url", &["equals", "contains", "regex"]),
    ("sleep", &["ms"]),
];

/// Un scénario vérifié : les étapes telles que saisies, URL résolues.
#[derive(Debug, Clone)]
pub struct Scenario {
    steps: Vec<Map<String, Value>>,
}

/// Les étapes prêtes à partir : secrets substitués, étapes concernées marquées.
pub struct Rendered {
    pub steps: Vec<Value>,
}

impl std::fmt::Debug for Rendered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rendered({} steps, <redacted>)", self.steps.len())
    }
}

/// Erreur d'une étape, numérotée à partir de 1.
fn at(step: usize, message: impl std::fmt::Display) -> String {
    format!("step {step}: {message}")
}

fn string<'a>(
    step: &'a Map<String, Value>,
    key: &str,
    index: usize,
    required: bool,
    allow_empty: bool,
) -> Result<Option<&'a str>, String> {
    match step.get(key) {
        None | Some(Value::Null) if required => Err(at(index, format!("\"{key}\" is missing"))),
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            if text.chars().count() > MAX_STRING {
                return Err(at(index, format!("\"{key}\" is longer than {MAX_STRING} characters")));
            }
            if text.is_empty() && !allow_empty {
                return Err(at(index, format!("\"{key}\" must not be empty")));
            }
            Ok(Some(text))
        }
        Some(_) => Err(at(index, format!("\"{key}\" must be a string"))),
    }
}

fn boolean(step: &Map<String, Value>, key: &str, index: usize) -> Result<(), String> {
    match step.get(key) {
        None | Some(Value::Null | Value::Bool(_)) => Ok(()),
        Some(_) => Err(at(index, format!("\"{key}\" must be true or false"))),
    }
}

/// Une URL de `goto` : absolue, ou relative à l'adresse ; `http` ou `https`,
/// sans identifiants.
pub fn resolve_url(raw: &str, base: &Url) -> Result<Url, String> {
    let url = base.join(raw.trim()).map_err(|_| format!("\"{raw}\" is not a valid URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https URLs are allowed".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in the URL are not allowed: use the credential field".into());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(format!("\"{raw}\" has no host"));
    }
    Ok(url)
}

impl Scenario {
    /// Lit l'étiquette `steps` (texte JSON) d'une cible dont l'adresse est `base`.
    pub fn parse(raw: &str, base: &Url) -> Result<Self, String> {
        let value: Value = serde_json::from_str(raw)
            .map_err(|error| format!("the steps are not valid JSON: {error}"))?;
        Self::from_value(value, base)
    }

    /// Même vérification sur une valeur déjà lue.
    pub fn from_value(value: Value, base: &Url) -> Result<Self, String> {
        let Value::Array(items) = value else {
            return Err("the steps must be a JSON array".into());
        };
        if items.is_empty() {
            return Err("the scenario has no step: add at least one".into());
        }
        if items.len() > MAX_STEPS {
            return Err(format!("at most {MAX_STEPS} steps are allowed"));
        }
        let mut steps = Vec::with_capacity(items.len());
        for (position, item) in items.into_iter().enumerate() {
            steps.push(check_step(item, position + 1, base)?);
        }
        if steps[0].get("action").and_then(Value::as_str) != Some("goto") {
            return Err(at(1, "the first step must open a page (\"goto\")"));
        }
        Ok(Self { steps })
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Les URL ouvertes par les étapes `goto`, résolues.
    pub fn gotos(&self) -> Vec<Url> {
        self.steps
            .iter()
            .filter(|step| step.get("action").and_then(Value::as_str) == Some("goto"))
            .filter_map(|step| step.get("url").and_then(Value::as_str))
            .filter_map(|url| Url::parse(url).ok())
            .collect()
    }

    /// Les étapes à envoyer : marques remplacées, étape secrète marquée.
    pub fn render(&self, secrets: &Secrets) -> Result<Rendered, String> {
        let mut steps = Vec::with_capacity(self.steps.len());
        for (position, step) in self.steps.iter().enumerate() {
            let mut step = step.clone();
            if let Some(Value::String(value)) = step.get("value")
                && template::has_marks(value)
            {
                let rendered = template::render(value, secrets).map_err(|e| at(position + 1, e))?;
                step.insert("value".into(), Value::String(rendered));
                step.insert("secret".into(), Value::Bool(true));
            }
            steps.push(Value::Object(step));
        }
        Ok(Rendered { steps })
    }
}

/// Vérifie une étape ; renvoie l'objet, URL de `goto` résolue.
fn check_step(item: Value, index: usize, base: &Url) -> Result<Map<String, Value>, String> {
    let Value::Object(mut step) = item else {
        return Err(at(index, "a step must be a JSON object"));
    };
    let action = step.get("action").and_then(Value::as_str).unwrap_or_default().to_string();
    let Some((_, allowed)) = FIELDS.iter().find(|(name, _)| *name == action) else {
        let shown: String = action.chars().take(40).collect();
        return Err(at(index, format!("unknown action \"{shown}\"")));
    };
    for key in step.keys() {
        if key != "action" && key != "name" && !allowed.contains(&key.as_str()) {
            return Err(at(index, format!("\"{key}\" is not allowed for \"{action}\"")));
        }
    }
    string(&step, "name", index, false, true)?;
    // Un secret ne s'écrit que dans la valeur d'un `fill` ou d'un `select`.
    for (key, value) in &step {
        if let Value::String(text) = value
            && key != "value"
            && template::has_marks(text)
        {
            return Err(at(
                index,
                format!(
                    "placeholders such as {{{{secret.password}}}} are only allowed in the value \
                     of a fill or select step, not in \"{key}\""
                ),
            ));
        }
    }
    match action.as_str() {
        "goto" => {
            let raw = string(&step, "url", index, true, false)?.unwrap_or_default();
            let url = resolve_url(raw, base).map_err(|e| at(index, e))?;
            step.insert("url".into(), Value::String(url.to_string()));
        }
        "click" => {
            string(&step, "selector", index, true, false)?;
        }
        "fill" | "select" => {
            string(&step, "selector", index, true, false)?;
            let value = string(&step, "value", index, true, true)?.unwrap_or_default();
            template::fields(value).map_err(|e| at(index, e))?;
            boolean(&step, "secret", index)?;
        }
        "press" => {
            string(&step, "selector", index, false, false)?;
            string(&step, "key", index, true, false)?;
        }
        "wait_for" => {
            let selector = string(&step, "selector", index, false, false)?;
            let text = string(&step, "text", index, false, false)?;
            if selector.is_some() == text.is_some() {
                return Err(at(index, "give exactly one of \"selector\" or \"text\""));
            }
            if let Some(state) = string(&step, "state", index, false, false)?
                && !matches!(state, "visible" | "hidden")
            {
                return Err(at(index, "\"state\" must be visible or hidden"));
            }
        }
        "assert_text" => {
            string(&step, "text", index, true, false)?;
            string(&step, "selector", index, false, false)?;
            boolean(&step, "negate", index)?;
        }
        "assert_url" => {
            let mut given = 0;
            for key in ["equals", "contains", "regex"] {
                if string(&step, key, index, false, false)?.is_some() {
                    given += 1;
                }
            }
            if given != 1 {
                return Err(at(index, "give exactly one of \"equals\", \"contains\" or \"regex\""));
            }
            if let Some(regex) = string(&step, "regex", index, false, false)?
                && regex.chars().count() > MAX_REGEX
            {
                return Err(at(index, format!("\"regex\" is longer than {MAX_REGEX} characters")));
            }
        }
        "sleep" => {
            let ms = step.get("ms").and_then(Value::as_u64);
            if !ms.is_some_and(|ms| ms <= MAX_SLEEP_MS) {
                return Err(at(
                    index,
                    format!("\"ms\" must be a whole number from 0 to {MAX_SLEEP_MS}"),
                ));
            }
        }
        _ => unreachable!("action vérifiée ci-dessus"),
    }
    Ok(step)
}

#[cfg(test)]
mod tests {
    use dumbmonit_proto::Credential;
    use serde_json::json;

    use super::*;

    fn base() -> Url {
        Url::parse("https://app.example.com/").unwrap()
    }

    fn parse(steps: Value) -> Result<Scenario, String> {
        Scenario::from_value(steps, &base())
    }

    #[test]
    fn un_parcours_complet_se_lit_et_resout_les_url() {
        let scenario = parse(json!([
            {"action": "goto", "url": "/login", "name": "Login page"},
            {"action": "fill", "selector": "#user", "value": "{{secret.username}}"},
            {"action": "fill", "selector": "#pass", "value": "{{secret.password}}"},
            {"action": "press", "key": "Enter"},
            {"action": "wait_for", "text": "Dashboard", "state": "visible"},
            {"action": "assert_text", "text": "Welcome", "negate": false},
            {"action": "assert_url", "contains": "/home"},
            {"action": "select", "selector": "#lang", "value": "fr"},
            {"action": "click", "selector": "text=Logout"},
            {"action": "sleep", "ms": 500},
            {"action": "goto", "url": "https://other.example.org/x"}
        ]))
        .unwrap();
        assert_eq!(scenario.len(), 11);
        let gotos: Vec<String> = scenario.gotos().iter().map(Url::to_string).collect();
        assert_eq!(gotos, ["https://app.example.com/login", "https://other.example.org/x"]);
    }

    #[test]
    fn les_erreurs_de_redaction_sont_refusees() {
        let cas = [
            (json!({}), "JSON array"),
            (json!([]), "no step"),
            (json!([{"action": "click", "selector": "a"}]), "first step"),
            (json!([{"action": "goto", "url": "ftp://x/"}]), "http and https"),
            (json!([{"action": "goto", "url": "https://u:p@x/"}]), "credentials"),
            (json!([{"action": "goto", "url": "/", "extra": 1}]), "not allowed"),
            (json!([{"action": "goto", "url": "/"}, {"action": "evaluate"}]), "unknown action"),
            (json!([{"action": "goto", "url": "/"}, {"action": "wait_for"}]), "exactly one"),
            (
                json!([{"action": "goto", "url": "/"}, {"action": "assert_url", "equals": "a", "contains": "b"}]),
                "exactly one",
            ),
            (json!([{"action": "goto", "url": "/"}, {"action": "sleep", "ms": 20000}]), "\"ms\""),
            (
                json!([{"action": "goto", "url": "/?p={{secret.password}}"}]),
                "only allowed in the value",
            ),
            (
                json!([{"action": "goto", "url": "/"}, {"action": "fill", "selector": "a", "value": "{{x}}"}]),
                "unknown placeholder",
            ),
            (
                json!([{"action": "goto", "url": "/"}, {"action": "click", "selector": "x".repeat(3000)}]),
                "longer than",
            ),
        ];
        for (steps, attendu) in cas {
            let error = parse(steps.clone()).unwrap_err();
            assert!(error.contains(attendu), "{steps}: {error}");
        }
        let trop: Vec<Value> = (0..31).map(|_| json!({"action": "goto", "url": "/"})).collect();
        assert!(parse(Value::Array(trop)).unwrap_err().contains("at most 30"));
    }

    #[test]
    fn le_rendu_marque_les_etapes_secretes_sans_toucher_aux_autres() {
        let scenario = parse(json!([
            {"action": "goto", "url": "/"},
            {"action": "fill", "selector": "#u", "value": "{{secret.username}}"},
            {"action": "fill", "selector": "#q", "value": "plain"}
        ]))
        .unwrap();
        let secrets = Secrets::of(&Credential::WebLogin {
            username: "alice".into(),
            password: "pw".into(),
            totp_secret: String::new(),
        });
        let rendered = scenario.render(&secrets).unwrap();
        assert_eq!(rendered.steps[1]["value"], "alice");
        assert_eq!(rendered.steps[1]["secret"], true);
        assert!(rendered.steps[2].get("secret").is_none());
        assert!(!format!("{rendered:?}").contains("alice"));
        // Un secret absent de l'identifiant : erreur qui nomme l'étape.
        let scenario = parse(json!([
            {"action": "goto", "url": "/"},
            {"action": "fill", "selector": "#t", "value": "{{secret.totp}}"}
        ]))
        .unwrap();
        let error = scenario.render(&secrets).unwrap_err();
        assert!(error.starts_with("step 2:"), "{error}");
    }
}
