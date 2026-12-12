//! Clé d'appareil de l'application mobile (`Authorization: Bearer dmd_…`).
//!
//! L'appairage (`api::mobile`) ouvre une session `mobile` dont la preuve est
//! une clé plutôt qu'un cookie : `dmd_<identifiant>.<secret>`, la même paire
//! qu'un cookie de session, dont la base ne garde que l'empreinte SHA-256
//! (`auth_sessions.token_hash`, colonne `credential = 'device_key'`). Le
//! téléphone la range dans son coffre-fort (Keystore, Keychain) et la
//! présente à chaque appel, sans cookie.
//!
//! Règles, appliquées par `middleware::require_session` :
//!
//! - acceptée seulement pour une session `mobile` ouverte en mode clé, et
//!   seulement sans cookie de session dans la même requête : une requête ne
//!   porte qu'une identité ;
//! - elle donne les droits du compte, sauf la gestion des comptes, des
//!   sessions et des jetons ([`is_denied`]), qui reste réservée au navigateur ;
//! - sa session glisse tant qu'elle sert (`session::sliding_days`) et se
//!   ferme après le délai sans usage ;
//! - au plus [`RATE_LIMIT_PER_MINUTE`] appels par minute et par clé ;
//! - jamais écrite dans les journaux : `SessionToken` masque son secret dans
//!   `Debug`, et rien ici ne trace l'en-tête.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::auth::session::DEVICE_KEY_PREFIX;
use crate::auth::token::RateStatus;

/// Plafond d'appels par clé et par minute. L'application rafraîchit plusieurs
/// vues à la fois ; au-delà, c'est une boucle ou une clé volée.
pub const RATE_LIMIT_PER_MINUTE: u32 = 300;

/// Fenêtre du plafond d'appels.
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// Routes `/auth/**` qu'une clé d'appareil peut appeler : son compte, ses
/// sessions (en lecture), ses notifications personnelles, sa propre
/// déconnexion et ses notifications natives. Tout le reste de `/auth` —
/// mot de passe, second facteur, clés d'accès, fermeture d'autres sessions,
/// nouveaux codes d'appairage, journal d'audit, SSO — reste au navigateur.
const AUTH_ALLOWED: &[(&str, &str)] = &[
    ("GET", "/auth/me"),
    ("GET", "/auth/sessions"),
    ("GET", "/auth/notifications"),
    ("PUT", "/auth/notifications"),
    ("POST", "/auth/notifications/test"),
    ("DELETE", "/auth/mobile/session"),
    ("GET", "/auth/mobile/push"),
    ("POST", "/auth/mobile/push"),
    ("DELETE", "/auth/mobile/push"),
];

/// Préfixes fermés à une clé d'appareil, quelle que soit la méthode : la
/// gestion des comptes, des rôles et des jetons (API, Telegraf, agents).
const DENIED: &[&str] =
    &["/users", "/roles", "/tokens", "/telegraf/tokens", "/agent/tokens", "/agent/ad-kit"];

/// Préfixes lisibles mais pas modifiables avec une clé d'appareil : qui
/// appartient à quelle équipe ou à quel client, c'est encore gérer des comptes.
const READ_ONLY: &[&str] = &["/teams", "/clients"];

pub const DENIED_MESSAGE: &str = "The mobile app cannot manage accounts, sessions, two-factor \
                                  authentication or tokens: sign in to the web interface for \
                                  that.";

/// Extrait une clé d'appareil d'un en-tête `Authorization: Bearer dmd_…`.
/// Strict sur le schéma, comme pour les jetons d'API.
pub fn extract(headers: &HeaderMap) -> Option<&str> {
    let header = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, value) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let key = value.trim();
    key.starts_with(DEVICE_KEY_PREFIX).then_some(key)
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// Vrai si la route est fermée à une clé d'appareil.
pub fn is_denied(method: &Method, path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    let path = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    if under(path, "/auth") {
        let method = if *method == Method::HEAD { "GET" } else { method.as_str() };
        return !AUTH_ALLOWED.iter().any(|(m, p)| *m == method && *p == path);
    }
    if DENIED.iter().any(|prefix| under(path, prefix)) {
        return true;
    }
    let read = matches!(*method, Method::GET | Method::HEAD);
    !read && READ_ONLY.iter().any(|prefix| under(path, prefix))
}

/// Compteur à fenêtre fixe, par session, en mémoire — comme celui des jetons
/// d'API (`token::TokenRateLimiter`), avec son propre plafond.
#[derive(Default)]
pub struct Limiter {
    windows: HashMap<String, (Instant, u32)>,
}

impl Limiter {
    /// Compte un appel. En cas de refus, renvoie les secondes à attendre.
    pub fn check(&mut self, session_id: &str, now: Instant) -> Result<RateStatus, u64> {
        if self.windows.len() > 1_024 {
            self.windows.retain(|_, (start, _)| now.duration_since(*start) < RATE_WINDOW);
        }
        let entry = self.windows.entry(session_id.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= RATE_WINDOW {
            *entry = (now, 0);
        }
        let reset = RATE_WINDOW.saturating_sub(now.duration_since(entry.0)).as_secs() + 1;
        if entry.1 >= RATE_LIMIT_PER_MINUTE {
            return Err(reset);
        }
        entry.1 += 1;
        Ok(RateStatus {
            limit: RATE_LIMIT_PER_MINUTE,
            remaining: RATE_LIMIT_PER_MINUTE - entry.1,
            reset_secs: reset,
        })
    }
}

static LIMITER: LazyLock<Mutex<Limiter>> = LazyLock::new(|| Mutex::new(Limiter::default()));

/// Compte un appel de la session, au compteur partagé du processus.
pub fn count(session_id: &str) -> Result<RateStatus, u64> {
    LIMITER.lock().unwrap_or_else(|e| e.into_inner()).check(session_id, Instant::now())
}

/// Réponse 429 d'une clé qui boucle, avec `Retry-After` et `RateLimit-*`.
pub fn too_many_requests(retry_after: u64) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": format!(
                "Rate limit reached ({RATE_LIMIT_PER_MINUTE} calls per minute per device). \
                 Retry in {retry_after} s."
            )
        })),
    )
        .into_response();
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
    RateStatus { limit: RATE_LIMIT_PER_MINUTE, remaining: 0, reset_secs: retry_after }
        .apply(headers);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bearer_with_the_device_prefix_is_a_device_key() {
        let mut headers = HeaderMap::new();
        assert_eq!(extract(&headers), None);
        headers.insert(header::AUTHORIZATION, "Bearer dmd_ab.cd".parse().unwrap());
        assert_eq!(extract(&headers), Some("dmd_ab.cd"));
        headers.insert(header::AUTHORIZATION, "bearer  dmd_ab.cd ".parse().unwrap());
        assert_eq!(extract(&headers), Some("dmd_ab.cd"));
        headers.insert(header::AUTHORIZATION, "Bearer dmt_abc".parse().unwrap());
        assert_eq!(extract(&headers), None, "a token is not a device key");
        headers.insert(header::AUTHORIZATION, "Basic dmd_ab.cd".parse().unwrap());
        assert_eq!(extract(&headers), None);
    }

    #[test]
    fn a_device_key_keeps_the_account_rights_but_not_account_management() {
        let denied = |m: Method, p: &str| assert!(is_denied(&m, p), "{m} {p}");
        let allowed = |m: Method, p: &str| assert!(!is_denied(&m, p), "{m} {p}");
        allowed(Method::GET, "/api/auth/me");
        allowed(Method::GET, "/auth/sessions");
        allowed(Method::DELETE, "/api/auth/mobile/session");
        allowed(Method::POST, "/api/auth/mobile/push");
        allowed(Method::PUT, "/auth/notifications");
        allowed(Method::GET, "/api/targets");
        allowed(Method::POST, "/api/alerts/abc/ack");
        allowed(Method::POST, "/api/alerts/silences");
        allowed(Method::GET, "/api/teams");
        allowed(Method::GET, "/api/clients");
        allowed(Method::POST, "/api/webpush/subscriptions");

        denied(Method::POST, "/api/auth/password");
        denied(Method::POST, "/api/auth/logout");
        denied(Method::POST, "/api/auth/mobile/pairing");
        denied(Method::DELETE, "/api/auth/sessions/0123abcd");
        denied(Method::POST, "/api/auth/sessions/revoke-others");
        denied(Method::POST, "/api/auth/totp/enroll");
        denied(Method::GET, "/api/auth/audit");
        denied(Method::POST, "/api/auth/passkeys/register/begin");
        denied(Method::GET, "/api/users");
        denied(Method::DELETE, "/api/users/3");
        denied(Method::GET, "/api/tokens");
        denied(Method::POST, "/api/tokens");
        denied(Method::POST, "/api/agent/tokens");
        denied(Method::POST, "/api/telegraf/tokens");
        denied(Method::PUT, "/api/roles/2");
        denied(Method::POST, "/api/teams");
        denied(Method::PUT, "/api/clients/4");
        assert!(!is_denied(&Method::GET, "/api/tokensmith"), "a prefix, not a substring");
    }

    #[test]
    fn the_rate_limit_is_per_key_and_resets_with_the_window() {
        let mut limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..RATE_LIMIT_PER_MINUTE {
            assert!(limiter.check("a", now).is_ok());
        }
        let wait = limiter.check("a", now).expect_err("refused");
        assert!(wait > 0 && wait <= 61, "{wait}");
        assert!(limiter.check("b", now).is_ok(), "another key is not penalised");
        assert!(limiter.check("a", now + RATE_WINDOW + Duration::from_secs(1)).is_ok());
    }
}
