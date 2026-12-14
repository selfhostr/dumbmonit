//! Sonde HTTP et HTTPS (`kind = "http"`).
//!
//! La sonde la plus utilisée, et celle qui répond à la question la plus fréquente :
//! « mon service répond-il, et répond-il correctement ? ». Elle vérifie le code de
//! statut, cherche un mot-clé dans le corps, compare une valeur JSON, et relève au
//! passage la date d'expiration du certificat.
//!
//! # Déroulement
//!
//! 1. Si l'URL est en `https`, relevé du certificat (voir le module `tls`). Il
//!    passe **avant** la requête : un certificat périmé fait échouer la requête
//!    elle-même, et « certificat expiré » est plus utile à lire que « erreur TLS ».
//! 2. Requête HTTP, chronométrée jusqu'aux en-têtes puis jusqu'à la fin du corps.
//! 3. Vérifications : statut, mot-clé, valeur JSON ; empreinte du texte de la
//!    page si `alert_on_change` est posé (voir [`content`]).
//!
//! Le budget de temps est partagé entre les deux étapes réseau, de sorte que la
//! sonde rende toujours la main avant le délai global du planificateur — condition
//! nécessaire pour qu'elle puisse enregistrer `probe_success = 0`.
//!
//! # Décomposition du temps de réponse
//!
//! Deux familles de mesures coexistent.
//!
//! * Le relevé de certificat, sur une connexion dédiée, fournit
//!   `probe_connect_seconds` et `probe_tls_handshake_seconds`. Le premier octet de
//!   la réponse est l'instant où les en-têtes arrivent
//!   (`probe_http_first_byte_seconds`), et le total inclut la lecture du corps
//!   (`probe_duration_seconds`).
//! * Les phases de la requête réellement mesurée, `probe_http_phase_seconds` avec
//!   l'étiquette `phase` : `dns`, `connect`, `tls`, `processing` (attente du serveur
//!   jusqu'aux en-têtes) et `transfer` (lecture du corps, nulle si le corps n'est
//!   pas rapatrié). Leur somme vaut le temps écoulé de l'envoi de la requête à la
//!   fin de la lecture, pour le dernier saut en cas de redirection. Voir
//!   [`phases`] pour la méthode de relevé : le client est neuf à chaque sonde, donc
//!   chaque contrôle ouvre une vraie connexion.
//!
//! # Adresse et étiquettes
//!
//! Adresse : l'URL complète, `https://exemple.fr/sante`. Sans schéma, `https` est
//! retenu.
//!
//! | Étiquette | Défaut | Rôle |
//! |---|---|---|
//! | `method` | `GET` | Méthode HTTP. |
//! | `accepted_status` | `200-299` | Codes normaux : `200-299,301,404`. |
//! | `keyword` | — | Texte cherché dans le corps. |
//! | `keyword_absent` | `false` | Inverse l'attente : le mot-clé doit être absent. |
//! | `keyword_case_sensitive` | `false` | Respecte la casse. |
//! | `json_path` | — | Chemin à extraire : `$.etat`, `services[0].sain`. |
//! | `json_expect` | — | Valeur attendue à ce chemin. |
//! | `alert_on_change` | `false` | Publie `probe_http_content_fingerprint`, l'empreinte du texte visible. |
//! | `content_selector` | — | Zone comparée : `main`, `#prix` (sélecteurs simples, séparés par des virgules). |
//! | `content_ignore` | — | Lignes de texte à ne pas comparer : une expression régulière par ligne. |
//! | `headers` | — | `Nom: valeur`, séparés par `|` ou par des retours à la ligne. |
//! | `body` | — | Corps de la requête. |
//! | `follow_redirects` | `true` | Suit les redirections. |
//! | `max_redirects` | `10` | Nombre maximal de redirections suivies. |
//! | `insecure_tls` | `false` | Accepte un certificat non vérifiable. |
//! | `allow_private_targets` | `false` | Autorise la boucle locale et le lien local (voir `guard`). |
//! | `check_certificate` | `true` | Relève le certificat (HTTPS seulement). |
//! | `max_body_bytes` | `524288` | Corps rapatrié au plus, pour les vérifications. |
//! | `user_agent` | `DumbMonit/…` | En-tête `User-Agent`. |
//! | `timeout_seconds` | `5` | Budget total de la sonde (1 à 60). |
//!
//! L'authentification vient de l'identifiant de la cible, jamais d'une étiquette :
//! `UsernamePassword` produit une authentification basique, `ApiToken` un jeton
//! porteur. Les étiquettes sont recopiées en clair sur chaque série ; un secret n'y
//! a pas sa place.

mod check;
mod content;
pub(crate) mod options;
mod phases;
mod scenario;
pub mod security_headers;

pub use scenario::HttpStepsCollector;

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dumbmonit_proto::{Collector, Credential, ProbeError, Sample, Target};
use reqwest::header::{LOCATION, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Client, Method, Response, StatusCode, Url};
use tracing::debug;

use super::guard;
use super::outcome::{Failure, Report};
use options::Options;
use phases::{PhaseClock, Phases, SetupTimer, TimedResolver};

/// Part du budget laissée au relevé de certificat.
///
/// La moitié : assez pour qu'une poignée de main lente aboutisse, pas assez pour
/// dévorer le temps de la requête elle-même.
const CERTIFICATE_BUDGET_RATIO: u32 = 2;

/// Temps minimal laissé à la requête, quoi qu'ait coûté le relevé de certificat.
const MIN_REQUEST_BUDGET: Duration = Duration::from_secs(1);

/// Client d'une sonde et ce qui sert à décomposer son temps d'attente.
struct Instrumented {
    client: Client,
    clock: Arc<PhaseClock>,
    /// Poignée de main TLS relevée par le contrôle de certificat, s'il a eu lieu.
    tls_hint: Option<Duration>,
}

/// Collecteur de disponibilité HTTP.
#[derive(Default)]
pub struct HttpCollector;

impl HttpCollector {
    pub fn new() -> Self {
        Self
    }

    /// Construit un client propre à la sonde : résolveur et connecteur y écrivent
    /// dans une horloge qui n'appartient qu'à elle (voir [`phases`]). Les
    /// redirections sont suivies à la main (voir [`request`]), chaque saut passant
    /// par le garde-fou.
    fn client(
        &self,
        insecure_tls: bool,
        allow_private: bool,
    ) -> Result<(Client, Arc<PhaseClock>), ProbeError> {
        self.client_through(insecure_tls, allow_private, None)
    }

    /// Le même client, passant au besoin par le mandataire local d'un tunnel SSH
    /// (`uptime::tunnel`) : l'URL, son nom d'hôte et son certificat restent ceux
    /// de la cible, seule la connexion fait le détour par le bastion.
    fn client_through(
        &self,
        insecure_tls: bool,
        allow_private: bool,
        proxy: Option<&str>,
    ) -> Result<(Client, Arc<PhaseClock>), ProbeError> {
        let clock = Arc::new(PhaseClock::default());
        let mut builder = crate::http::tls_policy(Client::builder(), insecure_tls)
            .redirect(Policy::none())
            .pool_max_idle_per_host(0)
            .dns_resolver(Arc::new(TimedResolver::new(allow_private, Arc::clone(&clock))))
            .connector_layer(SetupTimer::new(Arc::clone(&clock)))
            // Métadonnées de cloud et services internes : toujours refusés, même
            // avec `allow_private_targets` (le réseau local reste permis).
            .connector_layer(crate::outbound::OutboundGuard);
        if let Some(proxy) = proxy {
            let proxy = reqwest::Proxy::all(proxy)
                .map_err(|error| ProbeError::Config(format!("SSH tunnel proxy: {error}")))?;
            builder = builder.proxy(proxy);
        }
        let client = builder
            .build()
            .map_err(|error| ProbeError::Config(format!("HTTP client unusable: {error}")))?;
        Ok((client, clock))
    }
}

#[async_trait]
impl Collector for HttpCollector {
    fn kind(&self) -> &'static str {
        "http"
    }

    async fn probe(&self, target: &Target) -> Result<Vec<Sample>, ProbeError> {
        let options = Options::from_target(target)?;
        let allow_private = guard::allowed(target)?;
        let tunnel = super::tags::tag(target, super::tunnel::PROXY_TAG);
        let (client, clock) = self.client_through(options.insecure_tls, allow_private, tunnel)?;

        // Avant toute connexion, relevé de certificat compris : un refus est une
        // erreur de configuration, pas une mesure.
        guard::vet_url(&options.url, allow_private, options.timeout).await?;

        let mut report = Report::new(self.kind()).label("url", options.url_label());
        let started = Instant::now();

        // À travers un tunnel SSH, le certificat est relevé par le même
        // mandataire local que la requête : de bout en bout, dans le canal
        // du bastion.
        if let Some((host, port)) = options.tls_endpoint() {
            let endpoint = super::tls::Endpoint { host: &host, port, server_name: &host };
            super::tls::measure_through(
                &mut report,
                tunnel,
                endpoint,
                options.insecure_tls,
                allow_private,
                options.timeout / CERTIFICATE_BUDGET_RATIO,
            )
            .await?;
        }

        let budget = options.timeout.saturating_sub(started.elapsed()).max(MIN_REQUEST_BUDGET);
        let tls_hint = report
            .gauge_value("tls_handshake_seconds")
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(Duration::from_secs_f64);
        let session = Instrumented { client, clock, tls_hint };
        request(&mut report, &session, &options, &target.credential, allow_private, budget).await?;

        if let Some(detail) = report.detail() {
            debug!(target_id = target.id, url = %options.url_label(), detail,
                "sonde HTTP en échec");
        }
        Ok(report.finish())
    }
}

/// Exécute la requête et applique les vérifications.
///
/// Les redirections sont suivies ici plutôt que par `reqwest` : chaque saut doit
/// passer par le garde-fou d'adresses, et une politique de redirection ne peut
/// pas résoudre un nom. Le comportement reproduit celui d'un navigateur — 301,
/// 302 et 303 repassent en `GET` sans corps, 307 et 308 conservent la méthode —
/// et l'identifiant n'est renvoyé que vers l'hôte d'origine.
///
/// Ne renvoie `Err` que pour un identifiant inadapté : tout le reste est un
/// résultat de mesure, consigné dans le rapport.
async fn request(
    report: &mut Report,
    session: &Instrumented,
    options: &Options,
    credential: &Credential,
    allow_private: bool,
    budget: Duration,
) -> Result<(), ProbeError> {
    let auth = Auth::from_credential(credential)?;
    let started = Instant::now();
    let mut url = options.url.clone();
    let mut method = options.method.clone();
    let mut with_body = true;
    let mut redirects = 0u32;

    let (mut response, first_byte) = loop {
        let remaining = budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            report.fail(Failure::Timeout, "redirects exhausted the time budget");
            return Ok(());
        }

        let mut builder = session
            .client
            .request(method.clone(), url.clone())
            .timeout(remaining)
            .header(USER_AGENT, &options.user_agent);
        // Les en-têtes saisis (jeton, clé d'API…) ne quittent pas l'origine de la
        // cible, comme l'identifiant : une redirection ne doit pas les divulguer.
        let same_origin = same_origin(&url, &options.url);
        if same_origin {
            for (name, value) in &options.headers {
                builder = builder.header(name, value);
            }
        }
        if with_body && let Some(body) = &options.body {
            builder = builder.body(body.clone());
        }
        if same_origin {
            builder = auth.apply(builder);
        }

        // Chaque saut repart de zéro : seule la dernière requête est décomposée.
        session.clock.reset();
        let first_byte = Instant::now();
        let response = match builder.send().await {
            Ok(response) => response,
            Err(error) => {
                let (reason, detail) = classify(&error);
                report.fail(reason, detail);
                return Ok(());
            }
        };

        let Some(next) = redirect_target(&response, &url) else { break (response, first_byte) };
        if options.max_redirects == 0 {
            // Ne pas suivre : c'est la redirection elle-même que l'on surveille.
            break (response, first_byte);
        }
        let next = match next {
            Ok(next) => next,
            Err(detail) => {
                report.fail(Failure::Status, detail);
                return Ok(());
            }
        };
        redirects += 1;
        if redirects > options.max_redirects {
            report.fail(
                Failure::Status,
                format!("more than {} redirects, last one to {next}", options.max_redirects),
            );
            return Ok(());
        }
        if let Err(error) = guard::vet_url(&next, allow_private, remaining).await {
            let detail = match error {
                ProbeError::Config(detail) => detail,
                other => other.to_string(),
            };
            report.fail(Failure::Connect, format!("redirect to {next} refused: {detail}"));
            return Ok(());
        }

        if matches!(
            response.status(),
            StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
        ) {
            method = Method::GET;
            with_body = false;
        }
        url = next;
    };
    let first_byte = first_byte.elapsed();
    report.gauge("http_first_byte_seconds", first_byte.as_secs_f64());
    let tls_hint = session.tls_hint.filter(|_| url.scheme() == "https");
    let mut phases = session.clock.decompose(first_byte, tls_hint);

    let status = response.status();
    report.gauge("http_status_code", f64::from(status.as_u16()));
    if url.scheme() == "https" {
        for (header, present) in security_headers::security_headers(response.headers()) {
            report.gauge_with(
                "http_security_header",
                f64::from(u8::from(present)),
                "header",
                header,
            );
        }
    }
    if !options.accepted_status.accepts(status.as_u16()) {
        report.fail(
            Failure::Status,
            format!(
                "status {} is outside the accepted codes ({})",
                status.as_u16(),
                options.accepted_status.describe()
            ),
        );
    }

    // Le corps n'est rapatrié que si quelque chose doit y être cherché : sur un
    // simple contrôle de statut, le télécharger serait du trafic pur perte.
    let needs_body =
        options.keyword.is_some() || options.json.is_some() || options.content.is_some();
    if !needs_body {
        publish_phases(report, &phases);
        if let Some(length) = response.content_length() {
            report.gauge("http_content_bytes", length as f64);
        }
        return Ok(());
    }

    let read_started = Instant::now();
    let read = read_body(&mut response, options.max_body_bytes).await;
    phases.transfer = read_started.elapsed();
    publish_phases(report, &phases);
    let (body, truncated) = match read {
        Ok(body) => body,
        Err(error) => {
            report.fail(Failure::Body, format!("unreadable body: {error}"));
            return Ok(());
        }
    };
    report.gauge("http_content_bytes", body.len() as f64);

    // `from_utf8_lossy` plutôt qu'un refus : une page en ISO-8859-1 reste
    // parfaitement analysable pour y chercher « en ligne », et un moniteur n'a pas
    // à faire la police de l'encodage.
    let text = String::from_utf8_lossy(&body);
    verify_body(report, options, &text, truncated);
    // Une page d'erreur n'est pas un changement de contenu : l'empreinte n'est
    // publiée que pour une réponse acceptée, et la série garde sa dernière valeur.
    if let Some(content) = &options.content
        && options.accepted_status.accepts(status.as_u16())
    {
        report.gauge("http_content_fingerprint", f64::from(content.fingerprint(&text)));
    }
    Ok(())
}

/// Publie les cinq phases, zéros compris : une série qui apparaît et disparaît
/// romprait l'empilement du graphe.
fn publish_phases(report: &mut Report, phases: &Phases) {
    for (phase, seconds) in phases.series() {
        report.gauge_with("http_phase_seconds", seconds, "phase", phase);
    }
}

/// Applique les vérifications portant sur le corps de la réponse.
fn verify_body(report: &mut Report, options: &Options, text: &str, truncated: bool) {
    let note = if truncated {
        format!(" (body truncated at {} bytes)", options.max_body_bytes)
    } else {
        String::new()
    };

    if let Some(keyword) = &options.keyword
        && let Some(detail) = keyword.verify(text)
    {
        report.fail(Failure::Keyword, format!("{detail}{note}"));
    }

    let Some(expectation) = &options.json else { return };

    let document: serde_json::Value = match serde_json::from_str(text) {
        Ok(document) => document,
        Err(error) => {
            return report.fail(Failure::Body, format!("invalid JSON response: {error}{note}"));
        }
    };
    match check::json_at(&document, &expectation.path) {
        Err(detail) => report.fail(Failure::Json, detail),
        Ok(value) if !check::value_matches(value, &expectation.expected) => report.fail(
            Failure::Json,
            format!(
                "\"{}\" is \"{}\", expected \"{}\"",
                expectation.path,
                check::value_label(value),
                expectation.expected
            ),
        ),
        Ok(_) => {}
    }
}

/// Lit le corps sans dépasser la limite.
///
/// La lecture est bornée pour de bon, et non simplement tronquée après coup : une
/// URL mal choisie peut renvoyer un flux sans fin, et une sonde n'a aucune raison
/// de le rapatrier.
async fn read_body(
    response: &mut Response,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let room = max_bytes.saturating_sub(body.len());
        if chunk.len() >= room {
            body.extend_from_slice(&chunk[..room]);
            return Ok((body, true));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, false))
}

/// L'identifiant de la cible, sous la forme que la requête envoie.
enum Auth<'a> {
    None,
    Basic { username: &'a str, password: &'a str },
    Bearer(&'a str),
}

impl<'a> Auth<'a> {
    fn from_credential(credential: &'a Credential) -> Result<Self, ProbeError> {
        Ok(match credential {
            Credential::None => Self::None,
            Credential::UsernamePassword { username, password } => {
                Self::Basic { username, password }
            }
            Credential::ApiToken { token } => Self::Bearer(token),
            // Le libellé du type est repris, jamais le secret lui-même.
            other => {
                return Err(ProbeError::Config(format!(
                    "the HTTP probe accepts an API token or a username / password pair, \
                     configured credential: {}",
                    other.kind_label()
                )));
            }
        })
    }

    fn apply(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self {
            Self::None => builder,
            Self::Basic { username, password } => builder.basic_auth(username, Some(password)),
            Self::Bearer(token) => builder.bearer_auth(token),
        }
    }
}

/// Même schéma, même hôte, même port : là où l'identifiant peut être renvoyé.
fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// Destination d'une réponse de redirection, ou `None` si ce n'en est pas une.
///
/// `Err` décrit une redirection inexploitable : sans `Location`, vers un schéma
/// que la sonde ne parle pas, ou illisible.
fn redirect_target(response: &Response, current: &Url) -> Option<Result<Url, String>> {
    if !matches!(
        response.status(),
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    ) {
        return None;
    }
    let code = response.status().as_u16();
    let Some(location) = response.headers().get(LOCATION) else {
        return Some(Err(format!("status {code} without a Location header")));
    };
    let location = match location.to_str() {
        Ok(location) => location,
        Err(_) => return Some(Err(format!("status {code} with an unreadable Location header"))),
    };
    let next = match current.join(location) {
        Ok(next) => next,
        Err(error) => {
            return Some(Err(format!("status {code} with an invalid Location: {error}")));
        }
    };
    if !matches!(next.scheme(), "http" | "https") {
        return Some(Err(format!(
            "status {code} redirects to unsupported scheme \"{}\"",
            next.scheme()
        )));
    }
    Some(Ok(next))
}

/// Nature d'un échec de transport, telle que `reqwest` la qualifie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Timeout,
    Connect,
    Redirect,
    Body,
    Other,
}

fn classify(error: &reqwest::Error) -> (Failure, String) {
    let kind = if error.is_timeout() {
        Transport::Timeout
    } else if error.is_connect() {
        Transport::Connect
    } else if error.is_redirect() {
        Transport::Redirect
    } else if error.is_body() || error.is_decode() {
        Transport::Body
    } else {
        Transport::Other
    };

    let chain = cause_chain(error);
    (transport_failure(kind, &chain), chain)
}

/// Affine la nature d'un échec de transport à partir de sa chaîne de causes.
///
/// `reqwest` range résolution, connexion et TLS sous le même `is_connect()`. Or ce
/// ne sont pas les mêmes pannes : un nom qui ne se résout plus se corrige dans la
/// zone DNS, un port fermé sur le service, un certificat sur le serveur web.
/// Séparer les trois évite d'envoyer l'utilisateur vérifier la mauvaise chose.
fn transport_failure(kind: Transport, chain: &str) -> Failure {
    const TLS_MARKERS: &[&str] = &[
        "certificate",
        "certificat",
        "unknownissuer",
        "notvalidfor",
        "certexpired",
        "invalidcertificate",
        "handshake",
        "tls connection",
    ];
    const DNS_MARKERS: &[&str] = &[
        "dns error",
        "failed to lookup address",
        "name or service not known",
        "no such host",
        "nodename nor servname",
        "temporary failure in name resolution",
    ];

    match kind {
        Transport::Timeout => Failure::Timeout,
        Transport::Redirect => Failure::Status,
        Transport::Body => Failure::Body,
        Transport::Connect | Transport::Other => {
            let chain = chain.to_lowercase();
            if TLS_MARKERS.iter().any(|marker| chain.contains(marker)) {
                Failure::Tls
            } else if DNS_MARKERS.iter().any(|marker| chain.contains(marker)) {
                Failure::Dns
            } else {
                Failure::Connect
            }
        }
    }
}

/// Déroule la chaîne de causes : `reqwest` place le détail utile tout au fond.
fn cause_chain(error: &reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        message.push_str(" : ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::check::{Keyword, StatusRanges};
    use super::*;
    use crate::uptime::tags::test_support::cible;

    #[test]
    fn le_collecteur_annonce_son_type() {
        assert_eq!(HttpCollector::new().kind(), "http");
    }

    #[test]
    fn chaque_sonde_recoit_son_client_et_son_horloge() {
        let collector = HttpCollector::new();
        let (_, a) = collector.client(false, false).unwrap();
        let (_, b) = collector.client(true, true).unwrap();
        assert!(!Arc::ptr_eq(&a, &b), "une horloge par sonde, jamais partagée");
    }

    #[test]
    fn une_url_invalide_est_une_erreur_de_configuration_et_pas_une_panne() {
        let collector = HttpCollector::new();
        let error = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(collector.probe(&cible("http", "ftp://exemple.fr", &[])))
            .unwrap_err();
        assert!(matches!(error, ProbeError::Config(_)));
        assert!(!error.means_down());
    }

    #[test]
    fn resolution_connexion_et_tls_ne_se_confondent_pas() {
        let cas = [
            (Transport::Connect, "dns error: failed to lookup address information", Failure::Dns),
            (
                Transport::Connect,
                "tcp connect error: Connection refused (os error 111)",
                Failure::Connect,
            ),
            (Transport::Connect, "invalid peer certificate: UnknownIssuer", Failure::Tls),
            (Transport::Connect, "invalid peer certificate: CertExpired", Failure::Tls),
            (Transport::Timeout, "operation timed out", Failure::Timeout),
            (Transport::Redirect, "too many redirects", Failure::Status),
            (Transport::Body, "error decoding response body", Failure::Body),
        ];
        for (kind, chain, attendu) in cas {
            assert_eq!(transport_failure(kind, chain), attendu, "pour « {chain} »");
        }
    }

    #[test]
    fn un_echec_de_transport_inconnu_reste_une_panne_de_connexion() {
        assert_eq!(transport_failure(Transport::Other, "quelque chose"), Failure::Connect);
    }

    /// La boucle locale n'est joignable que depuis l'hôte de supervision : sans
    /// l'option, la sonde refuse avant tout appel réseau, avec une erreur de
    /// configuration qui nomme l'option à activer.
    #[tokio::test]
    async fn la_boucle_locale_est_refusee_sans_loption() {
        let collector = HttpCollector::new();
        for address in ["http://127.0.0.1:1/", "http://[::1]:1/", "http://169.254.169.254/"] {
            let error = collector.probe(&cible("http", address, &[])).await.unwrap_err();
            assert!(matches!(error, ProbeError::Config(_)), "{address} : {error}");
            assert!(!error.means_down(), "{address} : un refus n'est pas une panne");
            assert!(error.to_string().contains("allow_private_targets"), "{address} : {error}");
        }
    }

    /// Avec l'option, la boucle locale redevient une cible ordinaire : un port
    /// fermé est une mesure à zéro, pas une erreur.
    #[tokio::test]
    async fn avec_loption_la_boucle_locale_est_mesuree() {
        let ecoute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ecoute.local_addr().unwrap().port();
        drop(ecoute);

        let target = cible(
            "http",
            &format!("http://127.0.0.1:{port}/"),
            &[("allow_private_targets", "true"), ("timeout_seconds", "2")],
        );
        let samples = HttpCollector::new().probe(&target).await.expect("une mesure");
        let success = samples.iter().find(|s| s.metric == "probe_success").unwrap();
        assert_eq!(success.value, 0.0);
        let info = samples.iter().find(|s| s.metric == "probe_failure_info").unwrap();
        assert_eq!(info.labels.get("reason").map(String::as_str), Some("connect"));
    }

    /// L'empreinte du texte n'est publiée qu'avec `alert_on_change`, et jamais
    /// pour une réponse refusée : une page d'erreur n'est pas un nouveau contenu.
    #[tokio::test]
    async fn lempreinte_du_contenu_suit_loption_et_le_statut() {
        use axum::http::StatusCode as Code;
        use axum::routing::get;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = axum::Router::new()
            .route("/page", get(|| async { "<main><p>Prix : 10 CHF</p></main>" }))
            .route("/erreur", get(|| async { (Code::SERVICE_UNAVAILABLE, "<p>Maintenance</p>") }));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let empreinte = |samples: &[Sample]| {
            samples.iter().find(|s| s.metric == "probe_http_content_fingerprint").map(|s| s.value)
        };
        let sonde = |chemin: &str, tags: &[(&str, &str)]| {
            let mut tags = tags.to_vec();
            tags.push(("allow_private_targets", "true"));
            cible("http", &format!("http://127.0.0.1:{port}{chemin}"), &tags)
        };
        let collector = HttpCollector::new();

        let sans = collector.probe(&sonde("/page", &[])).await.unwrap();
        assert!(empreinte(&sans).is_none(), "sans l'option, rien n'est publié");

        let avec = collector.probe(&sonde("/page", &[("alert_on_change", "true")])).await.unwrap();
        let valeur = empreinte(&avec).expect("empreinte publiée");
        assert!(valeur.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&valeur));

        let erreur =
            collector.probe(&sonde("/erreur", &[("alert_on_change", "true")])).await.unwrap();
        assert!(empreinte(&erreur).is_none(), "une réponse refusée ne publie pas d'empreinte");
    }

    /// Faux service sur la boucle locale : une page JSON, une redirection vers
    /// elle, une redirection vers un autre port de la boucle locale, et une
    /// boucle de redirections.
    async fn faux_service() -> String {
        use axum::response::Redirect;
        use axum::routing::get;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = axum::Router::new()
            .route("/final", get(|| async { format!(r#"{{"etat":"{}"}}"#, "x".repeat(100)) }))
            .route("/redirect", get(|| async { Redirect::to("/final") }))
            .route("/loop", get(|| async { Redirect::to("/loop") }))
            .route("/to-loopback", get(|| async { Redirect::to("http://127.0.0.1:1/") }));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        format!("http://127.0.0.1:{port}")
    }

    fn session(collector: &HttpCollector, insecure: bool, private: bool) -> Instrumented {
        let (client, clock) = collector.client(insecure, private).unwrap();
        Instrumented { client, clock, tls_hint: None }
    }

    fn raison(samples: &[Sample]) -> Option<String> {
        samples
            .iter()
            .find(|s| s.metric == "probe_failure_info")
            .and_then(|s| s.labels.get("reason").cloned())
    }

    #[tokio::test]
    async fn les_redirections_sont_suivies_a_la_main_et_la_valeur_trouvee_tronquee() {
        let base = faux_service().await;
        let collector = HttpCollector::new();

        let target = cible(
            "http",
            &format!("{base}/redirect"),
            &[("allow_private_targets", "true"), ("json_path", "$.etat"), ("json_expect", "ok")],
        );
        let options = Options::from_target(&target).unwrap();
        let client = session(&collector, false, true);
        let mut report = Report::new("http");
        request(&mut report, &client, &options, &Credential::None, true, options.timeout)
            .await
            .unwrap();
        let detail = report.detail().expect("la valeur diffère de l'attente").to_string();
        assert!(detail.contains("xxxx…"), "{detail}");
        assert!(!detail.contains(&"x".repeat(33)), "la valeur est tronquée : {detail}");
        let samples = report.finish();
        assert_eq!(raison(&samples).as_deref(), Some("json"));
        let status = samples.iter().find(|s| s.metric == "probe_http_status_code").unwrap();
        assert_eq!(status.value, 200.0, "le statut est celui de la page finale");

        // Sans les suivre, c'est la redirection elle-même qui est mesurée.
        let sans_suivi = cible(
            "http",
            &format!("{base}/redirect"),
            &[("allow_private_targets", "true"), ("follow_redirects", "false")],
        );
        let samples = collector.probe(&sans_suivi).await.unwrap();
        assert_eq!(raison(&samples).as_deref(), Some("status"));
        let status = samples.iter().find(|s| s.metric == "probe_http_status_code").unwrap();
        assert_eq!(status.value, 303.0);

        // Une boucle s'arrête au plafond.
        let boucle = cible(
            "http",
            &format!("{base}/loop"),
            &[("allow_private_targets", "true"), ("max_redirects", "3")],
        );
        let samples = collector.probe(&boucle).await.unwrap();
        assert_eq!(raison(&samples).as_deref(), Some("status"));
    }

    /// Le garde-fou s'applique à chaque saut : une page autorisée qui redirige
    /// vers la boucle locale n'y emmène pas la sonde. Le premier saut est fait
    /// sans l'option — `request` ne vérifie que les sauts suivants, `probe` ayant
    /// déjà vérifié le premier.
    #[tokio::test]
    async fn une_redirection_vers_la_boucle_locale_est_refusee() {
        let base = faux_service().await;
        let collector = HttpCollector::new();
        let target = cible("http", &format!("{base}/to-loopback"), &[]);
        let options = Options::from_target(&target).unwrap();
        let client = session(&collector, false, false);

        let mut report = Report::new("http");
        request(&mut report, &client, &options, &Credential::None, false, options.timeout)
            .await
            .unwrap();
        let detail = report.detail().expect("la redirection est refusée").to_string();
        assert!(detail.contains("refused"), "{detail}");
        assert!(detail.contains("allow_private_targets"), "{detail}");
        assert_eq!(raison(&report.finish()).as_deref(), Some("connect"));
    }

    /// Les en-têtes saisis suivent une redirection vers la même origine, mais pas
    /// vers une autre (ici un autre port de la boucle locale).
    #[tokio::test]
    async fn les_en_tetes_saisis_ne_suivent_pas_une_redirection_vers_une_autre_origine() {
        use axum::extract::State;
        use axum::http::HeaderMap;
        use axum::response::Redirect;
        use axum::routing::get;

        type Vus = Arc<Mutex<Vec<bool>>>;
        async fn ecoute(vus: Vus, router: axum::Router<Vus>) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let router = router.with_state(vus);
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            format!("http://127.0.0.1:{port}")
        }
        async fn page(State(vus): State<Vus>, headers: HeaderMap) -> &'static str {
            vus.lock().unwrap().push(headers.contains_key("x-secret"));
            "ok"
        }

        let vus_b: Vus = Arc::default();
        let b = ecoute(vus_b.clone(), axum::Router::new().route("/page", get(page))).await;
        let cible_b = format!("{b}/page");
        let vus_a: Vus = Arc::default();
        let routes_a = axum::Router::new()
            .route("/page", get(page))
            .route("/meme-origine", get(|| async { Redirect::to("/page") }))
            .route("/autre-origine", get(move || async move { Redirect::to(&cible_b) }));
        let a = ecoute(vus_a.clone(), routes_a).await;

        let collector = HttpCollector::new();
        let client = session(&collector, false, true);
        for chemin in ["meme-origine", "autre-origine"] {
            let target = cible(
                "http",
                &format!("{a}/{chemin}"),
                &[("allow_private_targets", "true"), ("headers", "X-Secret: jeton")],
            );
            let options = Options::from_target(&target).unwrap();
            let mut report = Report::new("http");
            request(&mut report, &client, &options, &Credential::None, true, options.timeout)
                .await
                .unwrap();
        }
        assert_eq!(*vus_a.lock().unwrap(), vec![true], "même origine : l'en-tête est envoyé");
        assert_eq!(*vus_b.lock().unwrap(), vec![false], "autre origine : l'en-tête est retenu");
    }

    #[test]
    fn la_destination_dune_redirection_se_lit_relativement_a_lurl_courante() {
        let current = Url::parse("https://exemple.fr/app/page").unwrap();
        let response = axum_response(302, Some("../sante"));
        let next = redirect_target(&response, &current).unwrap().unwrap();
        assert_eq!(next.as_str(), "https://exemple.fr/sante");

        assert!(redirect_target(&axum_response(200, None), &current).is_none());
        assert!(redirect_target(&axum_response(301, None), &current).unwrap().is_err());
        assert!(redirect_target(&axum_response(307, Some("ftp://x/")), &current).unwrap().is_err());
    }

    fn axum_response(status: u16, location: Option<&str>) -> Response {
        let mut builder = axum::http::Response::builder().status(status);
        if let Some(location) = location {
            builder = builder.header("location", location);
        }
        Response::from(builder.body("").unwrap())
    }

    #[test]
    fn lidentifiant_ne_suit_que_vers_la_meme_origine() {
        let a = Url::parse("https://exemple.fr/a").unwrap();
        assert!(same_origin(&a, &Url::parse("https://exemple.fr:443/b").unwrap()));
        assert!(!same_origin(&a, &Url::parse("http://exemple.fr/a").unwrap()));
        assert!(!same_origin(&a, &Url::parse("https://autre.fr/a").unwrap()));
        assert!(!same_origin(&a, &Url::parse("https://exemple.fr:8443/a").unwrap()));
    }

    fn options(address: &str, tags: &[(&str, &str)]) -> Options {
        Options::from_target(&cible("http", address, tags)).expect("options valides")
    }

    fn rapport() -> Report {
        Report::new("http")
    }

    #[test]
    fn un_mot_cle_present_laisse_la_sonde_au_vert() {
        let options = options("https://exemple.fr", &[("keyword", "en ligne")]);
        let mut report = rapport();
        verify_body(&mut report, &options, "<p>Service en ligne</p>", false);
        assert!(report.is_up());
    }

    #[test]
    fn un_mot_cle_absent_fait_echouer_la_sonde_sans_la_rendre_muette() {
        let options = options("https://exemple.fr", &[("keyword", "en ligne")]);
        let mut report = rapport();
        verify_body(&mut report, &options, "<p>Erreur 500</p>", false);
        assert!(!report.is_up());

        let samples = report.finish();
        let success = samples.iter().find(|s| s.metric == "probe_success").unwrap();
        assert_eq!(success.value, 0.0, "le zéro doit être écrit, pas laissé en trou de série");
    }

    #[test]
    fn la_troncature_du_corps_est_dite_dans_le_motif_dechec() {
        let options =
            options("https://exemple.fr", &[("keyword", "final"), ("max_body_bytes", "16")]);
        let mut report = rapport();
        verify_body(&mut report, &options, "début seulement", true);
        assert!(report.detail().unwrap().contains("truncated"), "{:?}", report.detail());
    }

    #[test]
    fn une_valeur_json_conforme_laisse_la_sonde_au_vert() {
        let options =
            options("https://exemple.fr", &[("json_path", "$.etat"), ("json_expect", "ok")]);
        let mut report = rapport();
        verify_body(&mut report, &options, r#"{"etat":"ok","version":3}"#, false);
        assert!(report.is_up());
    }

    #[test]
    fn une_valeur_json_differente_est_signalee_avec_ce_qui_a_ete_trouve() {
        let options =
            options("https://exemple.fr", &[("json_path", "$.etat"), ("json_expect", "ok")]);
        let mut report = rapport();
        verify_body(&mut report, &options, r#"{"etat":"degrade"}"#, false);
        let detail = report.detail().expect("motif attendu");
        assert!(detail.contains("degrade"), "{detail}");
        assert!(detail.contains("ok"), "{detail}");
    }

    #[test]
    fn un_corps_qui_nest_pas_du_json_est_un_echec_de_reponse() {
        let options =
            options("https://exemple.fr", &[("json_path", "$.etat"), ("json_expect", "ok")]);
        let mut report = rapport();
        verify_body(&mut report, &options, "<html>page de connexion</html>", false);
        assert!(!report.is_up());
        let samples = report.finish();
        let info = samples.iter().find(|s| s.metric == "probe_failure_info").unwrap();
        assert_eq!(info.labels.get("reason").map(String::as_str), Some("body"));
    }

    #[test]
    fn le_mot_cle_lemporte_sur_lattente_json_quand_les_deux_echouent() {
        let options = options(
            "https://exemple.fr",
            &[("keyword", "en ligne"), ("json_path", "$.etat"), ("json_expect", "ok")],
        );
        let mut report = rapport();
        verify_body(&mut report, &options, r#"{"etat":"degrade"}"#, false);
        // Le premier échec constaté est celui qui a du sens : la vérification la
        // plus simple d'abord.
        assert!(report.detail().unwrap().contains("keyword"), "{:?}", report.detail());
    }

    #[test]
    fn le_type_de_letiquette_de_mot_cle_est_bien_celui_configure() {
        let options =
            options("https://exemple.fr", &[("keyword", "Exception"), ("keyword_absent", "oui")]);
        assert_eq!(
            options.keyword,
            Some(Keyword { needle: "Exception".into(), inverted: true, case_sensitive: false })
        );
    }

    #[test]
    fn les_codes_acceptes_configures_sont_bien_ceux_appliques() {
        let options = options("https://exemple.fr", &[("accepted_status", "200,401")]);
        assert!(options.accepted_status.accepts(401));
        assert!(!options.accepted_status.accepts(403));
        assert_eq!(StatusRanges::parse("200,401").unwrap(), options.accepted_status);
    }

    /// Faux service avec une page lente : l'attente se retrouve dans `processing`.
    async fn service_lent() -> String {
        use axum::routing::get;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = axum::Router::new().route(
            "/lent",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(150)).await;
                "bonjour"
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        format!("http://127.0.0.1:{port}")
    }

    fn phases_publiees(samples: &[Sample]) -> HashMap<String, f64> {
        samples
            .iter()
            .filter(|s| s.metric == "probe_http_phase_seconds")
            .map(|s| (s.labels.get("phase").cloned().unwrap(), s.value))
            .collect()
    }

    #[tokio::test]
    async fn les_cinq_phases_sont_publiees_et_somment_au_premier_octet() {
        let base = service_lent().await;
        let target = cible(
            "http",
            &format!("{base}/lent"),
            &[("allow_private_targets", "true"), ("timeout_seconds", "5")],
        );
        let samples = HttpCollector::new().probe(&target).await.unwrap();
        let phases = phases_publiees(&samples);
        for phase in ["dns", "connect", "tls", "processing", "transfer"] {
            assert!(phases.contains_key(phase), "phase « {phase} » absente : {phases:?}");
        }
        assert!(phases["processing"] >= 0.1, "l'attente du serveur : {phases:?}");
        assert_eq!(phases["tls"], 0.0, "pas de TLS en clair");
        assert_eq!(phases["dns"], 0.0, "une adresse littérale ne se résout pas");
        assert_eq!(phases["transfer"], 0.0, "le corps n'est pas lu sans mot-clé");

        let first_byte = samples.iter().find(|s| s.metric == "probe_http_first_byte_seconds");
        let somme: f64 = phases.values().sum();
        let attendu = first_byte.expect("premier octet").value;
        assert!((somme - attendu).abs() < 1e-6, "{somme} != {attendu} : {phases:?}");
    }

    #[tokio::test]
    async fn la_lecture_du_corps_alimente_la_phase_transfer() {
        let base = service_lent().await;
        let target = cible(
            "http",
            &format!("{base}/lent"),
            &[("allow_private_targets", "true"), ("keyword", "bonjour")],
        );
        let samples = HttpCollector::new().probe(&target).await.unwrap();
        let success = samples.iter().find(|s| s.metric == "probe_success").unwrap();
        assert_eq!(success.value, 1.0);
        let phases = phases_publiees(&samples);
        assert_eq!(phases.len(), 5, "{phases:?}");
        assert!(phases["transfer"] >= 0.0);
        let first_byte = samples.iter().find(|s| s.metric == "probe_http_first_byte_seconds");
        let total = samples.iter().find(|s| s.metric == "probe_duration_seconds").unwrap();
        let somme: f64 = phases.values().sum();
        assert!(somme >= first_byte.unwrap().value);
        assert!(somme <= total.value + 1e-6, "{somme} > {}", total.value);
    }

    /// Un nom, pas une adresse : le résolveur est appelé et la phase `dns` existe.
    #[tokio::test]
    async fn un_nom_passe_par_le_resolveur_chronometre() {
        let base = service_lent().await;
        let port = base.rsplit(':').next().unwrap();
        let target = cible(
            "http",
            &format!("http://localhost:{port}/lent"),
            &[("allow_private_targets", "true")],
        );
        let samples = HttpCollector::new().probe(&target).await.unwrap();
        let success = samples.iter().find(|s| s.metric == "probe_success").unwrap();
        assert_eq!(success.value, 1.0, "{samples:?}");
        let phases = phases_publiees(&samples);
        assert!(phases["dns"] >= 0.0 && phases["connect"] >= 0.0, "{phases:?}");
        assert!(phases["processing"] >= 0.1, "{phases:?}");
    }

    #[tokio::test]
    async fn une_redirection_ne_compte_que_le_dernier_saut() {
        let base = faux_service().await;
        let target =
            cible("http", &format!("{base}/redirect"), &[("allow_private_targets", "true")]);
        let samples = HttpCollector::new().probe(&target).await.unwrap();
        let phases = phases_publiees(&samples);
        let first_byte = samples.iter().find(|s| s.metric == "probe_http_first_byte_seconds");
        let somme: f64 = phases.values().sum();
        assert!((somme - first_byte.unwrap().value).abs() < 1e-6, "{phases:?}");
    }
}
