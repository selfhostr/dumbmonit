//! Tables de valeurs réutilisables (`1` → « OK »), appliquées à l'affichage des
//! familles rattachées (`GET /api/collectors` les sert en mesures `state`).
//!
//! - `GET /api/value-maps` : la liste (lecture, comme le catalogue) ;
//! - `POST /api/value-maps`, `PUT|DELETE /api/value-maps/{id}` : écriture,
//!   administrateur, auditée ;
//! - `POST /api/value-maps/import-zabbix` : les tables de valeurs d'un export
//!   Zabbix (YAML ou XML), créées d'un coup ; celles dont le nom existe déjà
//!   sont laissées telles quelles.

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use dumbmonit_server::value_maps::{self, Mapping, ValueMap};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/value-maps", get(list).post(create))
        .route("/value-maps/{id}", put(update).delete(remove))
        .route(
            "/value-maps/import-zabbix",
            post(import_zabbix)
                .layer(DefaultBodyLimit::max(dumbmonit_pack::import::MAX_INPUT_BYTES * 2)),
        )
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

/// Un texte ramené à la longueur qu'une table accepte.
fn clip(text: &str) -> String {
    text.trim().chars().take(value_maps::MAX_TEXT_LEN).collect()
}

/// Corps de l'import : le fichier d'export, tel quel.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZabbixPayload {
    text: String,
}

/// Ce que l'import a fait, table par table.
#[derive(Debug, Default, Serialize)]
pub struct ZabbixImport {
    created: Vec<String>,
    /// Déjà présentes sous ce nom : laissées telles quelles.
    existing: Vec<String>,
    /// Sans aucun code exact : rien à reprendre.
    empty: Vec<String>,
    /// Correspondances qu'on n'a pas su reprendre (intervalles, motifs, défaut).
    skipped_mappings: usize,
}

async fn import_zabbix(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<ZabbixPayload>,
) -> ApiResult<Json<ZabbixImport>> {
    let maps = dumbmonit_pack::import::zabbix_value_maps(&payload.text)
        .map_err(|error| ApiError::BadRequest(format!("This export cannot be read: {error}")))?;
    let mut report = ZabbixImport::default();
    for imported in maps {
        report.skipped_mappings += imported.skipped;
        let mut seen = Vec::new();
        let mappings: Vec<Mapping> = imported
            .mappings
            .into_iter()
            .filter(|(value, _)| {
                let fresh = !seen.contains(value);
                seen.push(*value);
                fresh
            })
            .filter(|(_, label)| !label.trim().is_empty())
            .map(|(value, label)| Mapping { value, label: clip(&label), tone: String::new() })
            .collect();
        let candidate = ValueMap {
            id: 0,
            name: clip(&imported.name),
            mappings,
            metrics: Vec::new(),
            updated_at: String::new(),
        };
        let Ok(map) = candidate.clone().validated() else {
            report.empty.push(candidate.name);
            continue;
        };
        if value_maps::name_taken(&state.pool, &map.name, None).await? {
            report.existing.push(map.name);
            continue;
        }
        value_maps::create(&state.pool, &map).await.map_err(|error| {
            ApiError::BadRequest(format!("The value map could not be created: {error}"))
        })?;
        report.created.push(map.name);
    }
    let actor = principal.label();
    let summary = format!("{} value map(s) from Zabbix", report.created.len());
    audit::record(&state.pool, Some(&actor), "value_map.imported", Some(&summary), ip).await;
    Ok(Json(report))
}
