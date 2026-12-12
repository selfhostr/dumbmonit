//! Routes HTTP du relais.
//!
//! - `POST /v1/register` : l'application remet son jeton (FCM sur Android, APNs
//!   sur iOS), sa plateforme et la clé VAPID du serveur DumbMonit ; le relais
//!   répond une adresse d'abonnement Web Push.
//! - `POST /v1/p/{sealed}` : un serveur DumbMonit y envoie un Web Push
//!   ordinaire (RFC 8030), que le relais remet à FCM ou à APNs, selon la
//!   plateforme scellée dans l'adresse, sans le déchiffrer.
//! - `GET /healthz`.
//!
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
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;

use crate::apns;
use crate::fcm::{self, Outgoing, PushSender, SendError};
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
    sealer: Sealer,
    /// Adresse publique, sans barre oblique finale (base des adresses émises).
    public_base: String,
    /// Origine publique, que l'`aud` VAPID doit désigner.
    audience: String,
    sender: Option<Arc<dyn PushSender>>,
    /// Remise vers les iPhone ; absente, ils reçoivent 503.
    apns: Option<Arc<dyn PushSender>>,
    register_per_ip: RateLimiter,
    push_per_ip: RateLimiter,
    push_per_endpoint: RateLimiter,
    /// En-tête posé par le mandataire inverse pour l'adresse du client.
    client_ip_header: Option<HeaderName>,
}

impl Relay {
    /// `public_url` : `https://push.example.org` (un chemin est permis).
    pub fn new(
        sealer: Sealer,
        public_url: &reqwest::Url,
        sender: Option<Arc<dyn PushSender>>,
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
            sender,
            apns: None,
            register_per_ip: RateLimiter::per_minute(limits.register_per_ip),
            push_per_ip: RateLimiter::per_minute(limits.push_per_ip),
            push_per_endpoint: RateLimiter::per_minute(limits.push_per_endpoint),
            client_ip_header,
        }
    }

    /// Branche la remise vers APNs (iOS).
    pub fn with_apns(mut self, apns: Option<Arc<dyn PushSender>>) -> Self {
        self.apns = apns;
        self
    }

    /// Service de remise de la plateforme, s'il est configuré.
    fn sender_for(&self, platform: Platform) -> Option<&Arc<dyn PushSender>> {
        match platform {
            Platform::Android => self.sender.as_ref(),
            Platform::Ios => self.apns.as_ref(),
        }
    }

    /// Origine que les jetons VAPID doivent viser.
    pub fn audience(&self) -> &str {
        &self.audience
    }
}

pub fn router(relay: Arc<Relay>) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/register", post(register).layer(DefaultBodyLimit::max(MAX_REGISTER_BODY)))
        .route("/v1/p/{sealed}", post(push).layer(DefaultBodyLimit::max(MAX_BODY)))
        .with_state(relay)
}

/// Adresse du client, pour les quotas : l'en-tête du mandataire s'il est
/// configuré (dernière valeur de la liste, celle qu'il a ajoutée), sinon
/// l'adresse de la connexion.
pub struct ClientIp(pub String);

impl FromRequestParts<Arc<Relay>> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        relay: &Arc<Relay>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(name) = &relay.client_ip_header
            && let Some(value) = parts.headers.get(name).and_then(|v| v.to_str().ok())
            && let Some(Ok(ip)) = value.rsplit(',').next().map(|v| v.trim().parse::<IpAddr>())
        {
            return Ok(Self(limit::ip_key(ip)));
        }
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
        Ok(Self(peer.map(limit::ip_key).unwrap_or_else(|| "unknown".to_string())))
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

async fn healthz(State(relay): State<Arc<Relay>>) -> Response {
    let (fcm, apns) = (relay.sender.is_some(), relay.apns.is_some());
    let body = json!({ "status": "ok", "fcm": fcm, "apns": apns });
    (StatusCode::OK, no_store(), axum::Json(body)).into_response()
}

#[derive(Deserialize)]
struct RegisterRequest {
    token: String,
    vapid: String,
    /// `android` (défaut) ou `ios`.
    #[serde(default)]
    platform: Platform,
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
    if let Err(seconds) = relay.register_per_ip.check(&ip) {
        return retry_later(StatusCode::TOO_MANY_REQUESTS, "too many registrations", seconds);
    }
    let Ok(request) = serde_json::from_slice::<RegisterRequest>(&body) else {
        return plain(StatusCode::BAD_REQUEST, "expected {\"token\": ..., \"vapid\": ...}");
    };
    if !valid_token(request.platform, &request.token) {
        return plain(StatusCode::BAD_REQUEST, "invalid device token");
    }
    if !valid_vapid(&request.vapid) {
        return plain(StatusCode::BAD_REQUEST, "invalid VAPID public key");
    }
    let vapid = request.vapid.trim_end_matches('=').to_string();
    let sealed = relay.sealer.seal(&Subscription {
        token: request.token,
        vapid,
        platform: request.platform,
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
    if let Err(seconds) = relay.push_per_ip.check(&ip) {
        return retry_later(StatusCode::TOO_MANY_REQUESTS, "too many messages", seconds);
    }
    // Adresse inconnue (clé retirée, donnée modifiée) : 404, que le serveur
    // traite comme un abonnement disparu.
    let Some(subscription) = relay.sealer.unseal(&sealed) else {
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
    let Some(sender) = relay.sender_for(subscription.platform) else {
        return retry_later(StatusCode::SERVICE_UNAVAILABLE, "push service not configured", 3600);
    };

    let body_b64 = STANDARD.encode(body);
    let token = subscription.token.as_str();
    let message = Outgoing { token, body_b64: &body_b64, urgency: &urgency, ttl_secs };
    match sender.send(&message).await {
        Ok(()) => {
            let ttl = [(HeaderName::from_static("ttl"), HeaderValue::from(ttl_secs))];
            (StatusCode::CREATED, ttl).into_response()
        }
        Err(SendError::Gone) => plain(StatusCode::GONE, "subscription expired"),
        Err(SendError::Rejected) => {
            plain(StatusCode::BAD_REQUEST, "message rejected by the push service")
        }
        Err(SendError::Unavailable { retry_after }) => {
            retry_later(StatusCode::BAD_GATEWAY, "push service unavailable", retry_after)
        }
        Err(SendError::Internal) => retry_later(
            StatusCode::BAD_GATEWAY,
            "relay cannot authenticate to the push service",
            fcm::DEFAULT_RETRY_AFTER_SECS,
        ),
    }
}
