//! Base de données (Réglages → Base de données) : moteur en service, conseil,
//! essai d'une base PostgreSQL, bascule programmée et redémarrage.
//!
//! * `GET /settings/database` — l'état ; l'URL PostgreSQL n'est jamais rendue.
//! * `POST /settings/database/test` — essaie une base PostgreSQL, sans rien y
//!   écrire.
//! * `POST /settings/database/switch` — programme la bascule (mot de passe
//!   redemandé), faite au prochain démarrage ([`crate::db::switch`]) ;
//!   `DELETE` l'annule.
//! * `POST /settings/database/restart` — arrêt propre (mot de passe
//!   redemandé), relancé par la politique de redémarrage du conteneur.
//!
//! Tout est réservé à une session d'administrateur (jamais un jeton d'API).
//! Posée, `DUMBMONIT_DATABASE_URL` décide seule : la bascule est refusée.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::auth::{guard_attempt, limiter_keys};
use crate::api::{ApiError, ApiResult};
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminUser;
use crate::auth::users::User;
use crate::auth::{AuthError, AuthResult, AuthState, audit, password};
use crate::db::copy::{self, Probe};
use crate::db::postgres;
use crate::db::switch::{self, Engine, LastSwitch, PendingState, advice};
use crate::state::AppState;

/// Délai entre la réponse 202 et l'arrêt : de quoi la laisser partir.
const RESTART_DELAY: Duration = Duration::from_millis(500);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/database", get(status))
        .route("/settings/database/test", post(try_database))
        .route("/settings/database/switch", post(schedule).delete(cancel))
        .route("/settings/database/restart", post(restart))
}

/// Réponse de `GET /settings/database` (et des gestes qui la modifient).
#[derive(Debug, Serialize)]
struct DatabaseStatus {
    engine: Engine,
    managed_by_env: bool,
    sqlite_size_bytes: Option<u64>,
    monitors: u64,
    recommendation: advice::Recommendation,
    pending: Option<PendingView>,
    last_switch: Option<LastSwitch>,
}

/// Bascule demandée, sans l'URL chiffrée.
#[derive(Debug, Serialize)]
struct PendingView {
    to: Engine,
    state: PendingState,
    error: Option<String>,
    requested_at: String,
}

#[derive(Deserialize)]
struct TestBody {
    url: String,
}

impl std::fmt::Debug for TestBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TestBody { url: <redacted> }")
    }
}

#[derive(Deserialize)]
struct SwitchBody {
    to: Engine,
    #[serde(default)]
    url: Option<String>,
    password: String,
}

impl std::fmt::Debug for SwitchBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SwitchBody {{ to: {:?}, url: <redacted>, password: <redacted> }}", self.to)
    }
}

#[derive(Deserialize)]
struct RestartBody {
    password: String,
}

impl std::fmt::Debug for RestartBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RestartBody { password: <redacted> }")
    }
}

async fn status(_: AdminUser, State(state): State<AppState>) -> ApiResult<Json<DatabaseStatus>> {
    Ok(Json(describe(&state).await?))
}

/// L'état de la base, tel que l'interface l'affiche.
async fn describe(state: &AppState) -> ApiResult<DatabaseStatus> {
    let engine = Engine::of(&state.pool);
    let sqlite_size_bytes = match engine {
        Engine::Sqlite => advice::sqlite_size(&state.config.database_path()),
        Engine::Postgres => None,
    };
    let monitors: i64 =
        crate::db::query_scalar("SELECT count(*) FROM targets").fetch_one(&state.pool).await?;
    let monitors = u64::try_from(monitors).unwrap_or(0);
    let recommendation = advice::recommend(&advice::Inputs {
        engine,
        sqlite_size_bytes,
        monitors,
        lock_waits: advice::lock_waits(),
        high_availability: !matches!(crate::ha::HaConfig::from_env(), Ok(None)),
    });
    let file = switch::load(&state.config.data_dir)?;
    let pending = file.pending.map(|pending| PendingView {
        to: pending.to,
        state: pending.state,
        error: pending.error,
        requested_at: pending.requested_at,
    });
    Ok(DatabaseStatus {
        engine,
        managed_by_env: switch::managed_by_env(),
        sqlite_size_bytes,
        monitors,
        recommendation,
        pending,
        last_switch: file.last_switch,
    })
}

/// `POST /settings/database/test` — un échec est une réponse 200 avec
/// `ok: false` et le message (sans identifiants).
async fn try_database(_: AdminUser, Json(body): Json<TestBody>) -> Json<Probe> {
    Json(copy::probe(&body.url).await)
}

/// `POST /settings/database/switch` — 202 avec l'état, la bascule programmée.
// `Response` en erreur : réponse axum directe, la taille de la variante est sans enjeu ici.
#[allow(clippy::result_large_err)]
async fn schedule(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    Json(body): Json<SwitchBody>,
) -> Result<(StatusCode, Json<DatabaseStatus>), Response> {
    let SwitchBody { to, url, password } = body;
    confirm_password(&auth, &me, ip, password).await.map_err(IntoResponse::into_response)?;
    let subject = plan(&state, to, url).await.map_err(IntoResponse::into_response)?;
    let actor = Some(me.username.as_str());
    audit::record(&state.pool, actor, "database.switch_scheduled", Some(&subject), ip).await;
    tracing::info!(by = %me.username, to = %subject, "database switch scheduled");
    let status = describe(&state).await.map_err(IntoResponse::into_response)?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

/// Vérifie la demande et l'inscrit ; rend le sujet de l'entrée d'audit.
async fn plan(state: &AppState, to: Engine, url: Option<String>) -> ApiResult<String> {
    ensure_switchable(state)?;
    if Engine::of(&state.pool) == to {
        return Err(ApiError::Conflict(format!("The server already uses {}.", label(to))));
    }
    let salt = switch::instance_salt(&state.pool).await?;
    let (sealed, subject) = match to {
        Engine::Sqlite => (None, "sqlite".to_string()),
        Engine::Postgres => {
            let url = url.map(|url| url.trim().to_string()).unwrap_or_default();
            if url.is_empty() {
                return Err(ApiError::BadRequest("Enter the PostgreSQL URL.".into()));
            }
            if !postgres::is_postgres_url(&url) {
                return Err(ApiError::BadRequest(
                    "The URL must start with postgres:// or postgresql://.".into(),
                ));
            }
            let probe = copy::probe(&url).await;
            if !probe.ok {
                let why = probe.error.unwrap_or_else(|| "The database cannot be used.".into());
                return Err(ApiError::BadRequest(why));
            }
            let options = postgres::connect_options(&url)
                .map_err(|error| ApiError::BadRequest(copy::redact(&format!("{error:#}"), &url)))?;
            let sealed = switch::seal(&state.cipher, &url)?;
            (Some(sealed), format!("postgres ({})", postgres::describe(&options)))
        }
    };
    switch::schedule(&state.config.data_dir, &salt, to, sealed)?;
    Ok(subject)
}

/// Refus communs à la bascule : environnement, démonstration, haute
/// disponibilité.
fn ensure_switchable(state: &AppState) -> ApiResult<()> {
    if switch::managed_by_env() {
        return Err(ApiError::Conflict(format!(
            "The database is set by {} in the server environment: change it there.",
            switch::URL_VAR
        )));
    }
    if state.config.demo {
        return Err(ApiError::Forbidden("Not available in the public demo.".into()));
    }
    if !matches!(crate::ha::HaConfig::from_env(), Ok(None)) {
        return Err(ApiError::Conflict(
            "Not available with high availability: stop the servers and use dumbmonit db copy \
             on the active node."
                .into(),
        ));
    }
    Ok(())
}

fn label(engine: Engine) -> &'static str {
    match engine {
        Engine::Sqlite => "SQLite",
        Engine::Postgres => "PostgreSQL",
    }
}

/// `DELETE /settings/database/switch` — annule la bascule programmée (ou
/// efface celle qui a échoué) ; rend l'état.
async fn cancel(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
) -> ApiResult<Json<DatabaseStatus>> {
    if switch::cancel(&state.config.data_dir)? {
        let actor = Some(me.username.as_str());
        audit::record(&state.pool, actor, "database.switch_cancelled", None, ip).await;
    }
    Ok(Json(describe(&state).await?))
}

/// `POST /settings/database/restart` — 202, puis arrêt propre.
// `Response` en erreur : réponse axum directe, la taille de la variante est sans enjeu ici.
#[allow(clippy::result_large_err)]
async fn restart(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    Json(body): Json<RestartBody>,
) -> Result<(StatusCode, Json<Value>), Response> {
    confirm_password(&auth, &me, ip, body.password).await.map_err(IntoResponse::into_response)?;
    if state.config.demo {
        let refused = ApiError::Forbidden("Not available in the public demo.".into());
        return Err(refused.into_response());
    }
    audit::record(&state.pool, Some(&me.username), "server.restart", None, ip).await;
    tracing::warn!(by = %me.username, "restart requested from the web interface");
    tokio::spawn(async {
        tokio::time::sleep(RESTART_DELAY).await;
        dumbmonit_server::lifecycle::request_restart();
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "restarting": true }))))
}

/// Redemande le mot de passe du compte, sous le compteur de tentatives.
async fn confirm_password(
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
        auth.limiter().lock().await.record_failure(&keys, Instant::now());
        return Err(AuthError::Unauthorized("Wrong password.".into()));
    }
    auth.limiter().lock().await.record_success(&keys);
    Ok(())
}
