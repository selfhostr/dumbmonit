//! Résultat d'un passage : ce que l'API montre, ce que la base garde, et ce
//! que le planificateur écrit.
//!
//! | `error.kind` du conteneur | Verdict |
//! |---|---|
//! | aucun | échantillons, `probe_success = 1` |
//! | `assertion` (vérification, attente, clic…) | échantillons, `probe_success = 0`, `browser_failed_step` |
//! | `navigation` (DNS, connexion, TLS, statut ≥ 400 de la page) | [`ProbeError::Unreachable`] : panne |
//! | `timeout` (budget total) | [`ProbeError::Timeout`] |
//! | `blocked` (page principale filtrée) | [`ProbeError::Config`], qui nomme `allow_private_targets` |
//!
//! # Métriques
//!
//! | Métrique | Sens |
//! |---|---|
//! | `probe_success`, `probe_duration_seconds` | Communes aux sondes, étiquette `probe = browser`. |
//! | `browser_duration_seconds` | Durée du passage mesurée par le conteneur. |
//! | `browser_step_duration_seconds` | Durée de chaque étape (`step`, `action`). |
//! | `browser_step_success` | 1 réussie, 0 en échec, 2 non jouée (`step`, `action`). |
//! | `browser_failed_step` | Rang de l'étape en échec, 0 si le passage a réussi. |
//! | `browser_blocked_requests` | Requêtes du navigateur refusées par le filtre réseau. |

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dumbmonit_proto::{MetricKind, ProbeError, Sample};
use serde::Serialize;

use super::client::{Blocked, RunError, RunResponse, StepResult};
use super::template::{bare_url, scrub};

/// Taille maximale d'une capture gardée.
pub const MAX_SCREENSHOT_BYTES: usize = 512 * 1024;

/// Valeurs de `browser_step_success`.
const STEP_PASSED: f64 = 1.0;
const STEP_FAILED: f64 = 0.0;
const STEP_SKIPPED: f64 = 2.0;

/// Capture décodée, gardée en base (pas dans le JSON de l'API).
#[derive(Clone)]
pub struct Shot {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Shot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shot({}, {} bytes)", self.mime, self.bytes.len())
    }
}

/// Un passage, nettoyé de tout secret.
#[derive(Debug, Clone, Serialize)]
pub struct RunResult {
    pub ran_at: String,
    pub ok: bool,
    pub duration_ms: u64,
    pub failed_step: Option<u32>,
    pub error: Option<RunError>,
    pub steps: Vec<StepResult>,
    pub blocked_requests: Vec<Blocked>,
    pub final_url: Option<String>,
    /// Une capture accompagne ce passage.
    pub has_screenshot: bool,
    #[serde(skip)]
    pub screenshot: Option<Shot>,
    /// Budget du passage, pour [`ProbeError::Timeout`].
    #[serde(skip)]
    pub budget: Duration,
}

impl RunResult {
    /// Lit la réponse du conteneur : chaque texte est nettoyé des valeurs de
    /// `secrets`, la capture est décodée et écartée si elle n'est pas une
    /// image JPEG ou PNG de 512 Kio au plus.
    pub fn from_response(response: RunResponse, secrets: &[String], budget: Duration) -> Self {
        let clean = |text: &str| scrub(text, secrets);
        let steps = response
            .steps
            .into_iter()
            .map(|step| StepResult {
                name: step.name.map(|name| clean(&name)),
                url: step.url.map(|url| clean(&bare_url(&url))),
                error: step.error.map(|error| clean(&error)),
                ..step
            })
            .collect();
        let blocked_requests = response
            .blocked_requests
            .into_iter()
            .take(50)
            .map(|blocked| Blocked { url: clean(&bare_url(&blocked.url)), reason: blocked.reason })
            .collect();
        let screenshot = response.screenshot.and_then(|shot| {
            let mime = shot.mime.to_ascii_lowercase();
            if !matches!(mime.as_str(), "image/jpeg" | "image/png") {
                return None;
            }
            let bytes = BASE64.decode(shot.base64.as_bytes()).ok()?;
            (!bytes.is_empty() && bytes.len() <= MAX_SCREENSHOT_BYTES)
                .then_some(Shot { mime, bytes })
        });
        Self {
            ran_at: crate::db::now(),
            ok: response.ok && response.error.is_none(),
            duration_ms: response.duration_ms,
            failed_step: if response.ok { None } else { response.failed_step },
            error: response
                .error
                .map(|error| RunError { kind: error.kind, message: clean(&error.message) }),
            steps,
            blocked_requests,
            final_url: response.final_url.map(|url| clean(&bare_url(&url))),
            has_screenshot: screenshot.is_some(),
            screenshot,
            budget,
        }
    }

    /// Le verdict pour le planificateur : des échantillons, ou l'erreur qui
    /// interrompt la série.
    pub fn verdict(&self) -> Result<Vec<Sample>, ProbeError> {
        match self.error.as_ref().map(|error| (error.kind.as_str(), error.message.as_str())) {
            None | Some(("assertion", _)) => Ok(self.samples()),
            Some(("navigation", message)) => Err(ProbeError::Unreachable(message.to_string())),
            Some(("timeout", _)) => Err(ProbeError::Timeout(self.budget)),
            Some(("blocked", message)) => Err(ProbeError::Config(format!(
                "the browser refused to open the page ({message}): it resolves to an address \
                 only the DumbMonit host can reach. Enable the option \"{}\" on this monitor if \
                 you really mean it.",
                dumbmonit_collectors::uptime::guard::OPTION
            ))),
            Some((kind, message)) => {
                Err(ProbeError::Config(format!("browser run failed ({kind}): {message}")))
            }
        }
    }

    /// Les échantillons d'un passage arrivé au bout (réussi ou vérification
    /// manquée).
    fn samples(&self) -> Vec<Sample> {
        let now = chrono::Utc::now().timestamp_millis();
        let seconds = self.duration_ms as f64 / 1000.0;
        let gauge = |name: &str, value: f64| Sample::new(name, value, MetricKind::Gauge, now);
        let probe = |name: &str, value: f64| gauge(name, value).with_label("probe", "browser");
        let mut samples = vec![
            probe("probe_success", if self.ok { 1.0 } else { 0.0 }),
            probe("probe_duration_seconds", seconds),
            gauge("browser_duration_seconds", seconds),
            gauge("browser_failed_step", f64::from(self.failed_step.unwrap_or(0))),
            gauge("browser_blocked_requests", self.blocked_requests.len() as f64),
        ];
        if !self.ok {
            // Même série de présence que les autres sondes : « pourquoi » sans
            // interpréter les autres mesures.
            samples.push(probe("probe_failure_info", 1.0).with_label("reason", "payload"));
        }
        for step in &self.steps {
            let label = step.index.to_string();
            let action = if step.action.is_empty() { "unknown" } else { step.action.as_str() };
            let state = match step.ok {
                Some(true) => STEP_PASSED,
                Some(false) => STEP_FAILED,
                None => STEP_SKIPPED,
            };
            samples.push(
                gauge("browser_step_success", state)
                    .with_label("step", label.clone())
                    .with_label("action", action),
            );
            if step.ok.is_some() {
                samples.push(
                    gauge("browser_step_duration_seconds", step.duration_ms as f64 / 1000.0)
                        .with_label("step", label)
                        .with_label("action", action),
                );
            }
        }
        samples
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn response(body: serde_json::Value) -> RunResponse {
        serde_json::from_value(body).expect("réponse lisible")
    }

    fn value(samples: &[Sample], metric: &str, step: Option<&str>) -> Option<f64> {
        samples
            .iter()
            .find(|s| s.metric == metric && s.labels.get("step").map(String::as_str) == step)
            .map(|s| s.value)
    }

    #[test]
    fn une_verification_manquee_ecrit_un_zero_et_letape() {
        let run = RunResult::from_response(
            response(json!({
                "ok": false, "duration_ms": 4210, "failed_step": 2,
                "error": {"kind": "assertion", "message": "text 'alice-pw' not found"},
                "steps": [
                    {"index": 1, "action": "goto", "ok": true, "duration_ms": 812, "status": 200},
                    {"index": 2, "action": "assert_text", "ok": false, "duration_ms": 3000,
                     "error": "text 'alice-pw' not found"},
                    {"index": 3, "action": "click", "ok": null, "duration_ms": 0}
                ],
                "blocked_requests": [{"url": "http://169.254.169.254/", "reason": "deny_cidr"}],
                "final_url": "https://app.example.com/login",
                "screenshot": {"mime": "image/jpeg", "base64": BASE64.encode([0xFF, 0xD8, 0xFF])}
            })),
            &["alice-pw".to_string()],
            Duration::from_secs(60),
        );
        assert!(!run.ok);
        assert!(run.has_screenshot);
        assert_eq!(run.error.as_ref().unwrap().message, "text '***' not found");
        assert_eq!(run.steps[1].error.as_deref(), Some("text '***' not found"));
        let samples = run.verdict().expect("échantillons");
        assert_eq!(value(&samples, "probe_success", None), Some(0.0));
        assert_eq!(value(&samples, "browser_failed_step", None), Some(2.0));
        assert_eq!(value(&samples, "browser_blocked_requests", None), Some(1.0));
        assert_eq!(value(&samples, "browser_step_success", Some("1")), Some(STEP_PASSED));
        assert_eq!(value(&samples, "browser_step_success", Some("2")), Some(STEP_FAILED));
        assert_eq!(value(&samples, "browser_step_success", Some("3")), Some(STEP_SKIPPED));
        assert_eq!(value(&samples, "browser_step_duration_seconds", Some("3")), None);
        assert_eq!(value(&samples, "browser_step_duration_seconds", Some("1")), Some(0.812));
        let json = serde_json::to_string(&run).unwrap();
        assert!(!json.contains("base64") && !json.contains("alice-pw"), "{json}");
    }

    #[test]
    fn les_url_gardees_nont_ni_requete_ni_secret_encode() {
        let run = RunResult::from_response(
            response(json!({
                "ok": false, "duration_ms": 10, "failed_step": 1,
                "error": {"kind": "assertion", "message": "page says p%40ss+w%27rd"},
                "steps": [{"index": 1, "action": "goto", "ok": false, "duration_ms": 1,
                           "url": "https://app.example.com/home?code=XYZ#t",
                           "error": "p@ss w&#39;rd"}],
                "blocked_requests": [{"url": "http://169.254.169.254/x?k=v", "reason": "deny_cidr"}],
                "final_url": "https://user:pw@app.example.com/home?session=abc",
            })),
            &["p@ss w'rd".to_string()],
            Duration::from_secs(60),
        );
        assert_eq!(run.final_url.as_deref(), Some("https://app.example.com/home"));
        assert_eq!(run.steps[0].url.as_deref(), Some("https://app.example.com/home"));
        assert_eq!(run.blocked_requests[0].url, "http://169.254.169.254/x");
        assert_eq!(run.steps[0].error.as_deref(), Some("***"));
        assert_eq!(run.error.as_ref().unwrap().message, "page says ***");
    }

    #[test]
    fn un_passage_reussi_ecrit_un_et_zero_etape_en_echec() {
        let run = RunResult::from_response(
            response(json!({"ok": true, "duration_ms": 1000, "failed_step": null, "error": null,
                            "steps": [{"index": 1, "action": "goto", "ok": true, "duration_ms": 1000}],
                            "blocked_requests": [], "final_url": "https://x/", "screenshot": null})),
            &[],
            Duration::from_secs(60),
        );
        let samples = run.verdict().unwrap();
        assert_eq!(value(&samples, "probe_success", None), Some(1.0));
        assert_eq!(value(&samples, "browser_failed_step", None), Some(0.0));
        assert!(!samples.iter().any(|s| s.metric == "probe_failure_info"));
    }

    #[test]
    fn navigation_delai_et_blocage_deviennent_des_erreurs() {
        let kind = |kind: &str| {
            RunResult::from_response(
                response(json!({"ok": false, "error": {"kind": kind, "message": "net::ERR"}})),
                &[],
                Duration::from_secs(30),
            )
            .verdict()
            .unwrap_err()
        };
        assert!(matches!(kind("navigation"), ProbeError::Unreachable(_)));
        assert!(kind("navigation").means_down());
        assert!(matches!(kind("timeout"), ProbeError::Timeout(_)));
        let blocked = kind("blocked");
        assert!(matches!(blocked, ProbeError::Config(_)));
        assert!(blocked.to_string().contains("allow_private_targets"));
    }

    #[test]
    fn une_capture_trop_grande_ou_dun_autre_type_est_ecartee() {
        let shot = |mime: &str, len: usize| {
            RunResult::from_response(
                response(json!({"ok": false, "error": {"kind": "assertion", "message": "x"},
                                "screenshot": {"mime": mime, "base64": BASE64.encode(vec![1u8; len])}})),
                &[],
                Duration::from_secs(1),
            )
            .has_screenshot
        };
        assert!(shot("image/jpeg", 10));
        assert!(!shot("image/jpeg", MAX_SCREENSHOT_BYTES + 1));
        assert!(!shot("text/html", 10));
    }
}
