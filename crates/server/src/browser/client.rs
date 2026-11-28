//! Client du conteneur du navigateur (`deploy/browser/`, protocole v1).
//!
//! Le serveur ne lance pas de navigateur : il envoie le scénario au conteneur
//! `dumbmonit-browser` (`POST {DUMBMONIT_BROWSER_URL}/v1/run`, jeton porteur)
//! et lit le résultat. Un sémaphore borne les passages simultanés
//! (`DUMBMONIT_BROWSER_CONCURRENCY`, 2 par défaut) ; le conteneur applique la
//! même borne de son côté et répond 429 au-delà.
//!
//! # Ce que deviennent les réponses
//!
//! | Réponse | Erreur |
//! |---|---|
//! | URL absente, connexion refusée, 401, 5xx, 413 | configuration (« browser sidecar unavailable ») |
//! | 400 (scénario refusé) | configuration |
//! | 429, délai dépassé | délai ([`ProbeError::Timeout`]) |
//! | 200 | le résultat, interprété par [`super::outcome`] |

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use dumbmonit_proto::ProbeError;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Semaphore;

/// Passages simultanés par défaut, comme le conteneur.
pub const DEFAULT_CONCURRENCY: usize = 2;
/// Marge laissée au conteneur au-delà du budget du scénario : il répond
/// lui-même `timeout` à l'échéance, il lui faut le temps de l'écrire.
const RESPONSE_MARGIN: Duration = Duration::from_secs(5);
/// Réponse lue au plus : le résultat et une capture de 512 Kio en base64.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Préfixe des erreurs de disponibilité du conteneur.
pub const UNAVAILABLE: &str = "browser sidecar unavailable";

/// Réglages d'instance du conteneur du navigateur.
#[derive(Clone, Default)]
pub struct Settings {
    /// URL de base, sans `/` final ; `None` : pas de conteneur.
    pub url: Option<String>,
    /// Jeton porteur partagé avec le conteneur (`BROWSER_TOKEN`).
    pub token: Option<String>,
    /// Passages simultanés au plus (1 à 16).
    pub concurrency: usize,
}

/// Le jeton n'apparaît jamais dans un journal.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("url", &self.url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("concurrency", &self.concurrency)
            .finish()
    }
}

impl Settings {
    /// `DUMBMONIT_BROWSER_URL`, `DUMBMONIT_BROWSER_TOKEN` (ou le fichier nommé
    /// par `DUMBMONIT_BROWSER_TOKEN_FILE`), `DUMBMONIT_BROWSER_CONCURRENCY`.
    pub fn from_env() -> anyhow::Result<Self> {
        use crate::config::env_var;
        let url = env_var("DUMBMONIT_BROWSER_URL")
            .map(|url| url.trim().trim_end_matches('/').to_string())
            .filter(|url| !url.is_empty());
        let token = match env_var("DUMBMONIT_BROWSER_TOKEN").filter(|t| !t.trim().is_empty()) {
            Some(token) => Some(token.trim().to_string()),
            None => {
                match env_var("DUMBMONIT_BROWSER_TOKEN_FILE").filter(|p| !p.trim().is_empty()) {
                    Some(path) => Some(
                        std::fs::read_to_string(path.trim())
                            .with_context(|| {
                                format!("DUMBMONIT_BROWSER_TOKEN_FILE: cannot read {path}")
                            })?
                            .trim()
                            .to_string(),
                    ),
                    None => None,
                }
            }
        };
        let concurrency = match env_var("DUMBMONIT_BROWSER_CONCURRENCY") {
            Some(raw) => raw.trim().parse::<usize>().with_context(|| {
                format!("DUMBMONIT_BROWSER_CONCURRENCY: invalid value \"{raw}\"")
            })?,
            None => DEFAULT_CONCURRENCY,
        };
        Ok(Self { url, token, concurrency: concurrency.clamp(1, 16) })
    }
}

/// Requête `POST /v1/run`.
#[derive(Serialize)]
pub struct RunRequest {
    pub run_id: String,
    pub timeout_ms: u64,
    pub step_timeout_ms: u64,
    pub viewport: Viewport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    pub ignore_https_errors: bool,
    pub screenshot: &'static str,
    pub network: Network,
    /// Étapes rendues : peuvent contenir des secrets. Jamais journalisées.
    pub steps: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
}

/// Filtre réseau appliqué par le conteneur à chaque requête du navigateur.
#[derive(Debug, Serialize)]
pub struct Network {
    pub allow_private: bool,
    pub deny_cidrs: Vec<String>,
    pub allow_hosts: Vec<String>,
    pub block_service_workers: bool,
}

/// Réponse 200 de `POST /v1/run`.
#[derive(Debug, Deserialize)]
pub struct RunResponse {
    pub ok: bool,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub failed_step: Option<u32>,
    #[serde(default)]
    pub error: Option<RunError>,
    #[serde(default)]
    pub steps: Vec<StepResult>,
    #[serde(default)]
    pub blocked_requests: Vec<Blocked>,
    #[serde(default)]
    pub final_url: Option<String>,
    #[serde(default)]
    pub screenshot: Option<Screenshot>,
}

/// Erreur d'un passage : `assertion`, `navigation`, `timeout` ou `blocked`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunError {
    pub kind: String,
    pub message: String,
}

/// Résultat d'une étape. `ok` absent : étape non jouée.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub index: u32,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Requête du navigateur refusée par le filtre réseau.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blocked {
    pub url: String,
    #[serde(default)]
    pub reason: String,
}

/// Capture renvoyée par le conteneur.
#[derive(Deserialize)]
pub struct Screenshot {
    pub mime: String,
    pub base64: String,
}

impl std::fmt::Debug for Screenshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Screenshot({}, {} base64 bytes)", self.mime, self.base64.len())
    }
}

/// Corps d'erreur du conteneur (400, 503, 500).
#[derive(Deserialize, Default)]
struct ErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    step: Option<u32>,
}

/// Le client HTTP, partagé : pas de mandataire (le conteneur est sur le réseau
/// interne), pas de redirection.
fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default()
    })
}

/// Le sémaphore des passages, créé au premier passage avec la borne d'instance.
fn slots(concurrency: usize) -> Arc<Semaphore> {
    static SLOTS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SLOTS.get_or_init(|| Arc::new(Semaphore::new(concurrency.max(1)))).clone()
}

fn unavailable(detail: impl std::fmt::Display) -> ProbeError {
    ProbeError::Config(format!("{UNAVAILABLE}: {detail}"))
}

/// Envoie un scénario et attend son résultat, dans le budget `budget`
/// (attente d'une place comprise).
pub async fn run(
    settings: &Settings,
    mut request: RunRequest,
    budget: Duration,
) -> Result<RunResponse, ProbeError> {
    let Some(base) = settings.url.as_deref() else {
        return Err(unavailable("DUMBMONIT_BROWSER_URL is not set on the server"));
    };
    let started = Instant::now();
    let deadline = budget + RESPONSE_MARGIN;
    let _slot = tokio::time::timeout(deadline, slots(settings.concurrency).acquire_owned())
        .await
        .map_err(|_| ProbeError::Timeout(budget))?
        .map_err(|_| unavailable("shutting down"))?;
    // Le temps passé à attendre une place est retiré du budget du scénario.
    let left = budget.saturating_sub(started.elapsed());
    if left < Duration::from_secs(1) {
        return Err(ProbeError::Timeout(budget));
    }
    request.timeout_ms = request.timeout_ms.min(left.as_millis() as u64);
    request.step_timeout_ms = request.step_timeout_ms.min(request.timeout_ms);

    let mut call =
        http().post(format!("{base}/v1/run")).timeout(left + RESPONSE_MARGIN).json(&request);
    if let Some(token) = settings.token.as_deref() {
        call = call.bearer_auth(token);
    }
    let response = call.send().await.map_err(|error| {
        if error.is_timeout() {
            ProbeError::Timeout(budget)
        } else {
            unavailable(format!("cannot reach {base} ({})", error_kind(&error)))
        }
    })?;
    let status = response.status();
    let body = response.bytes().await.map_err(|error| {
        if error.is_timeout() {
            ProbeError::Timeout(budget)
        } else {
            unavailable(format!("incomplete answer ({})", error_kind(&error)))
        }
    })?;
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(unavailable("answer too large"));
    }
    match status {
        StatusCode::OK => serde_json::from_slice(&body)
            .map_err(|error| unavailable(format!("unreadable answer ({error})"))),
        StatusCode::TOO_MANY_REQUESTS => Err(ProbeError::Timeout(budget)),
        StatusCode::UNAUTHORIZED => Err(unavailable(
            "the sidecar refused the token: DUMBMONIT_BROWSER_TOKEN must equal its BROWSER_TOKEN",
        )),
        StatusCode::BAD_REQUEST => {
            let error: ErrorBody = serde_json::from_slice(&body).unwrap_or_default();
            let step = error.step.map(|step| format!(" (step {step})")).unwrap_or_default();
            Err(ProbeError::Config(format!(
                "the browser sidecar refused the scenario: {}{step}",
                if error.message.is_empty() { "invalid request" } else { &error.message }
            )))
        }
        StatusCode::PAYLOAD_TOO_LARGE => {
            Err(ProbeError::Config("the scenario is too large for the browser sidecar".into()))
        }
        other => {
            let error: ErrorBody = serde_json::from_slice(&body).unwrap_or_default();
            let detail =
                if error.error.is_empty() { String::new() } else { format!(", {}", error.error) };
            Err(unavailable(format!("HTTP {}{detail}", other.as_u16())))
        }
    }
}

/// Nature d'une erreur de transport, sans l'URL ni la chaîne des causes.
fn error_kind(error: &reqwest::Error) -> &'static str {
    if error.is_connect() {
        "connection refused or host unreachable"
    } else if error.is_request() {
        "request failed"
    } else if error.is_body() || error.is_decode() {
        "broken answer"
    } else {
        "transport error"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_jeton_napparait_pas_dans_le_debug() {
        let settings = Settings {
            url: Some("http://dumbmonit-browser:3000".into()),
            token: Some("jeton-tres-secret".into()),
            concurrency: 2,
        };
        let shown = format!("{settings:?}");
        assert!(!shown.contains("jeton-tres-secret"), "{shown}");
        assert!(shown.contains("dumbmonit-browser"));
    }

    #[tokio::test]
    async fn sans_url_le_conteneur_est_indisponible() {
        let request = RunRequest {
            run_id: "t".into(),
            timeout_ms: 1000,
            step_timeout_ms: 1000,
            viewport: Viewport { width: 1280, height: 800 },
            user_agent: None,
            ignore_https_errors: false,
            screenshot: "on_failure",
            network: Network {
                allow_private: false,
                deny_cidrs: Vec::new(),
                allow_hosts: Vec::new(),
                block_service_workers: true,
            },
            steps: Vec::new(),
        };
        let error = run(&Settings::default(), request, Duration::from_secs(1)).await.unwrap_err();
        assert!(matches!(error, ProbeError::Config(_)), "{error:?}");
        assert!(error.to_string().contains(UNAVAILABLE));
        assert!(!error.means_down());
    }
}
