//! Utilisateurs SNMPv3 du récepteur de traps, en session d'administrateur.
//!
//! - `GET /api/traps/users` : la liste, jamais les mots de passe ;
//! - `POST /api/traps/users`, `PUT|DELETE /api/traps/users/{id}` : écriture,
//!   auditée. Chaque écriture remet aussitôt l'ensemble à la boucle de
//!   réception : pas de redémarrage à prévoir ;
//! - `GET /api/traps/engine` : l'identifiant de moteur SNMP du récepteur, à
//!   déclarer sur les équipements qui envoient des « inform » v3 sans
//!   découverte (Cisco : `snmp-server engineID remote`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use dumbmonit_server::logs::trap_users::{self, TrapUserInput, TrapUserView};
use dumbmonit_server::logs::usm;
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/traps/users", get(list).post(create))
        .route("/traps/users/{id}", put(update).delete(remove))
        .route("/traps/engine", get(engine))
}

/// Le moteur SNMP du récepteur, tel que les « inform » v3 le visent.
#[derive(Debug, Serialize)]
pub struct TrapEngine {
    /// Identifiant en hexadécimal, minuscules, sans séparateur.
    engine_id: String,
    engine_boots: u32,
    engine_time: u32,
}

async fn engine(
    State(state): State<AppState>,
    AdminIdentity(_): AdminIdentity,
) -> ApiResult<Json<TrapEngine>> {
    Ok(Json(TrapEngine {
        engine_id: hex::encode(trap_users::engine_id(&state.cipher)),
        engine_boots: usm::LOCAL_BOOTS,
        engine_time: usm::local_time(),
    }))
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
    /// `true` : authPriv ; `false` : authNoPriv.
    #[serde(default)]
    privacy: bool,
    /// `aes` (défaut), `aes192`, `aes192c`, `aes256`, `aes256c` ou `des`.
    #[serde(default)]
    priv_protocol: Option<String>,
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
            priv_protocol: self.priv_protocol,
            priv_password: self.priv_password.filter(|password| !password.is_empty()),
        }
        .validated(creating)
        .map_err(ApiError::BadRequest)
    }
}

fn privacy_needs_password() -> ApiError {
    ApiError::BadRequest("Encryption needs a privacy password.".into())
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
