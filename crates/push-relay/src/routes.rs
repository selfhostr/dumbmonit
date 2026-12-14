//! Routes HTTP du relais (protocole DumbMonit, sans base de données).
//!
//! - `POST /v1/register` : l'application remet son jeton (FCM sur Android, APNs
//!   sur iOS), sa plateforme, la clé VAPID du serveur DumbMonit et, en option,
//!   l'identifiant de l'application (`dumbmonit` par défaut) ; le relais répond
//!   une adresse d'abonnement Web Push.
//! - `POST /v1/p/{sealed}` : un serveur y envoie un Web Push ordinaire
//!   (RFC 8030), que le relais remet à FCM ou à APNs, selon l'application et
//!   la plateforme scellées dans l'adresse, sans le déchiffrer.
//! - `GET /healthz` et `GET /health` (cette dernière, au format de Plimail).
//!
//! Les routes de Plimail (`/register`, `/push/:token`) sont dans `plimail/`.
//! Aucun journal ne contient de corps, de jeton ni d'adresse scellée.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_ENCODING, RETRY_AFTER};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::json;

use crate::apns;
use crate::apps::{self, Apps};
use crate::fcm::{self, Outgoing, SendError};
use crate::limit::{self, RateLimiter};
use crate::seal::{Platform, Sealer, Subscription};
use crate::vapid;

/// Taille maximale d'un message Web Push (RFC 8030 §7.2 : au moins 4096
/// octets doivent être acceptés ; le relais n'accepte pas davantage).
pub const MAX_BODY: usize = 4096;
/// Taille maximale d'une demande d'enregistrement.
const MAX_REGISTER_BODY: usize = 2048;
/// Longueur maximale d'un jeton FCM (ils font aujourd'hui environ 160
/// caractères) : l'adresse scellée reste bien sous les 2048 caractères que le
/// serveur DumbMonit accepte pour un abonnement.
pub const MAX_FCM_TOKEN_LEN: usize = 512;
/// Urgences Web Push (RFC 8030 §5.3).
const URGENCIES: [&str; 4] = ["very-low", "low", "normal", "high"];

/// Quotas, par minute (0 = désactivé).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub register_per_ip: u32,
    pub push_per_ip: u32,
    pub push_per_endpoint: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { register_per_ip: 20, push_per_ip: 600, push_per_endpoint: 60 }
    }
}

/// État partagé du relais.
pub struct Relay {
    /// Clés de scellement ; sans elles (relais Plimail seul), les routes
    /// `/v1/*` ne sont pas servies.
    sealer: Option<Sealer>,
    /// Adresse publique, sans barre oblique finale (base des adresses émises).
    public_base: String,
    /// Origine publique, que l'`aud` VAPID doit désigner.
    audience: String,
    /// Applications servies ; une application sans service pour une
    /// plateforme répond 503 à ses envois.
    apps: Arc<Apps>,
    register_per_ip: RateLimiter,
    push_per_ip: RateLimiter,
    push_per_endpoint: RateLimiter,
    /// En-tête posé par le mandataire inverse pour l'adresse du client.
    client_ip_header: Option<HeaderName>,
}

impl Relay {
    /// `public_url` : `https://push.example.org` (un chemin est permis).
    pub fn new(
        sealer: Option<Sealer>,
        public_url: &reqwest::Url,
        apps: Arc<Apps>,
        limits: Limits,
        client_ip_header: Option<HeaderName>,
    ) -> Self {
        let mut public_base = public_url.as_str().trim_end_matches('/').to_string();
        if let Some(query) = public_base.find(['?', '#']) {
            public_base.truncate(query);
        }
        Self {
            sealer,
            public_base,
            audience: public_url.origin().ascii_serialization(),
            apps,
            register_per_ip: RateLimiter::per_minute(limits.register_per_ip),
            push_per_ip: RateLimiter::per_minute(limits.push_per_ip),
            push_per_endpoint: RateLimiter::per_minute(limits.push_per_endpoint),
            client_ip_header,
        }
    }

    /// Origine que les jetons VAPID doivent viser.
    pub fn audience(&self) -> &str {
        &self.audience
    }
}

pub fn router(relay: Arc<Relay>) -> Router {
    let mut router = Router::new().route("/healthz", get(healthz)).route("/health", get(health));
    if relay.sealer.is_some() {
        router = router
            .route("/v1/register", post(register).layer(DefaultBodyLimit::max(MAX_REGISTER_BODY)))
            .route("/v1/p/{sealed}", post(push).layer(DefaultBodyLimit::max(MAX_BODY)));
    }
    router.with_state(relay)
}

/// Clé de quota du client : l'en-tête du mandataire s'il est configuré
/// (dernière valeur de la liste, celle qu'il a ajoutée), sinon l'adresse de
/// la connexion.
pub fn client_key(parts: &Parts, header: Option<&HeaderName>) -> String {
    if let Some(name) = header
        && let Some(value) = parts.headers.get(name).and_then(|v| v.to_str().ok())
        && let Some(Ok(ip)) = value.rsplit(',').next().map(|v| v.trim().parse::<IpAddr>())
    {
        return limit::ip_key(ip);
    }
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
    peer.map(limit::ip_key).unwrap_or_else(|| "unknown".to_string())
}

/// Adresse du client, pour les quotas.
pub struct ClientIp(pub String);

impl FromRequestParts<Arc<Relay>> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        relay: &Arc<Relay>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(client_key(parts, relay.client_ip_header.as_ref())))
    }
}

/// Aucune réponse du relais ne doit rester dans un cache intermédiaire.
fn no_store() -> [(HeaderName, HeaderValue); 1] {
    [(CACHE_CONTROL, HeaderValue::from_static("no-store"))]
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn plain(status: StatusCode, reason: &'static str) -> Response {
    (status, no_store(), reason).into_response()
}

fn retry_later(status: StatusCode, reason: &'static str, seconds: u64) -> Response {
    let mut response = plain(status, reason);
    response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(seconds));
    response
}

/// État au format DumbMonit : `fcm` et `apns` décrivent l'application
/// DumbMonit, `apps` liste toutes les applications servies.
async fn healthz(State(relay): State<Arc<Relay>>) -> Response {
    let dumbmonit = relay.apps.get(apps::DUMBMONIT);
    let fcm = dumbmonit.is_some_and(|app| app.fcm.is_some());
    let apns = dumbmonit.is_some_and(|app| app.apns.is_some());
    let ids: Vec<&str> = relay.apps.ids().collect();
    let body = json!({ "status": "ok", "fcm": fcm, "apns": apns, "apps": ids });
    (StatusCode::OK, no_store(), axum::Json(body)).into_response()
}

/// État au format de Plimail (`{"ok":true}`), que vérifient son image et
/// ses scripts.
async fn health() -> Response {
    axum::Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct RegisterRequest {
    token: String,
    vapid: String,
    /// `android` (défaut) ou `ios`.
    #[serde(default)]
    platform: Platform,
    /// Identifiant de l'application, `dumbmonit` par défaut.
    #[serde(default)]
    app: Option<String>,
}

/// Jeton plausible pour la plateforme : un jeton d'appareil APNs est
/// hexadécimal ; un jeton FCM, de l'ASCII imprimable sans espace.
fn valid_token(platform: Platform, token: &str) -> bool {
    if platform == Platform::Ios {
        return apns::valid_device_token(token);
    }
    !token.is_empty()
        && token.len() <= MAX_FCM_TOKEN_LEN
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b":-_.".contains(&b))
}

/// Clé VAPID valide : point P-256 non compressé, en base64url.
fn valid_vapid(vapid: &str) -> bool {
    let Ok(raw) = URL_SAFE_NO_PAD.decode(vapid.trim_end_matches('=')) else {
        return false;
    };
    raw.len() == 65 && raw[0] == 0x04 && p256::PublicKey::from_sec1_bytes(&raw).is_ok()
}

async fn register(
    State(relay): State<Arc<Relay>>,
    ClientIp(ip): ClientIp,
    body: Bytes,
) -> Response {
    let Some(sealer) = relay.sealer.as_ref() else {
        return plain(StatusCode::NOT_FOUND, "not served by this relay");
    };
    if let Err(seconds) = relay.register_per_ip.check(&ip) {
        return retry_later(StatusCode::TOO_MANY_REQUESTS, "too many registrations", seconds);
    }
    let Ok(request) = serde_json::from_slice::<RegisterRequest>(&body) else {
        return plain(StatusCode::BAD_REQUEST, "expected {\"token\": ..., \"vapid\": ...}");
    };
    let app = request.app.unwrap_or_else(|| apps::DUMBMONIT.to_string());
    if relay.apps.get(&app).is_none() {
        return plain(StatusCode::BAD_REQUEST, "unknown app");
    }
    if !valid_token(request.platform, &request.token) {
        return plain(StatusCode::BAD_REQUEST, "invalid device token");
    }
    if !valid_vapid(&request.vapid) {
        return plain(StatusCode::BAD_REQUEST, "invalid VAPID public key");
    }
    let vapid = request.vapid.trim_end_matches('=').to_string();
    let sealed = sealer.seal(&Subscription {
        token: request.token,
        vapid,
        platform: request.platform,
        app,
    });
    let endpoint = format!("{}/v1/p/{sealed}", relay.public_base);
    (StatusCode::OK, no_store(), axum::Json(json!({ "endpoint": endpoint }))).into_response()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

async fn push(
    State(relay): State<Arc<Relay>>,
    ClientIp(ip): ClientIp,
    Path(sealed): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(sealer) = relay.sealer.as_ref() else {
        return plain(StatusCode::NOT_FOUND, "unknown subscription");
    };
    if let Err(seconds) = relay.push_per_ip.check(&ip) {
        return retry_later(StatusCode::TOO_MANY_REQUESTS, "too many messages", seconds);
    }
    // Adresse inconnue (clé retirée, donnée modifiée) : 404, que le serveur
    // traite comme un abonnement disparu.
    let Some(subscription) = sealer.unseal(&sealed) else {
        return plain(StatusCode::NOT_FOUND, "unknown subscription");
    };
    if let Err(seconds) = relay.push_per_endpoint.check(&sealed) {
        return retry_later(StatusCode::TOO_MANY_REQUESTS, "too many messages", seconds);
    }

    let Some(authorization) = header_str(&headers, AUTHORIZATION.as_str()) else {
        return plain(StatusCode::UNAUTHORIZED, vapid::VapidError::Malformed.reason());
    };
    let checked = vapid::verify(authorization, &subscription.vapid, &relay.audience, now_secs());
    if let Err(error) = checked {
        let status = match error {
            vapid::VapidError::KeyMismatch => StatusCode::FORBIDDEN,
            _ => StatusCode::UNAUTHORIZED,
        };
        return plain(status, error.reason());
    }

    let encoding = header_str(&headers, CONTENT_ENCODING.as_str());
    if !encoding.is_some_and(|value| value.trim().eq_ignore_ascii_case("aes128gcm")) {
        return plain(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Content-Encoding must be aes128gcm");
    }
    if body.is_empty() {
        return plain(StatusCode::BAD_REQUEST, "empty message");
    }
    if body.len() > MAX_BODY {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "message larger than 4096 bytes");
    }
    let ttl = header_str(&headers, "ttl").and_then(|value| value.trim().parse::<u64>().ok());
    let Some(ttl_secs) = ttl else {
        return plain(StatusCode::BAD_REQUEST, "missing or invalid TTL header");
    };
    let urgency = match headers.get("urgency") {
        None => "normal".to_string(),
        Some(value) => {
            let value = value.to_str().unwrap_or_default().trim().to_ascii_lowercase();
            if !URGENCIES.contains(&value.as_str()) {
                return plain(StatusCode::BAD_REQUEST, "invalid Urgency header");
            }
            value
        }
    };
    // APNs n'a pas cette limite : une charge trop grande part sans corps chiffré.
    if subscription.platform == Platform::Android && !fcm::fits(body.len(), &urgency) {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "message too large for FCM once encoded");
    }
    let sender =
        relay.apps.get(&subscription.app).and_then(|app| app.sender(subscription.platform));
    let Some(sender) = sender else {
        return retry_later(StatusCode::SERVICE_UNAVAILABLE, "push service not configured", 3600);
    };

    let message = Outgoing {
        token: subscription.token.as_str(),
        body: &body,
        urgency: &urgency,
        ttl_secs,
        topic: None,
        sandbox: None,
    };
    match sender.send(&message).await {
        Ok(()) => {
            let ttl = [(HeaderName::from_static("ttl"), HeaderValue::from(ttl_secs))];
            (StatusCode::CREATED, ttl).into_response()
        }
        Err(SendError::Gone) => plain(StatusCode::GONE, "subscription expired"),
        Err(SendError::Rejected) => {
            plain(StatusCode::BAD_REQUEST, "message rejected by the push service")
        }
        Err(error @ SendError::Unavailable { .. }) => {
            let seconds = error.retry_after_secs();
            retry_later(StatusCode::BAD_GATEWAY, "push service unavailable", seconds)
        }
        Err(SendError::Internal) => retry_later(
            StatusCode::BAD_GATEWAY,
            "relay cannot authenticate to the push service",
            fcm::DEFAULT_RETRY_AFTER_SECS,
        ),
    }
}
