//! Utilisateurs SNMPv3 du récepteur de traps, en session d'administrateur.
//!
//! - `GET /api/traps/users` : la liste, jamais les mots de passe ;
//! - `POST /api/traps/users`, `PUT|DELETE /api/traps/users/{id}` : écriture,
//!   auditée. Chaque écriture remet aussitôt l'ensemble à la boucle de
//!   réception : pas de redémarrage à prévoir.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use dumbmonit_server::logs::trap_users::{self, TrapUserInput, TrapUserView};
use serde::Deserialize;

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/traps/users", get(list).post(create))
        .route("/traps/users/{id}", put(update).delete(remove))
}

async fn list(
    State(state): State<AppState>,
    AdminIdentity(_): AdminIdentity,
) -> ApiResult<Json<Vec<TrapUserView>>> {
    Ok(Json(trap_users::list(&state.pool).await?))
}

/// Corps de création et de mise à jour. À la mise à jour, un mot de passe
/// omis garde celui enregistré.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrapUserPayload {
    name: String,
    auth_protocol: String,
    #[serde(default)]
    auth_password: Option<String>,
    /// `true` : authPriv (AES-128) ; `false` : authNoPriv.
    #[serde(default)]
    privacy: bool,
    #[serde(default)]
    priv_password: Option<String>,
}

impl TrapUserPayload {
    fn input(self, creating: bool) -> ApiResult<TrapUserInput> {
        TrapUserInput {
            name: self.name,
            auth_protocol: self.auth_protocol,
            auth_password: self.auth_password.filter(|password| !password.is_empty()),
            privacy: self.privacy,
            priv_password: self.priv_password.filter(|password| !password.is_empty()),
        }
        .validated(creating)
        .map_err(ApiError::BadRequest)
    }
}

fn privacy_needs_password() -> ApiError {
    ApiError::BadRequest("Encryption (AES) needs a privacy password.".into())
}

async fn create(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<TrapUserPayload>,
) -> ApiResult<(StatusCode, Json<Vec<TrapUserView>>)> {
    let input = payload.input(true)?;
    if input.privacy && input.priv_password.is_none() {
        return Err(privacy_needs_password());
    }
    if trap_users::name_taken(&state.pool, &input.name, None).await? {
        return Err(ApiError::Conflict(format!("The user {} already exists.", input.name)));
    }
    let max = trap_users::MAX_USERS;
    if trap_users::count(&state.pool).await? >= max {
        return Err(ApiError::BadRequest(format!("At most {max} SNMPv3 users.")));
    }
    trap_users::create(&state.pool, &state.cipher, &input).await?;
    trap_users::reload(&state.pool, &state.cipher).await;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "trap_user.created", Some(&input.name), ip).await;
    Ok((StatusCode::CREATED, Json(trap_users::list(&state.pool).await?)))
}

async fn update(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<TrapUserPayload>,
) -> ApiResult<Json<Vec<TrapUserView>>> {
    let input = payload.input(false)?;
    if input.privacy
        && input.priv_password.is_none()
        && !trap_users::has_privacy(&state.pool, id).await?
    {
        return Err(privacy_needs_password());
    }
    if trap_users::name_taken(&state.pool, &input.name, Some(id)).await? {
        return Err(ApiError::Conflict(format!("The user {} already exists.", input.name)));
    }
    if !trap_users::update(&state.pool, &state.cipher, id, &input).await? {
        return Err(ApiError::NotFound(format!("SNMPv3 user {id} not found.")));
    }
    trap_users::reload(&state.pool, &state.cipher).await;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "trap_user.updated", Some(&input.name), ip).await;
    Ok(Json(trap_users::list(&state.pool).await?))
}

async fn remove(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let Some(name) = trap_users::delete(&state.pool, id).await? else {
        return Err(ApiError::NotFound(format!("SNMPv3 user {id} not found.")));
    };
    trap_users::reload(&state.pool, &state.cipher).await;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "trap_user.deleted", Some(&name), ip).await;
    Ok(StatusCode::NO_CONTENT)
}
