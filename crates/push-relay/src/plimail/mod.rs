//! Routes compatibles avec le relais Plimail (`apps/push-relay`, TypeScript),
//! qu'elles remplacent : mêmes chemins, mêmes corps de requête et de réponse,
//! mêmes statuts, même jeton d'instance et même fichier SQLite.
//!
//! - `POST /register` `{platform, deviceToken, applicationServerKey, sandbox?}`
//!   → `201 {"endpoint": "<origine>/push/<token>", "token": "<token>"}` ;
//! - `DELETE /register/:token` `{deviceToken}` → `204` ;
//! - `POST /push/:token` : Web Push (VAPID + `X-Relay-Token`) → `201` ;
//! - `GET /health` → `{"ok":true}` (servie par `routes.rs`).
//!
//! Les erreurs sont `{"error": "<motif>"}`, avec les motifs de Plimail. Les
//! journaux ne portent que des empreintes de 12 caractères, jamais un jeton
//! d'appareil, d'adresse ou d'instance, ni une charge utile.

pub mod backoff;
pub mod instances;
pub mod store;
pub mod vapid;

#[cfg(test)]
mod tests;

use std::convert::Infallible;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, State};
use axum::http::header::{AUTHORIZATION, CONTENT_ENCODING, RETRY_AFTER};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use self::backoff::{Backoff, send_with_backoff};
use self::instances::{INSTANCE_TOKEN_HEADER, InstanceAuth};
use self::store::{PlimailPlatform, Store};
use crate::apps::App;
use crate::fcm::{Outgoing, PushSender, SendError};
use crate::limit::RateLimiter;
use crate::routes::client_key;
use crate::seal::Platform;

/// Plus gros chiffré accepté (`MAX_CIPHERTEXT` de Plimail) : une fois en
/// base64, il tient dans les 4096 octets de FCM et d'APNs.
pub const MAX_CIPHERTEXT: usize = 3000;
/// Taille maximale d'une demande `/register`.
const MAX_REGISTER_BODY: usize = 8192;
/// En-tête aes128gcm (sel 16, rs 4, idlen 1, clé P-256 de 65 octets) plus le
/// délimiteur et l'étiquette d'un enregistrement.
const MIN_AES128GCM: usize = 16 + 4 + 1 + 65 + 1 + 16;
/// TTL maximal transmis (28 jours).
const MAX_TTL_SECS: u64 = 28 * 86_400;
const URGENCIES: [&str; 4] = ["very-low", "low", "normal", "high"];

/// Quotas des routes Plimail, par minute (mêmes valeurs par défaut).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// `POST /register` et `DELETE`, par adresse de client.
    pub register_per_minute: u32,
    /// Envois par instance : une instance bavarde n'étouffe pas les autres.
    pub push_per_instance_per_minute: u32,
    /// Envois par adresse (`/push/<token>`).
    pub push_per_token_per_minute: u32,
    /// Envois par appareil, quelles que soient l'instance et l'adresse.
    pub push_per_device_per_minute: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            register_per_minute: 10,
            push_per_instance_per_minute: 600,
            push_per_token_per_minute: 60,
            push_per_device_per_minute: 120,
        }
    }
}

/// État des routes Plimail.
pub struct PlimailRelay {
    store: Store,
    /// Application servie (`plimail` par défaut) : ses services APNs et FCM.
    app: Arc<App>,
    instances: InstanceAuth,
    /// Origine publique du relais : base des adresses et `aud` VAPID attendu.
    audience: String,
    backoff: Backoff,
    register_limit: RateLimiter,
    instance_limit: RateLimiter,
    token_limit: RateLimiter,
    device_limit: RateLimiter,
    client_ip_header: Option<HeaderName>,
}

impl PlimailRelay {
    pub fn new(
        store: Store,
        app: Arc<App>,
        instances: InstanceAuth,
        audience: String,
        limits: Limits,
        client_ip_header: Option<HeaderName>,
    ) -> Self {
        Self {
            store,
            app,
            instances,
            audience,
            backoff: Backoff::default(),
            register_limit: RateLimiter::per_minute(limits.register_per_minute),
            instance_limit: RateLimiter::per_minute(limits.push_per_instance_per_minute),
            token_limit: RateLimiter::per_minute(limits.push_per_token_per_minute),
            device_limit: RateLimiter::per_minute(limits.push_per_device_per_minute),
            client_ip_header,
        }
    }

    /// Remplace les délais de nouvel essai (tests).
    pub fn with_backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    pub fn app_id(&self) -> &str {
        &self.app.id
    }

    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    fn sender(&self, platform: PlimailPlatform) -> Option<&Arc<dyn PushSender>> {
        self.app.sender(match platform {
            PlimailPlatform::Apns => Platform::Ios,
            PlimailPlatform::Fcm => Platform::Android,
        })
    }
}

pub fn router(relay: Arc<PlimailRelay>) -> Router {
    Router::new()
        .route("/register", post(register).layer(DefaultBodyLimit::max(MAX_REGISTER_BODY)))
        .route(
            "/register/{token}",
            delete(unregister).layer(DefaultBodyLimit::max(MAX_REGISTER_BODY)),
        )
        .route("/push/{token}", post(push).layer(DefaultBodyLimit::max(MAX_CIPHERTEXT)))
        .with_state(relay)
}

/// Clé de quota du client, comme pour les routes DumbMonit.
struct Client(String);

impl FromRequestParts<Arc<PlimailRelay>> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        relay: &Arc<PlimailRelay>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(client_key(parts, relay.client_ip_header.as_ref())))
    }
}

/// `{"error": "<motif>"}`, comme `c.json({ error }, status)`.
fn error(status: StatusCode, reason: impl Into<String>) -> Response {
    (status, axum::Json(json!({ "error": reason.into() }))).into_response()
}

/// Le corps, ou `None` s'il dépasse la limite de la route (413 avec le motif
/// de Plimail) ; un corps illisible est traité comme vide.
fn within_limit(body: Result<Bytes, BytesRejection>) -> Option<Bytes> {
    match body {
        Ok(body) => Some(body),
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => None,
        Err(_) => Some(Bytes::new()),
    }
}

/// Empreinte courte d'un secret pour les journaux : de quoi suivre un
/// appareil d'une ligne à l'autre, pas de quoi lui écrire.
pub fn log_id(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    hex::encode(digest)[..12].to_string()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).map(|value| value.to_str().unwrap_or("\u{fffd}"))
}

/// Jeton d'appareil plausible : 64 à 200 hexadécimaux pour APNs, 20 à 4096
/// caractères `A-Za-z0-9_:-.` pour FCM.
fn valid_device_token(platform: PlimailPlatform, token: &str) -> bool {
    match platform {
        PlimailPlatform::Apns => {
            (64..=200).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit())
        }
        PlimailPlatform::Fcm => {
            (20..=4096).contains(&token.len())
                && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:-.".contains(&b))
        }
    }
}

/// En-tête `Topic` : 1 à 32 caractères base64url (RFC 8030 §5.4).
fn valid_topic(topic: &str) -> bool {
    (1..=32).contains(&topic.len())
        && topic.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn json_field<'a>(body: &'a Option<Value>, name: &str) -> Option<&'a Value> {
    body.as_ref().and_then(|value| value.get(name))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// Ouverte aux applications, qui n'ont pas de jeton d'instance : une
/// inscription seule ne permet pas d'envoyer, seule une instance le peut.
async fn register(
    State(relay): State<Arc<PlimailRelay>>,
    Client(client): Client,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(body) = within_limit(body) else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
    };
    if relay.register_limit.check(&client).is_err() {
        return error(StatusCode::TOO_MANY_REQUESTS, "rate limited");
    }
    let body: Option<Value> = serde_json::from_slice(&body).ok();
    let platform = json_field(&body, "platform").and_then(Value::as_str);
    let Some(platform) = platform.and_then(PlimailPlatform::parse) else {
        return error(StatusCode::BAD_REQUEST, "platform must be apns or fcm");
    };
    if relay.sender(platform).is_none() {
        let reason = format!("{} is not enabled on this relay", platform.as_str());
        return error(StatusCode::BAD_REQUEST, reason);
    }
    let device_token = json_field(&body, "deviceToken").and_then(Value::as_str);
    let Some(device_token) = device_token.filter(|t| valid_device_token(platform, t)) else {
        return error(StatusCode::BAD_REQUEST, "invalid deviceToken");
    };
    let server_key = json_field(&body, "applicationServerKey").and_then(Value::as_str);
    let Some(server_key) = server_key.filter(|key| vapid::is_p256_public_key(key)) else {
        let reason = "applicationServerKey must be an uncompressed P-256 key, base64url";
        return error(StatusCode::BAD_REQUEST, reason);
    };
    let sandbox = json_field(&body, "sandbox") == Some(&Value::Bool(true));
    if sandbox && platform != PlimailPlatform::Apns {
        return error(StatusCode::BAD_REQUEST, "sandbox applies to apns only");
    }
    let registered =
        relay.store.register(platform, device_token, server_key, sandbox, now_ms()).await;
    let registration = match registered {
        Ok(registration) => registration,
        Err(failure) => {
            tracing::error!("registration not stored: {failure:#}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    let endpoint = format!("{}/push/{}", relay.audience, registration.token);
    let body = json!({ "endpoint": endpoint, "token": registration.token });
    (StatusCode::CREATED, axum::Json(body)).into_response()
}

/// Seul l'appareil peut se désinscrire : il le prouve avec son propre jeton,
/// que l'instance ne voit jamais.
async fn unregister(
    State(relay): State<Arc<PlimailRelay>>,
    Client(client): Client,
    Path(token): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(body) = within_limit(body) else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
    };
    if relay.register_limit.check(&client).is_err() {
        return error(StatusCode::TOO_MANY_REQUESTS, "rate limited");
    }
    let body: Option<Value> = serde_json::from_slice(&body).ok();
    let given = json_field(&body, "deviceToken").and_then(Value::as_str);
    let registration = match relay.store.get(&token).await {
        Ok(registration) => registration,
        Err(failure) => {
            tracing::error!("registration not read: {failure:#}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    let (Some(registration), Some(given)) = (registration, given) else {
        return error(StatusCode::NOT_FOUND, "not found");
    };
    let expected = registration.device_token.as_bytes();
    let same = given.len() == expected.len() && bool::from(given.as_bytes().ct_eq(expected));
    if !same {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    if let Err(failure) = relay.store.delete(&registration.token).await {
        tracing::error!("registration not deleted: {failure:#}");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn push(
    State(relay): State<Arc<PlimailRelay>>,
    Client(client): Client,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let too_large = format!("payload larger than {MAX_CIPHERTEXT} bytes");
    let Some(body) = within_limit(body) else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, too_large);
    };
    // D'abord, avant de chercher quoi que ce soit sur l'adresse : un
    // expéditeur inconnu n'apprend rien, pas même si elle existe. 401 ne fait
    // pas oublier l'abonnement à packages/push.
    let Some(instance) = relay.instances.check(header(&headers, INSTANCE_TOKEN_HEADER)) else {
        tracing::warn!(client = %client, "instance token refused");
        return error(StatusCode::UNAUTHORIZED, "instance token required");
    };

    // 404 et 410 font oublier l'abonnement à l'expéditeur : « adresse morte ».
    let registration = match relay.store.get(&token).await {
        Ok(Some(registration)) => registration,
        Ok(None) => return error(StatusCode::NOT_FOUND, "no such subscription"),
        Err(failure) => {
            tracing::error!("registration not read: {failure:#}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    let endpoint = log_id(&token);
    let device = log_id(&registration.device_token);
    let platform = registration.platform.as_str();

    let now_s = now_ms() / 1000;
    let authorization = header(&headers, AUTHORIZATION.as_str());
    let checked =
        vapid::check_vapid(authorization, &registration.server_key, &relay.audience, now_s);
    if let Err(reason) = checked {
        tracing::warn!(%instance, %endpoint, %device, platform, reason, "vapid refused");
        let status = if reason.starts_with("key differs") {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::UNAUTHORIZED
        };
        return error(status, reason);
    }
    // Dans cet ordre, et pas plus loin que le premier quota épuisé.
    let device_key = format!("{platform}:{}", registration.device_token);
    if relay.token_limit.check(&token).is_err()
        || relay.device_limit.check(&device_key).is_err()
        || relay.instance_limit.check(&instance).is_err()
    {
        tracing::warn!(%instance, %endpoint, %device, platform, "push rate limited");
        let mut response = error(StatusCode::TOO_MANY_REQUESTS, "rate limited");
        response.headers_mut().insert(RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }

    let ttl = header(&headers, "ttl")
        .filter(|ttl| (1..=10).contains(&ttl.len()) && ttl.bytes().all(|b| b.is_ascii_digit()));
    let Some(ttl) = ttl.and_then(|ttl| ttl.parse::<u64>().ok()) else {
        return error(StatusCode::BAD_REQUEST, "TTL header required");
    };
    let ttl_secs = ttl.min(MAX_TTL_SECS);
    let encoding = header(&headers, CONTENT_ENCODING.as_str()).map(str::to_ascii_lowercase);
    if encoding.as_deref() != Some("aes128gcm") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Content-Encoding must be aes128gcm");
    }
    let urgency = header(&headers, "urgency").unwrap_or("normal").to_ascii_lowercase();
    if !URGENCIES.contains(&urgency.as_str()) {
        return error(StatusCode::BAD_REQUEST, "invalid Urgency");
    }
    let topic = header(&headers, "topic");
    if topic.is_some_and(|topic| !valid_topic(topic)) {
        return error(StatusCode::BAD_REQUEST, "invalid Topic");
    }

    if body.len() > MAX_CIPHERTEXT {
        return error(StatusCode::PAYLOAD_TOO_LARGE, too_large);
    }
    if body.len() < MIN_AES128GCM || body[20] != 65 {
        return error(StatusCode::BAD_REQUEST, "body is not an aes128gcm message");
    }

    let Some(sender) = relay.sender(registration.platform) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{platform} is not enabled on this relay"),
        );
    };
    let message = Outgoing {
        token: &registration.device_token,
        body: &body,
        urgency: &urgency,
        ttl_secs,
        topic,
        sandbox: Some(registration.sandbox),
    };
    let outcome = send_with_backoff(&**sender, &message, &relay.backoff).await;
    let failure = match outcome.result {
        Ok(()) => return StatusCode::CREATED.into_response(),
        Err(failure) => failure,
    };
    if failure == SendError::Gone {
        if let Err(problem) = relay.store.delete(&token).await {
            tracing::error!("registration not deleted: {problem:#}");
        }
        tracing::info!(
            %instance, %endpoint, %device, platform,
            "device gone, registration deleted"
        );
        return error(StatusCode::GONE, "subscription expired");
    }
    let attempts = outcome.attempts;
    tracing::error!(
        %instance, %endpoint, %device, platform, ?failure, attempts,
        "provider refused"
    );
    if let SendError::Unavailable { throttled: true, retry_after } = failure {
        let mut response = error(StatusCode::TOO_MANY_REQUESTS, "push provider throttled");
        let seconds = retry_after.unwrap_or(60);
        response.headers_mut().insert(RETRY_AFTER, HeaderValue::from(seconds));
        return response;
    }
    error(StatusCode::BAD_GATEWAY, "push provider failed")
}
