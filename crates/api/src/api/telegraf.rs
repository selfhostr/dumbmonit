//! Réception Telegraf et sa gestion.
//!
//! Réception, hors session, sous jeton de réception (`dmi_…`) :
//!
//! - `POST /api/telegraf/write` : `outputs.http` (`data_format = "influx"`) et
//!   `outputs.influxdb` (v1, `urls = ["…/api/telegraf"]`) ;
//! - `POST /api/telegraf/api/v2/write` : `outputs.influxdb_v2`
//!   (`urls = ["…/api/telegraf"]`) ;
//! - `GET|POST /api/telegraf/query` : répond à `CREATE DATABASE` de
//!   `outputs.influxdb`, sans rien faire.
//!
//! Limites : 1 Mio de corps (`gzip` accepté, 8 Mio décompressé), 10 000 lignes,
//! 50 000 échantillons et 100 hôtes distincts par requête, 600 requêtes par
//! minute et 10 000 nouvelles séries par 10 minutes, par jeton. Le jeton est
//! vérifié avant toute lecture du corps. L'écriture : `telegraf_write.rs`.
//!
//! Gestion, en session d'administrateur : jetons (`/api/telegraf/tokens`) et
//! table de correspondance des hôtes (`/api/telegraf/hosts`).

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::db;
use crate::state::AppState;
use crate::telegraf::tokens::{self, IngestToken};
use crate::telegraf::{self as ingest, HostMapping, Settings};

/// Taille maximale d'un corps reçu, compressé ou non.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

#[path = "telegraf_write.rs"]
mod write;

use write::{IngestState, IngestTokenId};

/// Routes de réception, à monter hors du garde de session.
pub fn ingest_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/telegraf/write", post(write::write))
        .route("/telegraf/api/v2/write", post(write::write))
        .route("/telegraf/query", get(query).post(query))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(Extension(Arc::new(IngestState::default())))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_ingest_token))
}

/// Routes de gestion, sous le garde de session.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/telegraf/tokens", get(list_tokens).post(create_token))
        .route("/telegraf/tokens/{id}", delete(revoke_token))
        .route("/telegraf/hosts", get(get_hosts).put(put_hosts))
}

/// Corps d'erreur lisible par Telegraf : `error` (v1) et `code`/`message` (v2).
pub(crate) fn failure(status: StatusCode, message: impl Into<String>) -> Response {
    let message = message.into();
    let code = match status {
        StatusCode::UNAUTHORIZED => "unauthorized",
        StatusCode::TOO_MANY_REQUESTS => "too many requests",
        StatusCode::PAYLOAD_TOO_LARGE => "request too large",
        StatusCode::INTERNAL_SERVER_ERROR => "internal error",
        _ => "invalid",
    };
    (status, Json(json!({ "error": message, "code": code, "message": message }))).into_response()
}

/// Jeton de réception valide et dans son plafond, avant de lire le corps.
async fn require_ingest_token(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let ip = crate::auth::token::request_ip(request.extensions(), request.headers());
    let Some(clear) = tokens::presented(request.headers()) else {
        let mut response = failure(
            StatusCode::UNAUTHORIZED,
            "A Telegraf ingestion token is required: send it as \"Authorization: Bearer dmi_…\" \
             (outputs.http), as the token of outputs.influxdb_v2, or as the password of \
             outputs.influxdb.",
        );
        response.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    };
    let token = match tokens::authenticate(&state.pool, &clear, ip).await {
        Ok(Some((id, _))) => id,
        Ok(None) => {
            let mut response =
                failure(StatusCode::UNAUTHORIZED, "Unknown or revoked Telegraf ingestion token.");
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static(r#"Bearer error="invalid_token""#),
            );
            return response;
        }
        Err(error) => {
            tracing::error!(?error, "Telegraf: token check failed");
            return failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
        }
    };
    if let Err(retry_after) = tokens::rate(token) {
        let mut response = failure(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "Rate limit reached ({} requests per minute per token). Retry in {retry_after} s.",
                tokens::RATE_LIMIT_PER_MINUTE
            ),
        );
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
        return response;
    }
    request.extensions_mut().insert(IngestTokenId(token));
    next.run(request).await
}

/// Réponse de `/query` : ce qu'InfluxDB 1.x renvoie à `CREATE DATABASE`.
async fn query() -> Response {
    Json(json!({ "results": [{ "statement_id": 0 }] })).into_response()
}

// --------------------------------------------------------------------------
// Gestion des jetons
// --------------------------------------------------------------------------

async fn list_tokens(
    State(state): State<AppState>,
    AdminIdentity(_): AdminIdentity,
) -> ApiResult<Json<Vec<IngestToken>>> {
    Ok(Json(tokens::list(&state.pool).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenPayload {
    #[serde(default)]
    name: String,
}

/// Réponse à la création : le seul moment où le secret est visible.
#[derive(Debug, Serialize)]
pub struct CreatedToken {
    #[serde(flatten)]
    token: IngestToken,
    secret: String,
}

async fn create_token(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<TokenPayload>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    let name = payload.name.trim();
    let name = if name.is_empty() {
        format!("Telegraf {}", chrono::Utc::now().format("%Y-%m-%d"))
    } else {
        name.to_string()
    };
    if name.chars().count() > tokens::MAX_NAME_LEN || name.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(format!(
            "The token name must be at most {} characters, without control characters.",
            tokens::MAX_NAME_LEN
        )));
    }
    if tokens::count(&state.pool).await? >= tokens::MAX_TOKENS {
        return Err(ApiError::BadRequest(format!(
            "At most {} ingestion tokens: revoke an unused one first.",
            tokens::MAX_TOKENS
        )));
    }
    let actor = principal.label();
    let (token, secret) = tokens::create(&state.pool, &name, &actor).await?;
    tracing::info!(token = %token.name, token_id = token.id, by = %actor, "Telegraf token created");
    audit::record(&state.pool, Some(&actor), "telegraf.token_created", Some(&token.name), ip).await;
    Ok((StatusCode::CREATED, Json(CreatedToken { token, secret })))
}

async fn revoke_token(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let Some(name) = tokens::revoke(&state.pool, id).await? else {
        return Err(ApiError::NotFound(format!("Telegraf token {id} not found.")));
    };
    let actor = principal.label();
    tracing::info!(token_id = id, by = %actor, "Telegraf token revoked");
    audit::record(&state.pool, Some(&actor), "telegraf.token_revoked", Some(&name), ip).await;
    Ok(StatusCode::NO_CONTENT)
}

// --------------------------------------------------------------------------
// Correspondance des hôtes
// --------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct HostsView {
    hosts: Vec<HostMapping>,
    /// Hôtes reçus sans équipement, depuis le démarrage du serveur.
    unmatched: Vec<ingest::Unmatched>,
}

async fn get_hosts(
    State(state): State<AppState>,
    AdminIdentity(_): AdminIdentity,
) -> ApiResult<Json<HostsView>> {
    let settings = ingest::load(&state.pool).await?;
    let unmatched = ingest::unmatched(&settings);
    Ok(Json(HostsView { hosts: settings.hosts, unmatched }))
}

async fn put_hosts(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<Settings>,
) -> ApiResult<Json<HostsView>> {
    let settings = payload.normalized().map_err(ApiError::BadRequest)?;
    for mapping in &settings.hosts {
        let exists: Option<i64> = db::query_scalar("SELECT id FROM targets WHERE id = ?")
            .bind(mapping.target_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|error| ApiError::Internal(error.into()))?;
        if exists.is_none() {
            return Err(ApiError::BadRequest(format!(
                "Device {} does not exist (host \"{}\").",
                mapping.target_id, mapping.host
            )));
        }
    }
    ingest::save(&state.pool, &settings).await?;
    ingest::directory::invalidate();
    let actor = principal.label();
    let summary = format!("{} host mapping(s)", settings.hosts.len());
    audit::record(&state.pool, Some(&actor), "telegraf.hosts_updated", Some(&summary), ip).await;
    let unmatched = ingest::unmatched(&settings);
    Ok(Json(HostsView { hosts: settings.hosts, unmatched }))
}
