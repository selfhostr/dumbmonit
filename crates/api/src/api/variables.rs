//! Variables globales réutilisables (`{$SNMP_COMMUNITY}`), en session
//! d'administrateur. La logique — chiffrement, développement au moment de
//! sonder — est dans `dumbmonit_server::variables`.
//!
//! - `GET /api/variables` : la liste, jamais la valeur d'un secret ;
//! - `POST /api/variables`, `PUT|DELETE /api/variables/{id}` : écriture, auditée.
//!
//! Une écriture réveille le planificateur : les moniteurs qui citent la
//! variable sont relus et sondés avec la nouvelle valeur au tour suivant.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use dumbmonit_server::variables::{self, VariableInput, VariableView};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/variables", get(list).post(create))
        .route("/variables/{id}", put(update).delete(remove))
}

/// Une variable et les moniteurs qui la citent.
#[derive(Debug, Serialize)]
pub struct VariableWithUsers {
    #[serde(flatten)]
    variable: VariableView,
    /// Moniteurs dont l'adresse, une option ou les identifiants la citent.
    used_by: Vec<UsedBy>,
}

#[derive(Debug, Serialize)]
pub struct UsedBy {
    id: i64,
    name: String,
}

async fn list(
    State(state): State<AppState>,
    AdminIdentity(_): AdminIdentity,
) -> ApiResult<Json<Vec<VariableWithUsers>>> {
    let all = variables::list(&state.pool, &state.cipher).await?;
    let targets = crate::db::targets::list(&state.pool, &state.cipher).await?;
    let views = all
        .iter()
        .map(|variable| {
            let needle = variables::reference(&variable.name);
            let used_by = targets
                .iter()
                .filter(|target| {
                    target.address.contains(&needle)
                        || target.tags.values().any(|value| value.contains(&needle))
                        || serde_json::to_string(&target.credential)
                            .is_ok_and(|text| text.contains(&needle))
                })
                .map(|target| UsedBy { id: target.id, name: target.name.clone() })
                .collect();
            VariableWithUsers { variable: variable.view(), used_by }
        })
        .collect();
    Ok(Json(views))
}

/// Corps de création et de mise à jour. À la mise à jour, `value` omise garde
/// la valeur enregistrée (un secret se renomme sans être ressaisi) et `secret`
/// omis garde le drapeau : un formulaire partiel ne fait jamais d'un secret une
/// variable ordinaire, dont l'API renverrait la valeur en clair.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariablePayload {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    secret: Option<bool>,
    #[serde(default)]
    value: Option<String>,
}

impl VariablePayload {
    /// `stored_secret` : le drapeau enregistré (mise à jour), `false` à la création.
    fn input(self, stored_secret: bool) -> ApiResult<VariableInput> {
        let secret = self.secret.unwrap_or(stored_secret);
        // Lever le drapeau sans ressaisir la valeur rendrait lisible un secret
        // que personne n'a retapé : refusé.
        if stored_secret && !secret && self.value.is_none() {
            return Err(ApiError::BadRequest(
                "To make a secret variable ordinary, type its new value.".into(),
            ));
        }
        VariableInput { name: self.name, description: self.description, secret, value: self.value }
            .validated()
            .map_err(ApiError::BadRequest)
    }
}

async fn name_taken(state: &AppState, name: &str, except: Option<i64>) -> ApiResult<bool> {
    let all = variables::list(&state.pool, &state.cipher).await?;
    Ok(all.iter().any(|variable| variable.name == name && Some(variable.id) != except))
}

async fn create(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<VariablePayload>,
) -> ApiResult<(StatusCode, Json<VariableView>)> {
    let input = payload.input(false)?;
    if input.value.is_none() {
        return Err(ApiError::BadRequest("A new variable needs a value.".into()));
    }
    let all = variables::list(&state.pool, &state.cipher).await?;
    if all.iter().any(|variable| variable.name == input.name) {
        return Err(ApiError::Conflict(format!("A variable named {} already exists.", input.name)));
    }
    if all.len() as i64 >= variables::MAX_VARIABLES {
        return Err(ApiError::BadRequest(format!(
            "At most {} variables: delete an unused one first.",
            variables::MAX_VARIABLES
        )));
    }
    let id = variables::create(&state.pool, &state.cipher, &input).await?;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "variable.created", Some(&input.name), ip).await;
    crate::scheduler::wake();
    let created = variables::get(&state.pool, &state.cipher, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Variable {id} not found.")))?;
    Ok((StatusCode::CREATED, Json(created.view())))
}

async fn update(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<VariablePayload>,
) -> ApiResult<Json<VariableView>> {
    let stored = variables::get(&state.pool, &state.cipher, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Variable {id} not found.")))?;
    let input = payload.input(stored.secret)?;
    if name_taken(&state, &input.name, Some(id)).await? {
        return Err(ApiError::Conflict(format!("A variable named {} already exists.", input.name)));
    }
    if !variables::update(&state.pool, &state.cipher, id, &input).await? {
        return Err(ApiError::NotFound(format!("Variable {id} not found.")));
    }
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "variable.updated", Some(&input.name), ip).await;
    crate::scheduler::wake();
    let updated = variables::get(&state.pool, &state.cipher, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Variable {id} not found.")))?;
    Ok(Json(updated.view()))
}

async fn remove(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let Some(name) = variables::delete(&state.pool, id).await? else {
        return Err(ApiError::NotFound(format!("Variable {id} not found.")));
    };
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "variable.deleted", Some(&name), ip).await;
    crate::scheduler::wake();
    Ok(StatusCode::NO_CONTENT)
}
