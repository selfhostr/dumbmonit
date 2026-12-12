//! Ressaisie du mot de passe avant un geste sensible (« step-up »).
//!
//! Une session volée, ou un poste resté ouvert, ne doit pas suffire à exporter
//! l'instance entière, créer un administrateur ou un jeton d'écriture, changer
//! la connexion unique ou accepter des agents non signés. Ces gestes exigent
//! que le compte ait prouvé son identité il y a moins de [`FRESH_SECS`] : par
//! la connexion elle-même, ou en ressaisissant son mot de passe dans l'en-tête
//! [`HEADER`] (UTF-8 encodé en base64). Un compte sans mot de passe local
//! confirme avec un code de son application TOTP ; à défaut, il se reconnecte.
//!
//! Le refus est un 403 avec le code `reauth_required` : l'interface ouvre la
//! boîte de confirmation et rejoue la requête avec l'en-tête. Une confirmation
//! réussie vaut pour les gestes suivants de la même session pendant
//! [`FRESH_SECS`]. Les essais passent par le compteur de tentatives de la
//! connexion, et un échec est inscrit au journal d'audit (`reauth.failed`).

use std::net::IpAddr;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::api::ApiError;
use crate::api::auth::{guard_attempt, limiter_keys, record_failure};
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{CurrentSession, CurrentSessionInfo, CurrentUser};
use crate::auth::users::User;
use crate::auth::{AuthError, AuthResult, AuthState, audit, password, session, totp};
use crate::state::AppState;

/// En-tête qui porte le mot de passe (ou le code) ressaisi, en base64.
pub const HEADER: &str = "x-dumbmonit-confirm";
/// Durée, en secondes, pendant laquelle une connexion ou une confirmation
/// vaut pour les gestes sensibles de la session.
pub const FRESH_SECS: i64 = 600;
/// Longueur maximale acceptée de l'en-tête : un mot de passe, pas un roman.
const HEADER_MAX: usize = 4096;

/// Extracteur : de quoi confirmer un geste sensible. Ne refuse rien par
/// lui-même ; le gestionnaire appelle [`StepUp::check`] seulement quand le
/// geste demandé l'exige (jeton `write`, rôle `admin`…).
pub struct StepUp {
    user: Option<User>,
    session: Option<String>,
    given: Option<String>,
    ip: Option<IpAddr>,
    auth: Option<AuthState>,
    /// Requête portée par une clé d'appareil (`dmd_…`) : jamais de geste
    /// sensible, quelle que soit la fraîcheur de l'appairage.
    device_key: bool,
}

/// Refus d'un geste sensible demandé par l'application mobile.
pub const DEVICE_KEY_REFUSED: &str = "This action needs a fresh sign-in to the web interface: the \
                                      mobile app cannot confirm it.";

impl<S: Send + Sync> FromRequestParts<S> for StepUp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ClientIp(ip) = ClientIp::from_request_parts(parts, state).await?;
        let given = parts
            .headers
            .get(HEADER)
            .and_then(|value| value.to_str().ok())
            .filter(|value| value.len() <= HEADER_MAX)
            .and_then(decode);
        Ok(Self {
            user: parts.extensions.get::<CurrentUser>().map(|current| current.0.clone()),
            session: parts.extensions.get::<CurrentSession>().map(|current| current.0.id().into()),
            given,
            ip,
            auth: parts.extensions.get::<AuthState>().cloned(),
            device_key: parts
                .extensions
                .get::<CurrentSessionInfo>()
                .is_some_and(|info| info.0.credential == session::Credential::DeviceKey),
        })
    }
}

/// Le secret ressaisi : base64 d'un texte UTF-8 non vide.
fn decode(raw: &str) -> Option<String> {
    let bytes = STANDARD.decode(raw.trim()).ok()?;
    String::from_utf8(bytes).ok().filter(|secret| !secret.is_empty())
}

impl StepUp {
    /// `Ok` quand le geste peut avoir lieu : secret ressaisi et juste, ou
    /// session qui a prouvé son identité il y a moins de [`FRESH_SECS`].
    pub async fn check(&self, state: &AppState) -> AuthResult<()> {
        let Some(user) = &self.user else {
            return Err(AuthError::Forbidden(
                "This action is only available to an account signed in to the web interface."
                    .into(),
            ));
        };
        // Une clé d'appareil ne vaut jamais confirmation : ni l'appairage
        // (qui ouvre la session), ni un mot de passe ressaisi depuis le
        // téléphone. Un téléphone volé et déverrouillé ne doit pas suffire.
        if self.device_key {
            return Err(AuthError::Forbidden(DEVICE_KEY_REFUSED.into()));
        }
        if let Some(given) = &self.given {
            let Some(auth) = &self.auth else {
                return Err(AuthError::Internal(anyhow::anyhow!("état d'authentification absent")));
            };
            verify(state, auth, user, self.ip, given).await?;
            if let Some(id) = &self.session {
                session::mark_reauthenticated(&state.pool, id).await?;
            }
            return Ok(());
        }
        if let Some(id) = &self.session
            && session::reauthenticated_within(&state.pool, id, FRESH_SECS).await?
        {
            return Ok(());
        }
        Err(AuthError::ReauthRequired(prompt(user).into()))
    }

    /// [`StepUp::check`], pour un gestionnaire qui répond en [`ApiError`].
    pub async fn check_api(&self, state: &AppState) -> Result<(), ApiError> {
        self.check(state).await.map_err(to_api)
    }
}

/// Ce que la boîte de confirmation demande, selon le compte.
fn prompt(user: &User) -> &'static str {
    if user.password_hash.is_some() {
        "Confirm with your password to continue."
    } else if user.totp_enabled {
        "Confirm with a code from your authenticator app to continue."
    } else {
        "Sign in again to confirm this action: your last sign-in is more than 10 minutes old."
    }
}

/// Vérifie le secret ressaisi, sous le compteur de tentatives.
async fn verify(
    state: &AppState,
    auth: &AuthState,
    user: &User,
    ip: Option<IpAddr>,
    given: &str,
) -> AuthResult<()> {
    let keys = limiter_keys(ip, Some(&user.username));
    guard_attempt(auth, &keys).await?;
    let totp_secret = user.totp_secret.as_deref().filter(|_| user.totp_enabled);
    let accepted = match (&user.password_hash, totp_secret) {
        (Some(stored), _) => password::verify(given.to_string(), stored.clone()).await?,
        (None, Some(encrypted)) => {
            let secret = state.cipher.decrypt(encrypted)?;
            // Comme à la connexion : un code déjà servi vaut un code faux.
            match totp::matching_step(&secret, given) {
                Some(step) => auth.totp_replay().lock().await.accept(user.id, step),
                None => false,
            }
        }
        (None, None) => return Err(AuthError::ReauthRequired(prompt(user).into())),
    };
    if !accepted {
        record_failure(state, auth, &keys, ip).await;
        audit::record(&state.pool, Some(&user.username), "reauth.failed", None, ip).await;
        let wrong = if user.password_hash.is_some() { "Wrong password." } else { "Wrong code." };
        return Err(AuthError::ReauthRequired(wrong.into()));
    }
    auth.limiter().lock().await.record_success(&keys);
    Ok(())
}

/// Redemande le mot de passe d'un compte local, sous le compteur de tentatives :
/// la variante où le mot de passe voyage dans le corps de la requête (bascule
/// de la base, redémarrage).
pub async fn confirm_password(
    state: &AppState,
    auth: &AuthState,
    user: &User,
    ip: Option<IpAddr>,
    given: String,
) -> AuthResult<()> {
    let Some(stored) = user.password_hash.clone() else {
        return Err(AuthError::Forbidden(
            "This action asks for your password: sign in with a local administrator account."
                .into(),
        ));
    };
    let keys = limiter_keys(ip, Some(&user.username));
    guard_attempt(auth, &keys).await?;
    if !password::verify(given, stored).await? {
        record_failure(state, auth, &keys, ip).await;
        return Err(AuthError::Unauthorized("Wrong password.".into()));
    }
    auth.limiter().lock().await.record_success(&keys);
    Ok(())
}

/// Traduit un refus d'authentification pour un gestionnaire en [`ApiError`].
pub fn to_api(error: AuthError) -> ApiError {
    match error {
        AuthError::ReauthRequired(message) => ApiError::ReauthRequired(message),
        AuthError::TooManyAttempts { message, .. } => ApiError::TooManyRequests(message),
        AuthError::Unauthorized(message) | AuthError::Forbidden(message) => {
            ApiError::Forbidden(message)
        }
        AuthError::Invalid(message) => ApiError::BadRequest(message),
        AuthError::Conflict(message) => ApiError::Conflict(message),
        AuthError::NotFound(message) => ApiError::NotFound(message),
        AuthError::TotpSetupRequired => {
            ApiError::Forbidden("Set up two-factor authentication first.".into())
        }
        AuthError::Internal(error) => ApiError::Internal(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_carries_any_utf8_secret() {
        let encoded = STANDARD.encode("mot de passe é ✓");
        assert_eq!(decode(&encoded).as_deref(), Some("mot de passe é ✓"));
        assert_eq!(decode(""), None);
        assert_eq!(decode("%%%"), None);
        assert_eq!(decode(&STANDARD.encode([0xff, 0xfe])), None);
    }
}
