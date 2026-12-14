//! Tables de valeurs réutilisables (`1` → « OK »), appliquées à l'affichage des
//! familles rattachées (`GET /api/collectors` les sert en mesures `state`).
//!
//! - `GET /api/value-maps` : la liste (lecture, comme le catalogue) ;
//! - `POST /api/value-maps`, `PUT|DELETE /api/value-maps/{id}` : écriture,
//!   administrateur, auditée.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use dumbmonit_server::value_maps::{self, ValueMap};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/value-maps", get(list).post(create))
        .route("/value-maps/{id}", put(update).delete(remove))
}

async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<ValueMap>>> {
    Ok(Json(value_maps::list(&state.pool).await?))
}

fn validated(map: ValueMap) -> ApiResult<ValueMap> {
    map.validated().map_err(ApiError::BadRequest)
}

async fn create(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<ValueMap>,
) -> ApiResult<(StatusCode, Json<ValueMap>)> {
    let map = validated(payload)?;
    if value_maps::name_taken(&state.pool, &map.name, None).await? {
        return Err(ApiError::Conflict(format!("A value map named \"{}\" exists.", map.name)));
    }
    let id = value_maps::create(&state.pool, &map).await.map_err(|error| {
        ApiError::BadRequest(format!("The value map could not be created: {error}"))
    })?;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "value_map.created", Some(&map.name), ip).await;
    let created = value_maps::get(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Value map {id} not found.")))?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn update(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<ValueMap>,
) -> ApiResult<Json<ValueMap>> {
    let map = validated(payload)?;
    if value_maps::name_taken(&state.pool, &map.name, Some(id)).await? {
        return Err(ApiError::Conflict(format!("A value map named \"{}\" exists.", map.name)));
    }
    if !value_maps::update(&state.pool, id, &map).await? {
        return Err(ApiError::NotFound(format!("Value map {id} not found.")));
    }
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "value_map.updated", Some(&map.name), ip).await;
    let updated = value_maps::get(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Value map {id} not found.")))?;
    Ok(Json(updated))
}

async fn remove(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let Some(name) = value_maps::delete(&state.pool, id).await? else {
        return Err(ApiError::NotFound(format!("Value map {id} not found.")));
    };
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "value_map.deleted", Some(&name), ip).await;
    Ok(StatusCode::NO_CONTENT)
}
