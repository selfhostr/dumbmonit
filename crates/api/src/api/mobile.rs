//! Appairage et session de l'application mobile.
//!
//! - `POST /api/auth/mobile/pairing` (session) : le lien du QR qu'affiche
//!   Réglages → Application mobile, avec un code à usage unique de deux
//!   minutes (voir `auth::mobile_pairing`).
//! - `POST /api/auth/mobile/complete` (publique) : l'application échange le
//!   code contre une session `mobile` du même compte. Avec `"mode": "token"`,
//!   elle reçoit une clé d'appareil (`dmd_…`, voir `auth::device_key`) qu'elle
//!   présentera dans `Authorization: Bearer` ; sans, l'ancienne application
//!   reçoit un cookie, comme à la connexion. La session glisse comme celle
//!   d'un écran mural (`session::sliding_days`), figure dans « mes sessions »
//!   sous le nom de l'appareil, et se révoque comme les autres.
//! - `DELETE /api/auth/mobile/session` : l'application se déconnecte, c'est-à-
//!   dire révoque sa propre clé (et ses notifications natives avec elle).
//! - `GET`, `POST`, `DELETE /api/auth/mobile/push` : l'abonnement Web Push
//!   natif de l'application, lié à sa session (`webpush::store::upsert_native`).
//!
//! Un code faux ou périmé compte comme une tentative de l'adresse
//! (`auth::rate_limit`) et reçoit toujours la même réponse.

use std::time::Instant;

use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::auth::{UserView, guard_attempt};
use super::pin_probe;
use super::step_up::to_api;
use super::webpush::{MAX_DEVICES_PER_USER, decode_field};
use super::{ApiError, ApiResult};
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{
    Authenticated, CurrentSession, CurrentSessionInfo, require_same_origin,
};
use crate::auth::mobile_pairing::{self, CODE_TTL};
use crate::auth::rate_limit::Key;
use crate::auth::session::{self, Credential, SignIn, UserAgent, Via};
use crate::auth::users;
use crate::auth::{AuthError, AuthResult, AuthState, audit, cookie};
use crate::notify::webpush::{endpoint, store};
use crate::state::AppState;

/// Réponse unique à tout code qui n'ouvre rien : inconnu, déjà servi, périmé,
/// ou compte désactivé depuis.
const CODE_INVALID: &str = "This pairing code is not valid any more: codes last two minutes and \
                            work once. Generate a new code in Settings → Mobile app.";

/// Réponse des routes réservées à la session de l'application mobile.
const MOBILE_ONLY: &str = "This route belongs to the session of the paired mobile app.";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/mobile/pairing", post(pairing))
        .route("/auth/mobile/session", delete(sign_out))
        .route("/auth/mobile/push", get(get_push).post(register_push).delete(remove_push))
}

pub fn public_routes() -> Router<AppState> {
    Router::new().route("/auth/mobile/complete", post(complete))
}

/// Seau des essais de codes d'une adresse, à part de celui de la connexion.
fn pair_keys(ip: Option<std::net::IpAddr>) -> Vec<Key> {
    vec![Key::User("\u{0}pair".to_string(), ip)]
}

#[derive(Debug, Deserialize)]
pub struct PairingPayload {
    /// Adresse du serveur telle que le navigateur la voit (origine et chemin
    /// de base) : c'est elle que le téléphone joindra.
    #[serde(default)]
    base_url: String,
}

/// Ce que la section des réglages affiche.
#[derive(Serialize)]
pub struct PairingView {
    /// `dumbmonit://pair?u=…&c=…&p=…`, à montrer en QR ou à copier.
    link: String,
    /// Secondes de validité du code.
    expires_in: u64,
    /// L'adresse que contient le lien : celle de `DUMBMONIT_PUBLIC_LISTEN_URL`
    /// quand elle est réglée, sinon celle que le navigateur a transmise.
    address: String,
    /// L'adresse vient du réglage du serveur, pas du navigateur.
    configured: bool,
}

/// `POST /api/auth/mobile/pairing` — un code d'appairage pour le compte
/// connecté. En demander un autre annule le précédent.
pub async fn pairing(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    Authenticated(user): Authenticated,
    headers: HeaderMap,
    Json(payload): Json<PairingPayload>,
) -> AuthResult<Json<PairingView>> {
    // L'adresse de l'écoute publique, si l'administrateur l'a déclarée (un
    // mandataire ou une redirection de port) ; sinon celle du navigateur.
    let configured = state.config.public_listen_url.as_deref();
    let base_url = mobile_pairing::normalize_base_url(configured.unwrap_or(&payload.base_url))
        .map_err(|reason| AuthError::Invalid(reason.into()))?;
    // En clair (derrière un mandataire qui termine TLS ailleurs, ou une
    // adresse `http://` du réseau local), pas de certificat à épingler.
    let pin = if !base_url.starts_with("https://") {
        None
    } else if configured.is_some() {
        configured_pin(&state, &base_url).await
    } else {
        certificate_pin(&state, &base_url, &headers).await
    };
    let code = auth.pairings().lock().await.issue(user.id, Instant::now());
    let link = mobile_pairing::link(&base_url, &code, pin.as_deref());
    Ok(Json(PairingView {
        link,
        expires_in: CODE_TTL.as_secs(),
        address: base_url,
        configured: configured.is_some(),
    }))
}

/// Épingle du certificat autosigné de DumbMonit, s'il en sert un.
fn own_pin(state: &AppState) -> Option<String> {
    state
        .web_tls()
        .summary()
        .filter(|summary| summary.source == crate::web_tls::Source::SelfSigned)
        .and_then(|summary| summary.public_key_pin)
}

/// Épingle pour l'adresse déclarée par l'administrateur (`DUMBMONIT_PUBLIC_LISTEN_URL`),
/// sondée telle quelle : elle vient de la configuration, pas d'une requête.
/// Un mandataire au certificat de confiance : aucune épingle, l'application se
/// fie aux autorités du système. Adresse injoignable d'ici : l'épingle propre
/// seulement si elle mène droit à l'écoute publique (redirection de port), jamais
/// derrière un mandataire dont on ignore le certificat.
async fn configured_pin(state: &AppState, base_url: &str) -> Option<String> {
    let own = own_pin(state);
    let target = pin_probe::base_authority(base_url);
    let seen = match &target {
        Some((host, port)) => pin_probe::probe(host, *port).await,
        None => None,
    };
    match (seen, target) {
        (None, Some((_, port))) => {
            let direct = state.config.public_listen.map(|listen| listen.port()) == Some(port);
            own.filter(|_| direct)
        }
        (seen, _) => pin_probe::decide(seen.as_ref(), own).0,
    }
}

/// Épingle que l'application doit exiger à cette adresse : celle du
/// certificat autosigné de DumbMonit quand c'est lui qui répond, celle d'un
/// mandataire inverse autosigné quand il s'intercale, aucune quand le
/// certificat présenté est de confiance (l'application le vérifie alors par
/// les autorités du système). Même sondage que la commande d'installation des
/// agents (`pin_probe`), borné à l'adresse que la requête a visée.
async fn certificate_pin(state: &AppState, base_url: &str, headers: &HeaderMap) -> Option<String> {
    let own = own_pin(state);
    let seen = match pin_probe::probe_target(base_url, headers) {
        Some((host, port)) => pin_probe::probe(&host, port).await,
        None => None,
    };
    pin_probe::decide(seen.as_ref(), own).0
}

#[derive(Deserialize)]
pub struct CompletePayload {
    #[serde(default)]
    code: String,
    /// Nom de l'appareil (« Pixel 8 »), affiché dans « mes sessions ».
    #[serde(default)]
    device_name: Option<String>,
    /// `token` : clé d'appareil dans la réponse ; absent ou `cookie` : cookie.
    #[serde(default)]
    mode: Option<String>,
}

impl std::fmt::Debug for CompletePayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CompletePayload {{ code: <redacted>, device_name: {:?}, mode: {:?} }}",
            self.device_name, self.mode
        )
    }
}

/// Réponse de l'appairage en mode clé. `token` n'est montré qu'ici.
#[derive(Serialize)]
pub struct DeviceKeyView {
    /// `dmd_…` : à ranger dans le coffre-fort du téléphone, à présenter dans
    /// `Authorization: Bearer`.
    token: String,
    /// Identifiant de la session, tel que « mes sessions » le liste.
    session_id: String,
    /// Identifiant stable du serveur ([`crate::server_id`]), le même que
    /// celui des notifications.
    server_id: String,
    /// Jours sans usage au bout desquels la clé expire ; chaque usage les
    /// fait repartir.
    idle_days: i64,
    user: UserView,
}

/// `POST /api/auth/mobile/complete` — publique : consomme le code et ouvre la
/// session de l'application.
pub async fn complete(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    ClientIp(ip): ClientIp,
    UserAgent(user_agent): UserAgent,
    headers: HeaderMap,
    Json(payload): Json<CompletePayload>,
) -> AuthResult<Response> {
    let credential = match payload.mode.as_deref().map(str::trim) {
        Some("token") => Credential::DeviceKey,
        None | Some("") | Some("cookie") => Credential::Cookie,
        Some(_) => {
            return Err(AuthError::Invalid("\"mode\" must be \"token\" or \"cookie\".".into()));
        }
    };
    // Le cookie posé par l'ancienne application exige la preuve d'origine,
    // comme toute écriture qui pose un cookie. La clé d'appareil, elle, ne
    // part que dans le corps de la réponse : pas de CSRF possible.
    if credential == Credential::Cookie {
        require_same_origin(&headers)?;
    }
    let keys = pair_keys(ip);
    guard_attempt(&auth, &keys).await?;

    let redeemed = auth.pairings().lock().await.redeem(&payload.code, Instant::now());
    let user = match redeemed {
        Some(id) => users::get(&state.pool, id).await?,
        None => None,
    };
    // Un écran mural n'a pas accès aux réglages : il ne peut pas avoir demandé
    // de code, et un rôle changé entre-temps ne l'y autorise pas davantage.
    let user = user.filter(|user| !user.disabled && !user.role.is_wall());
    let Some(user) = user else {
        auth.limiter().lock().await.record_failure(&keys, Instant::now());
        audit::record(&state.pool, None, "mobile.pair_failed", None, ip).await;
        return Err(AuthError::NotFound(CODE_INVALID.into()));
    };

    let device = payload.device_name.as_deref().unwrap_or_default();
    let origin = SignIn { via: Via::Mobile, ip, user_agent: user_agent.as_deref() };
    let token = session::create_mobile(&state.pool, user.id, &origin, device, credential).await?;
    users::touch_login(&state.pool, user.id).await?;
    let label = session::device_label(device);
    audit::record(&state.pool, Some(&user.username), "mobile.paired", label.as_deref(), ip).await;
    tracing::info!(user = %user.username, "mobile app paired");

    if credential == Credential::Cookie {
        let cookie = cookie::set_for_days(&token, session::mobile_lifetime_days());
        return Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response());
    }
    let view = DeviceKeyView {
        token: token.device_key(),
        session_id: token.id().to_string(),
        server_id: crate::server_id::get_or_create(&state.pool).await?,
        idle_days: session::mobile_lifetime_days(),
        user: user.into(),
    };
    // La clé ne doit rester dans aucun cache intermédiaire.
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(view)).into_response())
}

/// La session mobile de la requête : sa partie publique et ce que la base en
/// dit. Refusée pour toute autre session.
fn mobile_session(
    current: Option<Extension<CurrentSession>>,
    info: Option<Extension<CurrentSessionInfo>>,
) -> Result<(session::SessionToken, session::Verified), AuthError> {
    let (Some(Extension(CurrentSession(token))), Some(Extension(CurrentSessionInfo(info)))) =
        (current, info)
    else {
        return Err(AuthError::Unauthorized("Authentication required.".into()));
    };
    if info.via != Some(Via::Mobile) {
        return Err(AuthError::Forbidden(MOBILE_ONLY.into()));
    }
    Ok((token, info))
}

/// `DELETE /api/auth/mobile/session` — l'application se déconnecte : sa clé
/// (ou son cookie) cesse de valoir, et ses notifications natives partent avec
/// la session.
pub async fn sign_out(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Authenticated(user): Authenticated,
    current: Option<Extension<CurrentSession>>,
    info: Option<Extension<CurrentSessionInfo>>,
) -> AuthResult<Response> {
    let (token, info) = mobile_session(current, info)?;
    session::delete(&state.pool, token.id()).await?;
    audit::record(&state.pool, Some(&user.username), "mobile.signed_out", None, ip).await;
    if info.credential == Credential::Cookie {
        let clear = [(header::SET_COOKIE, cookie::clear())];
        return Ok((StatusCode::NO_CONTENT, clear).into_response());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Abonnement natif tel que l'application l'envoie : l'adresse de son relais
/// de notifications et les clés Web Push du téléphone.
#[derive(Debug, Deserialize)]
pub struct NativePushPayload {
    /// `ios` ou `android`.
    pub platform: String,
    /// Adresse HTTPS du relais de l'application (APNs, FCM derrière lui), qui
    /// reçoit les messages Web Push chiffrés pour ce téléphone.
    pub relay_endpoint: String,
    /// Clé publique ECDH P-256 du téléphone, base64url (65 octets).
    pub p256dh: String,
    /// Secret d'authentification Web Push, base64url (16 octets).
    pub auth: String,
}

/// `GET /api/auth/mobile/push` — l'abonnement natif de cette session.
pub async fn get_push(
    State(state): State<AppState>,
    current: Option<Extension<CurrentSession>>,
    info: Option<Extension<CurrentSessionInfo>>,
) -> ApiResult<Json<store::Device>> {
    let (token, _) = mobile_session(current, info).map_err(to_api)?;
    match store::for_session(&state.pool, token.id()).await? {
        Some(device) => Ok(Json(device)),
        None => Err(ApiError::NotFound("This device has no push registration.".into())),
    }
}

/// `POST /api/auth/mobile/push` — enregistre (ou remplace) l'abonnement
/// natif de cette session.
pub async fn register_push(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    current: Option<Extension<CurrentSession>>,
    info: Option<Extension<CurrentSessionInfo>>,
    Json(payload): Json<NativePushPayload>,
) -> ApiResult<(StatusCode, Json<store::Device>)> {
    let (token, _) = mobile_session(current, info).map_err(to_api)?;
    let platform = payload.platform.trim().to_ascii_lowercase();
    if !store::PLATFORMS.contains(&platform.as_str()) {
        return Err(ApiError::BadRequest("\"platform\" must be \"ios\" or \"android\".".into()));
    }
    let endpoint = payload.relay_endpoint.trim();
    let url = endpoint::validate(endpoint)
        .map_err(|reason| ApiError::BadRequest(format!("\"relay_endpoint\": {reason}")))?;
    endpoint::vet_resolution(&url)
        .await
        .map_err(|reason| ApiError::BadRequest(format!("\"relay_endpoint\": {reason}")))?;
    let p256dh = decode_field(&payload.p256dh, "p256dh", 65)?;
    if web_push_native::p256::PublicKey::from_sec1_bytes(&p256dh).is_err() {
        return Err(ApiError::BadRequest("\"p256dh\" is not a P-256 public key.".into()));
    }
    let auth = decode_field(&payload.auth, "auth", 16)?;

    // La session remplace son propre abonnement : seul un nouvel appareil
    // compte contre le plafond du compte.
    let replaces = store::for_session(&state.pool, token.id()).await?.is_some()
        || store::owns_endpoint(&state.pool, user.id, endpoint).await?;
    if !replaces && store::count_for_user(&state.pool, user.id).await? >= MAX_DEVICES_PER_USER {
        return Err(ApiError::Conflict(format!(
            "An account can register at most {MAX_DEVICES_PER_USER} devices for push \
             notifications. Remove one you no longer use first."
        )));
    }

    let system = if platform == "ios" { "iPhone app" } else { "Android app" };
    let device = match session::device_name_of(&state.pool, token.id()).await? {
        Some(name) => format!("{name} ({system})"),
        None => system.to_string(),
    };
    let saved = store::upsert_native(
        &state.pool,
        &state.cipher,
        user.id,
        token.id(),
        &platform,
        endpoint,
        &p256dh,
        &auth,
        &device,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(saved)))
}

/// `DELETE /api/auth/mobile/push` — coupe les notifications natives de cette
/// session, sans la fermer.
pub async fn remove_push(
    State(state): State<AppState>,
    current: Option<Extension<CurrentSession>>,
    info: Option<Extension<CurrentSessionInfo>>,
) -> ApiResult<StatusCode> {
    let (token, _) = mobile_session(current, info).map_err(to_api)?;
    if store::delete_for_session(&state.pool, token.id()).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound("This device has no push registration.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_the_code() {
        let payload = CompletePayload {
            code: "c0de-secret".into(),
            device_name: Some("Pixel 8".into()),
            mode: Some("token".into()),
        };
        let rendered = format!("{payload:?}");
        assert!(!rendered.contains("c0de-secret"), "{rendered}");
        assert!(rendered.contains("Pixel 8"), "{rendered}");
    }

    #[test]
    fn pairing_attempts_have_their_own_bucket_per_address() {
        let ip: std::net::IpAddr = "192.168.1.20".parse().unwrap();
        let keys = pair_keys(Some(ip));
        assert!(!keys.contains(&Key::Ip(ip)), "never the sign-in bucket of the address");
        assert_ne!(pair_keys(Some(ip)), pair_keys(Some("192.168.1.21".parse().unwrap())));
    }
}
