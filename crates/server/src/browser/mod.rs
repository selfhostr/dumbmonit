//! Moniteur « browser » : un scénario joué dans un vrai navigateur.
//!
//! Ouvrir une page, se connecter, cliquer, attendre un texte, vérifier l'URL
//! finale : ce qu'une sonde HTTP ne voit pas (une application monopage qui
//! affiche un écran vide, un formulaire de connexion cassé derrière un 200).
//! Le navigateur ne tourne pas dans DumbMonit mais dans le conteneur
//! `dumbmonit-browser` ([`client`]), que seul le serveur joint.
//!
//! # Déroulement d'un passage
//!
//! 1. Les étiquettes sont lues et les étapes vérifiées ([`model`]) : une
//!    erreur de rédaction est une erreur de configuration.
//! 2. Chaque URL de `goto` (et l'adresse) passe le garde-fou des sondes
//!    ([`dumbmonit_collectors::uptime::guard`]) : boucle locale, lien local et
//!    métadonnées de cloud refusés sauf `allow_private_targets`.
//! 3. Les marques `{{secret.…}}` sont remplacées depuis l'identifiant chiffré
//!    ([`template`]), le code TOTP calculé sur place ([`totp`]).
//! 4. Le conteneur joue le scénario, avec la liste des réseaux interdits pour
//!    chaque connexion du navigateur ([`deny_list`]), vérifiée par son mandataire.
//! 5. Le résultat est nettoyé, rangé ([`store`]) et traduit ([`outcome`]).
//!
//! # Étiquettes
//!
//! | Étiquette | Défaut | Rôle |
//! |---|---|---|
//! | `steps` | — | Les étapes, tableau JSON (voir [`model`]). De 1 à 30. |
//! | `timeout_seconds` | `60` | Budget du passage entier (1 à 120). |
//! | `step_timeout_seconds` | `15` | Budget d'une étape (1 à 30). |
//! | `viewport` | `1280x800` | Taille de la fenêtre, `largeurxhauteur`. |
//! | `user_agent` | celui de Chromium | En-tête `User-Agent`. |
//! | `insecure_tls` | `false` | Accepte un certificat non vérifiable. |
//! | `allow_private_targets` | `false` | Lève le filtre réseau pour ce moniteur. |
//!
//! Le type ne tourne que sur le serveur : un agent relais n'a pas de conteneur
//! de navigateur (`api/targets.rs` refuse le relais).

pub mod catalog;
pub mod client;
pub mod model;
pub mod outcome;
pub mod store;
pub mod template;
pub mod totp;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use dumbmonit_collectors::uptime::guard;
use dumbmonit_proto::{Collector, Credential, Measures, ProbeError, Sample, Target};
use reqwest::Url;
use tracing::warn;

use crate::db::Db;
use crate::state::AppState;
pub use client::Settings;
use client::{Network, Priority, RunRequest, Viewport};
use model::Scenario;
pub use outcome::RunResult;
use template::Secrets;

/// Type de cible, tel qu'enregistré dans `Target::kind`.
pub const KIND: &str = "browser";

/// Budget d'un passage par défaut, et au plus (`timeout_seconds`).
pub const DEFAULT_TIMEOUT_SECS: u32 = 60;
pub const MAX_TIMEOUT_SECS: u32 = 120;
/// Budget d'une étape par défaut, et au plus (`step_timeout_seconds`).
pub const DEFAULT_STEP_TIMEOUT_SECS: u32 = 15;
pub const MAX_STEP_TIMEOUT_SECS: u32 = 30;
/// Fenêtre par défaut.
pub const DEFAULT_VIEWPORT: &str = "1280x800";
/// Délai de la résolution DNS du garde-fou.
const VET_TIMEOUT: Duration = Duration::from_secs(5);

/// Ce dont un passage a besoin.
#[derive(Clone)]
pub struct Context {
    pub pool: Db,
    pub settings: Settings,
}

impl Context {
    pub fn from_state(state: &AppState) -> Self {
        Self { pool: state.pool.clone(), settings: state.config.browser.clone() }
    }
}

/// Réglages d'un passage, lus dans les étiquettes de la cible.
#[derive(Debug)]
struct Options {
    scenario: Scenario,
    address: Url,
    timeout: Duration,
    step_timeout: Duration,
    viewport: Viewport,
    user_agent: Option<String>,
    insecure_tls: bool,
    allow_private: bool,
}

fn number(target: &Target, key: &str, default: u32, max: u32) -> Result<u32, ProbeError> {
    match target.tags.get(key).map(|raw| raw.trim()).filter(|raw| !raw.is_empty()) {
        None => Ok(default),
        Some(raw) => raw.parse::<u32>().ok().filter(|v| (1..=max).contains(v)).ok_or_else(|| {
            ProbeError::Config(format!("\"{key}\" must be a whole number from 1 to {max}"))
        }),
    }
}

fn flag(target: &Target, key: &str) -> Result<bool, ProbeError> {
    match target.tags.get(key).map(|raw| raw.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("false") | Some("0") | Some("no") | Some("off") => Ok(false),
        Some("true") | Some("1") | Some("yes") | Some("on") => Ok(true),
        Some(_) => Err(ProbeError::Config(format!("\"{key}\" must be true or false"))),
    }
}

fn viewport(raw: Option<&str>) -> Result<Viewport, ProbeError> {
    let raw = raw.map(str::trim).filter(|raw| !raw.is_empty()).unwrap_or(DEFAULT_VIEWPORT);
    let parsed = raw.split_once(['x', 'X']).and_then(|(w, h)| {
        Some(Viewport { width: w.trim().parse().ok()?, height: h.trim().parse().ok()? })
    });
    parsed
        .filter(|v| (200..=3840).contains(&v.width) && (200..=2160).contains(&v.height))
        .ok_or_else(|| {
            ProbeError::Config(
                "\"viewport\" must read WIDTHxHEIGHT, from 200x200 to 3840x2160".into(),
            )
        })
}

impl Options {
    fn from_target(target: &Target) -> Result<Self, ProbeError> {
        let address = Url::parse(target.address.trim())
            .map_err(|e| e.to_string())
            .and_then(|url| model::resolve_url(url.as_str(), &url))
            .map_err(|_| {
                ProbeError::Config(
                    "the address must be the http:// or https:// URL of the application, \
                     without credentials"
                        .into(),
                )
            })?;
        let raw = target.tags.get("steps").map(String::as_str).unwrap_or_default();
        if raw.trim().is_empty() {
            return Err(ProbeError::Config("the scenario has no step: add at least one".into()));
        }
        let scenario = Scenario::parse(raw, &address).map_err(ProbeError::Config)?;
        let timeout = number(target, "timeout_seconds", DEFAULT_TIMEOUT_SECS, MAX_TIMEOUT_SECS)?;
        let step = number(
            target,
            "step_timeout_seconds",
            DEFAULT_STEP_TIMEOUT_SECS,
            MAX_STEP_TIMEOUT_SECS,
        )?;
        Ok(Self {
            scenario,
            address,
            timeout: Duration::from_secs(timeout.into()),
            step_timeout: Duration::from_secs(step.min(timeout).into()),
            viewport: viewport(target.tags.get("viewport").map(String::as_str))?,
            user_agent: target
                .tags
                .get("user_agent")
                .map(|ua| ua.trim().to_string())
                .filter(|ua| !ua.is_empty() && ua.len() <= 256 && !ua.contains(['\r', '\n'])),
            insecure_tls: flag(target, "insecure_tls")?,
            allow_private: flag(target, guard::OPTION)?,
        })
    }
}

/// Réseaux que le navigateur ne doit pas joindre : ceux du garde-fou des
/// sondes, plus les adresses du serveur DumbMonit lui-même (son API, sa base
/// de séries) quand elles se résolvent.
pub async fn deny_list() -> Vec<String> {
    let mut list: Vec<String> = guard::deny_cidrs().into_iter().map(str::to_string).collect();
    for ip in own_addresses().await {
        let cidr = match ip {
            IpAddr::V4(v4) => format!("{v4}/32"),
            IpAddr::V6(v6) => format!("{v6}/128"),
        };
        if !list.contains(&cidr) {
            list.push(cidr);
        }
    }
    list
}

/// Adresses sous lesquelles le serveur se connaît (son nom d'hôte résolu).
async fn own_addresses() -> Vec<IpAddr> {
    static OWN: tokio::sync::OnceCell<Vec<IpAddr>> = tokio::sync::OnceCell::const_new();
    OWN.get_or_init(|| async {
        let Ok(name) = tokio::fs::read_to_string("/proc/sys/kernel/hostname").await else {
            return Vec::new();
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            return Vec::new();
        }
        match tokio::time::timeout(VET_TIMEOUT, tokio::net::lookup_host((name.as_str(), 0))).await {
            Ok(Ok(found)) => {
                let mut ips: Vec<IpAddr> = found.map(|a| a.ip()).collect();
                ips.sort();
                ips.dedup();
                ips
            }
            _ => Vec::new(),
        }
    })
    .await
    .clone()
}

/// Joue le scénario de `target` sans rien ranger.
async fn execute(
    context: &Context,
    target: &Target,
    priority: Priority,
) -> Result<RunResult, ProbeError> {
    let options = Options::from_target(target)?;
    // Le garde-fou côté serveur : l'adresse et chaque page ouverte.
    let mut urls = vec![options.address.clone()];
    urls.extend(options.scenario.gotos());
    for url in &urls {
        guard::vet_url(url, options.allow_private, VET_TIMEOUT).await?;
    }
    let secrets = Secrets::of(&target.credential);
    let rendered = options.scenario.render(&secrets).map_err(ProbeError::Config)?;
    let request = RunRequest {
        run_id: format!("t{}-{}", target.id, chrono::Utc::now().timestamp()),
        priority: "scheduled",
        timeout_ms: options.timeout.as_millis() as u64,
        step_timeout_ms: options.step_timeout.as_millis() as u64,
        viewport: options.viewport,
        user_agent: options.user_agent.clone(),
        ignore_https_errors: options.insecure_tls,
        screenshot: "on_failure",
        network: Network {
            allow_private: options.allow_private,
            deny_cidrs: if options.allow_private { Vec::new() } else { deny_list().await },
            allow_hosts: Vec::new(),
            block_service_workers: true,
        },
        steps: rendered.steps,
    };
    let response = client::run(&context.settings, request, options.timeout, priority).await?;
    Ok(RunResult::from_response(response, &secrets.scrub_list(), options.timeout))
}

pub struct BrowserCollector {
    context: Context,
}

impl BrowserCollector {
    pub fn new(context: Context) -> Self {
        Self { context }
    }

    /// Joue le scénario enregistré de `target` et range le passage (avec sa
    /// capture s'il a échoué). `Err` : rien n'a été joué (réglage, conteneur
    /// absent, délai) ; un passage arrivé au conteneur rend toujours `Ok`,
    /// même en échec, et [`RunResult::verdict`] dit ce qu'il signifie.
    /// `priority` : [`Priority::Manual`] pour un passage demandé depuis
    /// l'interface, qui ne prend jamais la place gardée aux planifiés.
    pub async fn run_once(
        &self,
        target: &Target,
        priority: Priority,
    ) -> Result<RunResult, ProbeError> {
        let run = execute(&self.context, target, priority).await?;
        if let Err(error) = store::save(&self.context.pool, target.id, &run).await {
            warn!(target = target.id, ?error, "browser run not stored");
        }
        Ok(run)
    }

    /// Un passage planifié sauté faute de place ne change pas l'état du
    /// moniteur : un moniteur en panne le reste (même message), un moniteur
    /// sain reçoit une erreur de configuration, jamais une panne.
    async fn skipped(&self, target: &Target, error: ProbeError) -> ProbeError {
        let previous = match store::previous_error(&self.context.pool, target.id).await {
            Ok(previous) => previous,
            Err(error) => {
                warn!(target = target.id, ?error, "previous verdict unreadable");
                None
            }
        };
        skip_verdict(previous.as_deref(), error)
    }
}

/// Le verdict d'un passage sauté, d'après le dernier verdict enregistré.
fn skip_verdict(previous: Option<&str>, error: ProbeError) -> ProbeError {
    const UNREACHABLE: &str = "Monitor unreachable: ";
    match previous {
        Some(message) if message.starts_with(UNREACHABLE) => {
            ProbeError::Unreachable(message[UNREACHABLE.len()..].to_string())
        }
        Some(message) if crate::db::targets::error_means_down(message) => {
            ProbeError::Unreachable(format!("{message} ({})", client::SKIPPED))
        }
        _ => error,
    }
}

#[async_trait]
impl Collector for BrowserCollector {
    fn kind(&self) -> &str {
        KIND
    }

    async fn probe(&self, target: &Target) -> Result<Vec<Sample>, ProbeError> {
        match self.run_once(target, Priority::Scheduled).await {
            Ok(run) => run.verdict(),
            Err(error) if client::is_skipped(&error) => Err(self.skipped(target, error).await),
            Err(error) => Err(error),
        }
    }

    fn measures(&self, _kind: &str) -> Option<Measures> {
        catalog::measures()
    }
}

/// Un scénario pas encore enregistré, joué depuis le formulaire.
pub struct TestRequest {
    pub address: String,
    /// Les étapes, tableau JSON.
    pub steps: serde_json::Value,
    /// L'identifiant à utiliser, déjà résolu par l'appelant.
    pub credential: Credential,
    /// Les autres options (`timeout_seconds`, `viewport`…), en étiquettes.
    pub options: BTreeMap<String, String>,
    /// La cible en cours de modification, s'il y en a une.
    pub target_id: Option<i64>,
}

impl std::fmt::Debug for TestRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TestRequest({}, {:?})", self.address, self.credential)
    }
}

/// Joue un scénario non enregistré : rien n'est rangé.
pub async fn test_run(context: Context, request: TestRequest) -> Result<RunResult, ProbeError> {
    let mut tags = request.options;
    tags.insert("steps".into(), request.steps.to_string());
    let target = Target {
        id: request.target_id.unwrap_or(0),
        name: "browser test".into(),
        address: request.address,
        kind: KIND.into(),
        profile_id: None,
        parent_id: None,
        interval: Duration::from_secs(60),
        enabled: true,
        tags,
        credential: request.credential,
        group_name: String::new(),
        position: 0,
    };
    execute(&context, &target, Priority::Manual).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(address: &str, tags: &[(&str, &str)]) -> Target {
        Target {
            id: 1,
            name: "t".into(),
            address: address.into(),
            kind: KIND.into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            credential: Credential::None,
            group_name: String::new(),
            position: 0,
        }
    }

    const STEPS: &str = r#"[{"action":"goto","url":"/"}]"#;

    #[test]
    fn les_options_ont_leurs_defauts_et_leurs_bornes() {
        let options = Options::from_target(&target("https://app.example.com", &[("steps", STEPS)]))
            .expect("options");
        assert_eq!(options.timeout, Duration::from_secs(60));
        assert_eq!(options.step_timeout, Duration::from_secs(15));
        assert_eq!(options.viewport, Viewport { width: 1280, height: 800 });
        assert!(!options.allow_private && !options.insecure_tls);
        let refus = [
            ("timeout_seconds", "121"),
            ("step_timeout_seconds", "0"),
            ("viewport", "10x10"),
            ("viewport", "large"),
            ("allow_private_targets", "peut-être"),
        ];
        for (key, value) in refus {
            let t = target("https://app.example.com", &[("steps", STEPS), (key, value)]);
            assert!(matches!(Options::from_target(&t), Err(ProbeError::Config(_))), "{key}");
        }
        assert!(Options::from_target(&target("app.example.com", &[("steps", STEPS)])).is_err());
        assert!(Options::from_target(&target("https://app.example.com", &[])).is_err());
    }

    #[tokio::test]
    async fn la_liste_des_reseaux_interdits_reprend_le_garde_fou() {
        let list = deny_list().await;
        for cidr in guard::deny_cidrs() {
            assert!(list.iter().any(|c| c == cidr), "{cidr}");
        }
    }

    #[tokio::test]
    async fn une_page_sur_la_boucle_locale_est_refusee_avant_tout_envoi() {
        let context = Context {
            pool: Db::from(sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap()),
            settings: Settings::default(),
        };
        let steps = r#"[{"action":"goto","url":"http://127.0.0.1:8428/api/v1/admin"}]"#;
        let target = target("https://93.184.216.34", &[("steps", steps)]);
        let error = execute(&context, &target, Priority::Scheduled).await.unwrap_err();
        assert!(matches!(error, ProbeError::Config(_)), "{error:?}");
        assert!(error.to_string().contains(guard::OPTION), "{error}");
    }

    #[test]
    fn un_passage_saute_ne_change_pas_letat() {
        let skip = || ProbeError::Config(format!("{}: busy", client::SKIPPED));
        // Sain ou jamais joué : erreur de configuration, pas de panne.
        for previous in [None, Some("Invalid configuration: x"), Some("Service down: the x")] {
            let verdict = skip_verdict(previous, skip());
            assert!(!verdict.means_down(), "{previous:?}");
        }
        // En panne : le même message, toujours une panne.
        let down = skip_verdict(Some("Monitor unreachable: net::ERR_CONNECTION_REFUSED"), skip());
        assert!(down.means_down());
        assert_eq!(down.to_string(), "Monitor unreachable: net::ERR_CONNECTION_REFUSED");
        assert!(skip_verdict(Some("Timed out after 62s"), skip()).means_down());
    }
}
