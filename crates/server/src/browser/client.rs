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
//! | 429, pas de place à temps | passage sauté ([`SKIPPED`], configuration : pas une panne) |
//! | délai de la réponse dépassé | délai ([`ProbeError::Timeout`]) |
//! | 200 | le résultat, interprété par [`super::outcome`] |
//!
//! # Places
//!
//! Les passages demandés depuis l'interface ([`Priority::Manual`] : « lancer »,
//! essai du formulaire) ne sont admis que s'il reste une place libre après eux
//! (places prises < borne - 1) : avec une borne de 2 ou plus, un passage
//! planifié en trouve toujours une, même quand un planifié occupe déjà l'autre.
//! Avec une borne de 1, aucune réserve n'est possible : un essai attend que la
//! place soit vide (côté conteneur : `429`). Le conteneur applique la même
//! règle (`priority`).
//!
//! # Budget
//!
//! Le registre des collecteurs coupe la sonde à `timeout_seconds` + 2 s. Tout
//! tient dedans : l'attente d'une place (au plus [`MAX_SLOT_WAIT`], un dixième
//! du budget) est retirée du budget du scénario, le conteneur garde
//! [`SHOT_RESERVE`] pour la capture et répond avant de fermer le contexte, et
//! la réponse est attendue au plus [`RESPONSE_MARGIN`] au-delà.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use dumbmonit_proto::ProbeError;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Notify;

/// Passages simultanés par défaut, comme le conteneur.
pub const DEFAULT_CONCURRENCY: usize = 2;
/// Marge laissée au conteneur au-delà du budget : il répond lui-même `timeout`
/// à l'échéance, il lui faut le temps de l'écrire. Inférieure à la marge du
/// registre (2 s), pour qu'un passage lent reste un passage, pas une coupure.
pub const RESPONSE_MARGIN: Duration = Duration::from_millis(1500);
/// Part du budget gardée pour la capture d'écran après la dernière étape.
pub const SHOT_RESERVE: Duration = Duration::from_secs(1);
/// Attente d'une place au plus (et au plus un dixième du budget).
pub const MAX_SLOT_WAIT: Duration = Duration::from_secs(5);
/// Préfixe d'un passage sauté faute de place : pas une panne.
pub const SKIPPED: &str = "browser run skipped";

/// Origine d'un passage, pour le partage des places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Le planificateur.
    Scheduled,
    /// L'interface : « lancer maintenant », essai du formulaire.
    Manual,
}

impl Priority {
    fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Manual => "manual",
        }
    }
}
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
    /// `scheduled` ou `manual`, posé par [`run`].
    pub priority: &'static str,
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

/// Filtre réseau appliqué par le conteneur à chaque connexion du navigateur
/// (mandataire local qui résout, vérifie puis se connecte à l'adresse vérifiée).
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

/// Les places : `total` passages en même temps au plus. Un passage manuel n'est
/// admis que si, une fois pris, il reste une place libre pour un planifié
/// (`occupées < total - 1`, soit `total >= 2`) ; avec `total == 1` il attend
/// que la place soit vide (aucune réserve n'est alors possible). Créées au
/// premier passage avec la borne d'instance. Le conteneur applique la même règle.
struct Slots {
    total: usize,
    busy: Mutex<usize>,
    freed: Notify,
}

/// Une place prise : rendue (et les attentes réveillées) à la fin du passage.
struct Slot {
    slots: &'static Slots,
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.slots.busy.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.slots.freed.notify_waiters();
    }
}

fn slots(concurrency: usize) -> &'static Slots {
    static SLOTS: OnceLock<Slots> = OnceLock::new();
    SLOTS.get_or_init(|| Slots::new(concurrency))
}

impl Slots {
    fn new(concurrency: usize) -> Self {
        Self { total: concurrency.max(1), busy: Mutex::new(0), freed: Notify::new() }
    }

    /// Vrai si un passage de cette priorité est admis avec `busy` places prises.
    fn admits(&self, priority: Priority, busy: usize) -> bool {
        match priority {
            Priority::Scheduled => busy < self.total,
            Priority::Manual if self.total == 1 => busy == 0,
            Priority::Manual => busy < self.total - 1,
        }
    }

    /// Essaie de prendre une place tout de suite.
    fn try_take(&'static self, priority: Priority) -> Option<Slot> {
        let mut busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        if !self.admits(priority, *busy) {
            return None;
        }
        *busy += 1;
        Some(Slot { slots: self })
    }

    /// Prend une place pour `priority`, en attendant au plus `wait`. `None` :
    /// pas de place à temps.
    async fn acquire(&'static self, priority: Priority, wait: Duration) -> Option<Slot> {
        let take = async {
            loop {
                // L'abonnement précède le test, pour ne manquer aucune libération.
                let notified = self.freed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if let Some(slot) = self.try_take(priority) {
                    return slot;
                }
                notified.await;
            }
        };
        tokio::time::timeout(wait, take).await.ok()
    }
}

fn unavailable(detail: impl std::fmt::Display) -> ProbeError {
    ProbeError::Config(format!("{UNAVAILABLE}: {detail}"))
}

/// Passage sauté faute de place : une erreur de configuration (pas une panne),
/// reconnaissable à [`SKIPPED`].
fn skipped(detail: &str) -> ProbeError {
    ProbeError::Config(format!(
        "{SKIPPED}: {detail}; it runs again at the next interval. Lower the number of browser \
         monitors running at once or raise DUMBMONIT_BROWSER_CONCURRENCY and BROWSER_CONCURRENCY."
    ))
}

/// Vrai si l'erreur est celle d'un passage sauté faute de place.
pub fn is_skipped(error: &ProbeError) -> bool {
    matches!(error, ProbeError::Config(message) if message.starts_with(SKIPPED))
}

/// Attente d'une place permise pour un passage de budget `budget`.
fn slot_wait(budget: Duration) -> Duration {
    (budget / 10).min(MAX_SLOT_WAIT)
}

/// Envoie un scénario et attend son résultat, dans le budget `budget`
/// (attente d'une place comprise).
pub async fn run(
    settings: &Settings,
    mut request: RunRequest,
    budget: Duration,
    priority: Priority,
) -> Result<RunResponse, ProbeError> {
    let Some(base) = settings.url.as_deref() else {
        return Err(unavailable("DUMBMONIT_BROWSER_URL is not set on the server"));
    };
    let started = Instant::now();
    let Some(_slot) = slots(settings.concurrency).acquire(priority, slot_wait(budget)).await else {
        return Err(skipped("every browser slot was busy"));
    };
    // L'attente est retirée du budget du scénario, et la capture garde sa part.
    let left = budget.saturating_sub(started.elapsed());
    let scenario = left.saturating_sub(SHOT_RESERVE);
    if scenario < Duration::from_secs(1) {
        return Err(skipped("not enough time left after waiting for a browser slot"));
    }
    request.priority = priority.as_str();
    request.timeout_ms = request.timeout_ms.min(scenario.as_millis() as u64);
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
    let body = read_capped(response, budget).await?;
    match status {
        StatusCode::OK => serde_json::from_slice(&body)
            .map_err(|error| unavailable(format!("unreadable answer ({error})"))),
        StatusCode::TOO_MANY_REQUESTS => Err(skipped("the browser sidecar was at capacity")),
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

/// Lit le corps de la réponse morceau par morceau, et abandonne dès qu'il
/// dépasse [`MAX_RESPONSE_BYTES`] : un conteneur fautif ne fait jamais tenir
/// plus que la borne en mémoire.
async fn read_capped(
    mut response: reqwest::Response,
    budget: Duration,
) -> Result<Vec<u8>, ProbeError> {
    let too_large = || unavailable("answer too large");
    if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES as u64) {
        return Err(too_large());
    }
    let broken = |error: reqwest::Error| {
        if error.is_timeout() {
            ProbeError::Timeout(budget)
        } else {
            unavailable(format!("incomplete answer ({})", error_kind(&error)))
        }
    };
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(broken)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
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

    fn request() -> RunRequest {
        RunRequest {
            run_id: "t".into(),
            priority: "scheduled",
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
        }
    }

    #[tokio::test]
    async fn sans_url_le_conteneur_est_indisponible() {
        let budget = Duration::from_secs(1);
        let error =
            run(&Settings::default(), request(), budget, Priority::Scheduled).await.unwrap_err();
        assert!(matches!(error, ProbeError::Config(_)), "{error:?}");
        assert!(error.to_string().contains(UNAVAILABLE));
        assert!(!error.means_down());
        assert!(!is_skipped(&error));
    }

    /// Conteneur fautif qui répond 5 Mio en morceaux, sans longueur annoncée :
    /// la lecture s'arrête à la borne, avec l'erreur habituelle.
    #[tokio::test]
    async fn une_reponse_trop_grosse_est_coupee_en_cours_de_lecture() {
        use axum::body::Body;
        let chunks = (0..80).map(|_| Ok::<_, std::io::Error>(vec![b' '; 64 * 1024]));
        let app = axum::Router::new().route(
            "/v1/run",
            axum::routing::post(move || {
                let chunks = chunks.clone();
                async move { Body::from_stream(futures::stream::iter(chunks)) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("écoute");
        let url = format!("http://{}", listener.local_addr().expect("adresse"));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let settings = Settings { url: Some(url), token: None, concurrency: 2 };
        let budget = Duration::from_secs(10);
        let error = run(&settings, request(), budget, Priority::Scheduled).await.unwrap_err();
        assert!(error.to_string().contains("answer too large"), "{error}");
        assert!(error.to_string().contains(UNAVAILABLE), "{error}");
    }

    /// Des places qui vivent assez longtemps (`'static`), comme en production.
    fn leaked(total: usize) -> &'static Slots {
        Box::leak(Box::new(Slots::new(total)))
    }

    #[tokio::test]
    async fn les_passages_manuels_laissent_une_place_aux_planifies() {
        let slots = leaked(2);
        let wait = Duration::from_millis(20);
        let manual = slots.acquire(Priority::Manual, wait).await.expect("une place manuelle");
        // Il reste une seule place libre : gardée, un autre essai attend.
        assert!(slots.acquire(Priority::Manual, wait).await.is_none());
        let scheduled = slots.acquire(Priority::Scheduled, wait).await.expect("place gardée");
        assert!(slots.acquire(Priority::Scheduled, wait).await.is_none());
        drop(manual);
        drop(scheduled);
        // Sans essai en cours, les planifiés prennent tout.
        let a = slots.acquire(Priority::Scheduled, wait).await;
        let b = slots.acquire(Priority::Scheduled, wait).await;
        assert!(a.is_some() && b.is_some());
    }

    #[tokio::test]
    async fn un_planifie_en_cours_ferme_la_porte_aux_essais() {
        // Un planifié occupe une place sur deux : un essai ne doit pas prendre la dernière.
        let slots = leaked(2);
        let wait = Duration::from_millis(20);
        let scheduled = slots.acquire(Priority::Scheduled, wait).await.expect("planifié");
        assert!(slots.acquire(Priority::Manual, wait).await.is_none());
        assert!(slots.acquire(Priority::Scheduled, wait).await.is_some());
        drop(scheduled);
        // Avec trois places, deux essais passent et la troisième reste gardée.
        let three = leaked(3);
        let m1 = three.acquire(Priority::Manual, wait).await;
        let m2 = three.acquire(Priority::Manual, wait).await;
        assert!(m1.is_some() && m2.is_some());
        assert!(three.acquire(Priority::Manual, wait).await.is_none());
        assert!(three.acquire(Priority::Scheduled, wait).await.is_some());
    }

    #[tokio::test]
    async fn avec_une_seule_place_un_essai_attend_le_vide() {
        let single = leaked(1);
        let wait = Duration::from_millis(20);
        let held = single.acquire(Priority::Scheduled, wait).await.expect("à vide");
        assert!(single.acquire(Priority::Manual, wait).await.is_none());
        let waiting = tokio::spawn(single.acquire(Priority::Manual, Duration::from_secs(2)));
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(held);
        assert!(waiting.await.expect("tâche").is_some());
    }

    #[test]
    fn un_passage_saute_nest_pas_une_panne() {
        let error = skipped("every browser slot was busy");
        assert!(is_skipped(&error));
        assert!(!error.means_down());
        assert_eq!(slot_wait(Duration::from_secs(60)), MAX_SLOT_WAIT);
        assert_eq!(slot_wait(Duration::from_secs(10)), Duration::from_secs(1));
    }
}
