//! Métriques calculées et aperçu des conditions guidées.
//!
//! `GET/POST /calculated-metrics`, `PUT/DELETE /calculated-metrics/{id}` :
//! définitions de métriques tirées d'autres métriques (voir
//! [`crate::alerting::calculated`]). `POST /calculated-metrics/preview` montre
//! l'expression et les valeurs d'une définition avant de l'enregistrer.
//! `POST /alerts/conditions/preview` traduit une condition guidée en règle
//! ordinaire (voir [`crate::alerting::guided`]) et dit ce qu'elle donnerait
//! maintenant. Rien n'est écrit par les deux aperçus.
//!
//! La lecture est ouverte à tous les rôles ; écrire est un geste
//! d'administration (permission `monitors.manage` d'un rôle personnalisé).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::alerting::calc_store::{self, MAX_DEFINITIONS, MAX_DESCRIPTION, MAX_UNIT, Stored};
use crate::alerting::calculated::{self, Calculation};
use crate::alerting::guided::Guided;
use crate::api::metrics::backend_error;
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::auth::teams::{self, TeamAccess};
use crate::state::AppState;

/// Séries montrées par un aperçu.
const PREVIEW_SERIES: usize = 50;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/calculated-metrics", get(list).post(create))
        .route("/calculated-metrics/preview", post(preview))
        .route("/calculated-metrics/{id}", put(update).delete(remove))
        .route("/alerts/conditions/preview", post(preview_condition))
}

#[derive(Debug, Serialize)]
pub struct CalculatedView {
    pub id: i64,
    pub name: String,
    /// Nom complet à citer dans une règle ou une requête.
    pub metric: String,
    pub description: String,
    pub unit: String,
    pub calculation: Calculation,
    /// L'expression MetricsQL qui en résulte.
    pub expression: String,
    pub created_at: String,
}

impl From<Stored> for CalculatedView {
    fn from(stored: Stored) -> Self {
        Self {
            metric: stored.metric(),
            expression: stored.calculation.expression(None).unwrap_or_default(),
            id: stored.id,
            name: stored.name,
            description: stored.description,
            unit: stored.unit,
            calculation: stored.calculation,
            created_at: stored.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Payload {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub unit: String,
    pub calculation: Calculation,
}

impl Payload {
    /// Nom, textes et calcul vérifiés ; `current` : la définition qu'on modifie.
    async fn validate(&mut self, state: &AppState, current: Option<i64>) -> ApiResult<()> {
        self.name = self.name.trim().to_string();
        self.description = self.description.trim().to_string();
        self.unit = self.unit.trim().to_string();
        if !calculated::valid_name(&self.name) {
            return Err(ApiError::BadRequest(format!(
                "The name must be lowercase letters, digits and underscores, starting with a \
                 letter, at most {} characters.",
                calculated::MAX_NAME_LEN
            )));
        }
        if self.description.chars().count() > MAX_DESCRIPTION
            || self.unit.chars().count() > MAX_UNIT
        {
            return Err(ApiError::BadRequest(format!(
                "The description is limited to {MAX_DESCRIPTION} characters and the unit to \
                 {MAX_UNIT}."
            )));
        }
        self.calculation.validate().map_err(ApiError::BadRequest)?;
        let existing = calc_store::list(&state.pool).await?;
        if existing.iter().any(|d| d.name == self.name && Some(d.id) != current) {
            return Err(ApiError::Conflict(format!(
                "A calculated metric named \"{}\" already exists.",
                self.name
            )));
        }
        if current.is_none() && calc_store::count(&state.pool).await? >= MAX_DEFINITIONS {
            return Err(ApiError::Conflict(format!(
                "At most {MAX_DEFINITIONS} calculated metrics can be defined."
            )));
        }
        Ok(())
    }
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Calculated metric {id} not found."))
}

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<CalculatedView>>> {
    let definitions = calc_store::list(&state.pool).await?;
    Ok(Json(definitions.into_iter().map(CalculatedView::from).collect()))
}

async fn view(state: &AppState, id: i64) -> ApiResult<CalculatedView> {
    calc_store::list(&state.pool)
        .await?
        .into_iter()
        .find(|d| d.id == id)
        .map(CalculatedView::from)
        .ok_or_else(|| not_found(id))
}

pub async fn create(
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Json(mut payload): Json<Payload>,
) -> ApiResult<(StatusCode, Json<CalculatedView>)> {
    payload.validate(&state, None).await?;
    let id = calc_store::insert(
        &state.pool,
        &payload.name,
        &payload.description,
        &payload.unit,
        &payload.calculation,
    )
    .await?;
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "calculated_metric.create",
        Some(&payload.name),
        ip,
    )
    .await;
    Ok((StatusCode::CREATED, Json(view(&state, id).await?)))
}

pub async fn update(
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(mut payload): Json<Payload>,
) -> ApiResult<Json<CalculatedView>> {
    let current = view(&state, id).await?;
    payload.validate(&state, Some(id)).await?;
    if !calc_store::update(
        &state.pool,
        id,
        &payload.name,
        &payload.description,
        &payload.unit,
        &payload.calculation,
    )
    .await?
    {
        return Err(not_found(id));
    }
    // Renommer casse les règles qui citent l'ancien nom : on le dit dans le journal.
    let detail = if current.name == payload.name {
        payload.name.clone()
    } else {
        format!("{} -> {}", current.name, payload.name)
    };
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "calculated_metric.update",
        Some(&detail),
        ip,
    )
    .await;
    Ok(Json(view(&state, id).await?))
}

pub async fn remove(
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let current = view(&state, id).await?;
    if !calc_store::delete(&state.pool, id).await? {
        return Err(not_found(id));
    }
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "calculated_metric.delete",
        Some(&current.name),
        ip,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Une série d'un aperçu : ses étiquettes et sa valeur maintenant.
#[derive(Debug, Serialize)]
pub struct PreviewSeries {
    pub labels: std::collections::BTreeMap<String, String>,
    pub value: f64,
    /// Aperçu d'une condition seulement : la condition est vraie pour cette série.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firing: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct PreviewPayload {
    pub calculation: Calculation,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub expression: String,
    pub series: Vec<PreviewSeries>,
    /// Séries rendues en tout, au-delà de celles montrées.
    pub total: usize,
}

/// Lit `query` maintenant, dans le périmètre visible du compte.
async fn read_now(
    state: &AppState,
    access: &teams::Access,
    query: &str,
) -> ApiResult<Vec<(std::collections::BTreeMap<String, String>, f64)>> {
    let filter = teams::series_filter(access.visible_targets(&state.pool).await?.as_ref());
    let expanded = calc_store::expand(&state.pool, query).await;
    let series = state
        .victoria
        .query_fresh_filtered(&expanded, filter.as_deref())
        .await
        .map_err(backend_error)?;
    Ok(series
        .into_iter()
        .filter_map(|s| {
            let value: f64 = s.value.1.parse().ok().filter(|v: &f64| v.is_finite())?;
            Some((s.metric, value))
        })
        .collect())
}

pub async fn preview(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Json(payload): Json<PreviewPayload>,
) -> ApiResult<Json<Preview>> {
    let expression = payload.calculation.expression(None).map_err(ApiError::BadRequest)?;
    let found = read_now(&state, &access, &expression).await?;
    let total = found.len();
    let series = found
        .into_iter()
        .take(PREVIEW_SERIES)
        .map(|(labels, value)| PreviewSeries { labels, value, firing: None })
        .collect();
    Ok(Json(Preview { expression, series, total }))
}

#[derive(Debug, Deserialize)]
pub struct ConditionPayload {
    pub condition: Guided,
}

#[derive(Debug, Serialize)]
pub struct ConditionPreview {
    /// La règle ordinaire que la condition produit.
    pub query: String,
    pub operator: String,
    pub threshold: f64,
    pub for_secs: u64,
    pub summary: String,
    pub series: Vec<PreviewSeries>,
    pub total: usize,
    /// Séries pour lesquelles la condition est vraie maintenant (avant la durée `for`).
    pub firing: usize,
}

pub async fn preview_condition(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Json(payload): Json<ConditionPayload>,
) -> ApiResult<Json<ConditionPreview>> {
    let compiled = payload.condition.compile().map_err(ApiError::BadRequest)?;
    let found = read_now(&state, &access, &compiled.query).await?;
    let total = found.len();
    let mut series: Vec<PreviewSeries> = found
        .into_iter()
        .map(|(labels, value)| PreviewSeries {
            firing: Some(compiled.operator.test(value, compiled.threshold)),
            labels,
            value,
        })
        .collect();
    let firing = series.iter().filter(|s| s.firing == Some(true)).count();
    // Les séries en défaut d'abord : c'est ce que l'on vient chercher.
    series.sort_by_key(|s| std::cmp::Reverse(s.firing == Some(true)));
    series.truncate(PREVIEW_SERIES);
    Ok(Json(ConditionPreview {
        query: compiled.query,
        operator: compiled.operator.as_str().to_string(),
        threshold: compiled.threshold,
        for_secs: compiled.for_secs,
        summary: compiled.summary,
        series,
        total,
        firing,
    }))
}
