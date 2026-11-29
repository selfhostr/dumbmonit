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
//! Limites : 1 Mio de corps (`gzip` accepté, 8 Mio décompressé), 10 000 lignes
//! et 50 000 échantillons par requête, 600 requêtes par minute et par jeton.
//! Le jeton est vérifié avant toute lecture du corps.
//!
//! Gestion, en session d'administrateur : jetons (`/api/telegraf/tokens`) et
//! table de correspondance des hôtes (`/api/telegraf/hosts`).

use std::collections::HashMap;
use std::io::Read;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminIdentity;
use crate::collectors::telegraf as activity;
use crate::db;
use crate::state::AppState;
use crate::telegraf::line::{Precision, parse_line};
use crate::telegraf::tokens::{self, IngestToken};
use crate::telegraf::{self as ingest, Converted, HostMapping, Settings};

/// Taille maximale d'un corps reçu, compressé ou non.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Taille maximale une fois décompressé.
pub const MAX_DECOMPRESSED_BYTES: u64 = 8 * 1024 * 1024;

/// Routes de réception, à monter hors du garde de session.
pub fn ingest_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/telegraf/write", post(write))
        .route("/telegraf/api/v2/write", post(write))
        .route("/telegraf/query", get(query).post(query))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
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
fn failure(status: StatusCode, message: impl Into<String>) -> Response {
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
    request: Request,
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
    next.run(request).await
}

/// Réponse de `/query` : ce qu'InfluxDB 1.x renvoie à `CREATE DATABASE`.
async fn query() -> Response {
    Json(json!({ "results": [{ "statement_id": 0 }] })).into_response()
}

#[derive(Debug, Deserialize)]
pub struct WriteQuery {
    precision: Option<String>,
}

fn gunzip(body: &[u8]) -> Result<Vec<u8>, (StatusCode, String)> {
    let mut out = Vec::new();
    let mut reader = flate2::read::GzDecoder::new(body).take(MAX_DECOMPRESSED_BYTES + 1);
    if let Err(error) = reader.read_to_end(&mut out) {
        return Err((StatusCode::BAD_REQUEST, format!("Invalid gzip body: {error}")));
    }
    if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "The decompressed body exceeds {} MiB: lower metric_batch_size in Telegraf.",
                MAX_DECOMPRESSED_BYTES / (1024 * 1024)
            ),
        ));
    }
    Ok(out)
}

/// Une ligne lue et rattachée, en attente d'écriture.
struct Ready {
    target: TargetId,
    samples: Vec<dumbmonit_proto::Sample>,
}

async fn write(
    State(state): State<AppState>,
    Query(params): Query<WriteQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(precision) = Precision::parse(params.precision.as_deref()) else {
        return failure(StatusCode::BAD_REQUEST, "Unknown precision: use ns, us, ms, s, m or h.");
    };
    let encoding = headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok());
    let raw = match encoding.map(str::trim) {
        None | Some("") | Some("identity") => body.to_vec(),
        Some(e) if e.eq_ignore_ascii_case("gzip") => match gunzip(&body) {
            Ok(raw) => raw,
            Err((status, message)) => return failure(status, message),
        },
        Some(other) => {
            return failure(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                format!("Content-Encoding \"{other}\" is not supported: use gzip or none."),
            );
        }
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return failure(StatusCode::BAD_REQUEST, "The body is not UTF-8 text.");
    };
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .collect();
    if lines.len() > ingest::MAX_LINES {
        return failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "{} lines in one request, more than the {} allowed: lower metric_batch_size.",
                lines.len(),
                ingest::MAX_LINES
            ),
        );
    }

    let settings = match ingest::load(&state.pool).await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!(?error, "Telegraf: settings unreadable");
            return failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut hosts: HashMap<String, Option<TargetId>> = HashMap::new();
    let mut ready: Vec<Ready> = Vec::new();
    let mut total_samples = 0usize;
    let mut rejected = 0usize;
    let mut first_error: Option<String> = None;
    let mut unmatched: HashMap<String, u64> = HashMap::new();
    for (index, raw_line) in lines.iter().enumerate() {
        let mut reject = |why: String| {
            rejected += 1;
            first_error.get_or_insert_with(|| format!("line {}: {why}", index + 1));
        };
        let line = match parse_line(raw_line) {
            Ok(line) => line,
            Err(why) => {
                reject(why);
                continue;
            }
        };
        let Some(host) = ingest::host_of(&line).map(str::to_lowercase) else {
            reject("no host tag: remove omit_hostname from the Telegraf agent".into());
            continue;
        };
        let target = match hosts.get(&host) {
            Some(target) => *target,
            None => {
                let found = match ingest::resolve(&state.pool, &settings, &host).await {
                    Ok(found) => found,
                    Err(error) => {
                        tracing::error!(?error, "Telegraf: device lookup failed");
                        return failure(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Internal server error.",
                        );
                    }
                };
                hosts.insert(host.clone(), found);
                found
            }
        };
        let Some(target) = target else {
            *unmatched.entry(host.clone()).or_default() += 1;
            reject(format!(
                "no DumbMonit device for host \"{host}\": create one with this address or map \
                 the host in Settings, Telegraf"
            ));
            continue;
        };
        match ingest::convert(&line, precision, now_ms) {
            Converted::Samples(samples) => {
                total_samples += samples.len();
                if total_samples > ingest::MAX_SAMPLES {
                    return failure(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        format!(
                            "More than {} values in one request: lower metric_batch_size.",
                            ingest::MAX_SAMPLES
                        ),
                    );
                }
                ready.push(Ready { target, samples });
            }
            Converted::Rejected(why) => reject(why),
        }
    }
    for (host, count) in unmatched {
        ingest::note_unmatched(&host, count, now_ms);
    }

    let written = ready.len();
    let mut by_target: HashMap<TargetId, (Vec<dumbmonit_proto::Sample>, usize)> = HashMap::new();
    for item in ready {
        let entry = by_target.entry(item.target).or_default();
        entry.0.extend(item.samples);
        entry.1 += 1;
    }
    for (target_id, (mut samples, lines)) in by_target {
        let target = match crate::db::targets::get(&state.pool, &state.cipher, target_id).await {
            Ok(Some(target)) => target,
            Ok(None) => continue,
            Err(error) => {
                tracing::error!(?error, "Telegraf: device read failed");
                return failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
            }
        };
        ingest::forget_unmatched(&target.address);
        let base = target.base_labels();
        for sample in &mut samples {
            dumbmonit_proto::apply_identity(&base, &mut sample.labels);
        }
        state.sink.send(samples).await;
        activity::record(target_id, lines);
    }
    tracing::debug!(written, rejected, "Telegraf lines");

    match first_error {
        None => StatusCode::NO_CONTENT.into_response(),
        Some(first) => failure(
            StatusCode::BAD_REQUEST,
            format!(
                "partial write: {rejected} of {} lines rejected, {written} written ({first})",
                lines.len()
            ),
        ),
    }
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
    let actor = principal.label();
    let summary = format!("{} host mapping(s)", settings.hosts.len());
    audit::record(&state.pool, Some(&actor), "telegraf.hosts_updated", Some(&summary), ip).await;
    let unmatched = ingest::unmatched(&settings);
    Ok(Json(HostsView { hosts: settings.hosts, unmatched }))
}
