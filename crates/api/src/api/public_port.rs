//! Routeur de l'écoute publique (`DUMBMONIT_PUBLIC_LISTEN`, 8444 par défaut).
//!
//! Même certificat et même TLS que le port de l'interface, mais une application
//! réduite à ce qu'on peut exposer sur Internet :
//!
//! - les pages de statut publiques, exactement comme sur le port de
//!   l'interface : `/s/<slug>` (et ses variantes) avec les ressources du build,
//!   `/api/public/...` (document, badges, flux RSS et iCal, abonnements),
//!   `/robots.txt` et `/sitemap.xml` ;
//! - l'API de l'application mobile, pour les seules requêtes qui portent une
//!   clé d'appareil (`Authorization: Bearer dmd_…`) : le serveur restreint déjà
//!   ce qu'une clé peut atteindre (`auth::device_key`) ;
//! - `POST /api/auth/mobile/complete`, qui échange le code d'appairage.
//!
//! Tout le reste répond le même `404`, au même corps : ni connexion, ni
//! interface d'administration, ni agents, ni jetons d'API. Aucun cookie de
//! session n'est lu : une requête qui en porte un est traitée comme anonyme.

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, body::Body};

use super::{ical, mobile, seo_files, spa, status_pages};
use crate::auth::AuthState;
use crate::state::AppState;

/// Le routeur de l'écoute publique.
pub(super) fn router(state: AppState, weather_hub: crate::weather::WeatherHub) -> Router {
    super::install();
    let auth_state = AuthState::from_env(&state.config);

    // Les routes protégées de l'interface, fermées à tout ce qui n'est pas une
    // clé d'appareil. Le garde passe avant celui de la session (`route_layer` :
    // le dernier ajouté passe en premier).
    let mobile_api =
        super::protected_routes(&state).route_layer(middleware::from_fn(device_key_only));

    let api = Router::new()
        // Pages de statut : document, badges, flux, abonnements.
        .merge(status_pages::public_routes())
        .merge(ical::page_routes())
        // Fin de l'appairage : le code à usage unique est l'autorisation.
        .merge(mobile::public_routes())
        .merge(mobile_api)
        .fallback(not_found);

    let router = Router::new()
        .nest("/api", api)
        .route("/robots.txt", get(seo_files::robots))
        .route("/sitemap.xml", get(seo_files::sitemap))
        .fallback(ui)
        // Le plus près des routes : aucun cookie de session n'y arrive.
        .layer(middleware::from_fn(without_session_cookie));
    super::with_layers(router, state, auth_state, weather_hub)
}

/// Le seul refus de ce port : même statut, même corps, quelle que soit la route.
async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Not found.").into_response()
}

/// Une route protégée n'existe, ici, que pour une clé d'appareil.
async fn device_key_only(request: Request, next: Next) -> Response {
    if crate::auth::device_key::extract(request.headers()).is_none() {
        return not_found().await;
    }
    next.run(request).await
}

/// Retire le cookie de session de la requête (les autres cookies, comme celui
/// d'accès à une page de statut protégée, restent).
async fn without_session_cookie(mut request: Request, next: Next) -> Response {
    let kept: Vec<String> = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .filter(|pair| pair.split_once('=').map(|(name, _)| name.trim()) != Some(cookie_name()))
        .map(str::to_string)
        .collect();
    request.headers_mut().remove(header::COOKIE);
    if !kept.is_empty()
        && let Ok(value) = HeaderValue::from_str(&kept.join("; "))
    {
        request.headers_mut().insert(header::COOKIE, value);
    }
    next.run(request).await
}

fn cookie_name() -> &'static str {
    crate::auth::cookie::NAME
}

/// Les fichiers de l'interface, seulement ceux qu'une page de statut a
/// besoin de charger ; tout le reste est le même `404`.
async fn ui(State(state): State<AppState>, request: Request<Body>) -> Response {
    let on_status_domain = request.extensions().get::<crate::status_host::StatusHost>().is_some();
    if serves_ui(request.uri().path(), on_status_domain) {
        return spa::serve(State(state), request).await;
    }
    not_found().await
}

/// Vrai pour une page de statut (`/s/<slug>`, ou la racine d'un domaine de
/// page) et pour les ressources du build.
fn serves_ui(path: &str, on_status_domain: bool) -> bool {
    // Aucun segment `.`/`..` ni double barre : le chemin est comparé tel quel.
    if path.split('/').skip(1).any(|segment| segment == "." || segment == "..")
        || path.contains("//")
    {
        return false;
    }
    if path == "/" {
        return on_status_domain;
    }
    if let Some(rest) = path.strip_prefix("/s/") {
        let (slug, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let valid = (2..=40).contains(&slug.len())
            && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        return valid && matches!(tail, "" | "embed" | "confirm" | "unsubscribe");
    }
    // Ressources du build (`/_app/…`, icônes, manifeste), hors pages HTML :
    // seulement ce qui existe, pour que l'absence réponde comme le reste.
    crate::status_host::is_build_asset(&path[1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_status_pages_and_the_build_are_served() {
        assert!(serves_ui("/s/acme", false));
        assert!(serves_ui("/s/acme/", false));
        assert!(serves_ui("/s/acme/embed", false));
        assert!(serves_ui("/s/acme/unsubscribe", false));
        assert!(!serves_ui("/s/acme/settings", false));
        assert!(!serves_ui("/s/A", false));
        assert!(!serves_ui("/s/../settings", false));
        assert!(!serves_ui("/", false));
        assert!(serves_ui("/", true));
        for admin in ["/login", "/setup", "/targets/3", "/settings", "/index.html", "/install.sh"] {
            assert!(!serves_ui(admin, false), "{admin}");
        }
    }
}
