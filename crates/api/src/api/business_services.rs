//! Services métier : CRUD, état calculé, arbre des composants et historique.
//!
//! Lecture ouverte à tous les rôles, écriture aux administrateurs et aux rôles
//! qui ont `monitors.manage`. Un compte restreint par ses équipes n'y a pas
//! accès : un service rassemble des moniteurs de toutes les équipes.
//!
//! L'état servi est calculé à la demande depuis la base (les composants et les
//! alertes en cours), comme le fait le planificateur toutes les trente
//! secondes : il n'attend donc pas le prochain passage.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::Identity;
use crate::business::store::{self, Change, Service};
use crate::business::{self, Aggregation, MAX_SERVICES, Node, ServiceInput, State as Health};
use crate::state::AppState;

/// Changements d'état renvoyés avec le détail d'un service.
const HISTORY_SHOWN: i64 = 50;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/business-services", get(list).post(create))
        .route("/business-services/{id}", get(get_one).put(update).delete(remove))
}

/// Un service et son état du moment.
#[derive(Debug, Serialize)]
pub struct ServiceView {
    pub id: i64,
    /// Cible qui porte le service : celle que les SLO, les rapports SLA et les
    /// pages de statut désignent.
    pub target_id: i64,
    pub name: String,
    pub description: String,
    pub group: String,
    pub aggregation: Aggregation,
    pub min_ok: u32,
    pub alert: bool,
    pub enabled: bool,
    pub components: Vec<i64>,
    pub state: Health,
    /// Pourquoi le service n'est pas sain ; absent quand tout va bien.
    pub cause: Option<String>,
    /// Depuis quand il est dans cet état (UTC) ; absent tant que le calcul
    /// périodique ne l'a pas constaté.
    pub state_since: Option<String>,
    /// Composants évalués, et parmi eux ceux qui sont sains.
    pub total: usize,
    pub healthy: usize,
    pub created_at: String,
    pub updated_at: String,
}

/// Un service, l'arbre de son état et ses derniers changements.
#[derive(Debug, Serialize)]
pub struct ServiceDetail {
    #[serde(flatten)]
    pub view: ServiceView,
    pub tree: Node,
    pub history: Vec<Change>,
}

/// Service soumis. `description`, `group`, `min_ok` et `alert` sont facultatifs.
#[derive(Debug, Deserialize)]
pub struct Payload {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub aggregation: Aggregation,
    #[serde(default = "one")]
    pub min_ok: u32,
    #[serde(default = "yes")]
    pub alert: bool,
    pub components: Vec<i64>,
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Business service {id} not found."))
}

fn view(service: Service, node: &Node) -> ServiceView {
    let (total, healthy) = node.health();
    let state_since = (service.state == node.state).then(|| service.state_since.clone()).flatten();
    ServiceView {
        id: service.id,
        target_id: service.target_id,
        name: service.name,
        description: service.description,
        group: service.group,
        aggregation: service.aggregation,
        min_ok: service.min_ok,
        alert: service.alert,
        enabled: service.enabled,
        components: service.components,
        state: node.state,
        cause: node.reason.clone(),
        state_since,
        total,
        healthy,
        created_at: service.created_at,
        updated_at: service.updated_at,
    }
}

async fn detail(state: &AppState, id: i64) -> ApiResult<ServiceDetail> {
    let service = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let snapshot = store::snapshot(&state.pool).await?;
    let tree = business::evaluate(&snapshot, service.target_id);
    let history = store::history(&state.pool, id, HISTORY_SHOWN).await?;
    Ok(ServiceDetail { view: view(service, &tree), tree, history })
}

/// Valide la saisie et ses références : nom libre, composants existants, pas
/// de boucle, arbre assez peu profond.
async fn validate(
    state: &AppState,
    payload: Payload,
    existing: Option<&Service>,
) -> ApiResult<ServiceInput> {
    let input = ServiceInput {
        name: payload.name,
        description: payload.description,
        group: payload.group,
        aggregation: payload.aggregation,
        min_ok: payload.min_ok,
        alert: payload.alert,
        components: payload.components,
    }
    .validate()
    .map_err(ApiError::BadRequest)?;
    if store::name_taken(&state.pool, &input.name, existing.map(|s| s.id)).await? {
        return Err(ApiError::Conflict(format!(
            "A business service named \"{}\" already exists.",
            input.name
        )));
    }
    let missing = store::missing_targets(&state.pool, &input.components).await?;
    if !missing.is_empty() {
        let ids: Vec<String> = missing.iter().map(i64::to_string).collect();
        return Err(ApiError::BadRequest(format!("Unknown component: {}.", ids.join(", "))));
    }
    let definitions = store::definitions(&state.pool).await?;
    if let Some(service) = existing
        && business::creates_cycle(service.target_id, &input.components, &definitions)
    {
        return Err(ApiError::BadRequest(
            "A business service cannot contain itself, directly or through another service."
                .to_string(),
        ));
    }
    if !business::fits_depth(&input.components, &definitions) {
        return Err(ApiError::BadRequest(format!(
            "Business services can be nested {} levels deep at most.",
            business::MAX_DEPTH
        )));
    }
    Ok(input)
}

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<ServiceView>>> {
    let services = store::list(&state.pool).await?;
    let snapshot = store::snapshot(&state.pool).await?;
    let trees: HashMap<i64, Node> = services
        .iter()
        .map(|s| (s.target_id, business::evaluate(&snapshot, s.target_id)))
        .collect();
    Ok(Json(
        services
            .into_iter()
            .map(|service| {
                let node = &trees[&service.target_id];
                view(service, node)
            })
            .collect(),
    ))
}

pub async fn get_one(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<ServiceDetail>> {
    Ok(Json(detail(&state, id).await?))
}

pub async fn create(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<Payload>,
) -> ApiResult<(StatusCode, Json<ServiceDetail>)> {
    let input = validate(&state, payload, None).await?;
    if store::count(&state.pool).await? >= MAX_SERVICES {
        return Err(ApiError::Conflict(format!("At most {MAX_SERVICES} business services.")));
    }
    let id = store::create(&state.pool, &state.cipher, &input).await?;
    let service = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    // Premier calcul tout de suite : l'état et le journal commencent là.
    if let Err(error) = business::engine::refresh(&state.pool, service.target_id).await {
        tracing::warn!(service = id, ?error, "first evaluation of the business service failed");
    }
    tracing::info!(service = id, name = %input.name, "business service created");
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "business_service.created", Some(&input.name), ip)
        .await;
    Ok((StatusCode::CREATED, Json(detail(&state, id).await?)))
}

pub async fn update(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<Payload>,
) -> ApiResult<Json<ServiceDetail>> {
    let existing = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let input = validate(&state, payload, Some(&existing)).await?;
    if !store::update(&state.pool, id, &input).await? {
        return Err(not_found(id));
    }
    if let Err(error) = business::engine::refresh(&state.pool, existing.target_id).await {
        tracing::warn!(service = id, ?error, "evaluation of the business service failed");
    }
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "business_service.updated", Some(&input.name), ip)
        .await;
    Ok(Json(detail(&state, id).await?))
}

pub async fn remove(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let name = store::get(&state.pool, id).await?.map(|service| service.name);
    let Some(target) = store::delete(&state.pool, id).await? else { return Err(not_found(id)) };
    crate::web::targets::forget(&state, target).await;
    let actor = principal.label();
    let subject = name.unwrap_or_else(|| id.to_string());
    audit::record(&state.pool, Some(&actor), "business_service.deleted", Some(&subject), ip).await;
    Ok(StatusCode::NO_CONTENT)
}
