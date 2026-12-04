//! Scénarios de navigateur (`crate::browser`) : jouer maintenant, essayer un
//! scénario du formulaire, lire le dernier passage et sa capture.
//!
//! Un passage qui échoue n'est pas une erreur HTTP : la réponse est toujours
//! la même forme ([`RunView`]), son `error` dit ce qui s'est passé. Les
//! erreurs du conteneur (`assertion`, `navigation`, `timeout`, `blocked`)
//! côtoient celles du serveur (`config`, `unreachable`, `error`). Une cible
//! qui n'est pas de type `browser` répond 404, comme une cible inexistante.

use std::collections::BTreeMap;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dumbmonit_proto::{Credential, CredentialInput, ProbeError, Target, TargetId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{ApiError, ApiResult};
use crate::browser::client::{Blocked, Priority, RunError, StepResult};
use crate::browser::{self, BrowserCollector, Context, RunResult, TestRequest, store};
use crate::db;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/targets/{id}/browser/run", post(run))
        .route("/targets/{id}/browser/last", get(last))
        .route("/targets/{id}/browser/screenshot", get(screenshot))
        .route("/browser/test", post(test))
}

/// Capture renvoyée en ligne par l'essai d'un scénario non enregistré.
#[derive(Serialize)]
struct InlineShot {
    mime: String,
    base64: String,
}

/// Réponse de `…/browser/run` et `/browser/test`.
#[derive(Serialize)]
struct RunView {
    ok: bool,
    ran_at: String,
    duration_ms: u64,
    failed_step: Option<u32>,
    error: Option<RunError>,
    steps: Vec<StepResult>,
    blocked_requests: Vec<Blocked>,
    final_url: Option<String>,
    has_screenshot: bool,
    /// Essai seulement : la capture, qui n'est pas rangée.
    #[serde(skip_serializing_if = "Option::is_none")]
    screenshot: Option<InlineShot>,
}

impl RunView {
    fn from_run(run: RunResult, inline: bool) -> Self {
        let screenshot = run
            .screenshot
            .filter(|_| inline)
            .map(|shot| InlineShot { mime: shot.mime, base64: BASE64.encode(shot.bytes) });
        Self {
            ok: run.ok,
            ran_at: run.ran_at,
            duration_ms: run.duration_ms,
            failed_step: run.failed_step,
            error: run.error,
            steps: run.steps,
            blocked_requests: run.blocked_requests,
            final_url: run.final_url,
            has_screenshot: run.has_screenshot,
            screenshot,
        }
    }

    /// Rien n'a été joué : réglage refusé, conteneur absent, délai.
    fn refused(error: &ProbeError) -> Self {
        let kind = match error {
            ProbeError::Config(_) => "config",
            ProbeError::Timeout(_) => "timeout",
            ProbeError::Unreachable(_) => "unreachable",
            _ => "error",
        };
        let message = match error {
            ProbeError::Config(message) | ProbeError::Unreachable(message) => message.clone(),
            other => other.to_string(),
        };
        Self {
            ok: false,
            ran_at: db::now(),
            duration_ms: 0,
            failed_step: None,
            error: Some(RunError { kind: kind.into(), message }),
            steps: Vec::new(),
            blocked_requests: Vec::new(),
            final_url: None,
            has_screenshot: false,
            screenshot: None,
        }
    }

    fn of(outcome: Result<RunResult, ProbeError>, inline: bool) -> Self {
        match outcome {
            Ok(run) => Self::from_run(run, inline),
            Err(error) => Self::refused(&error),
        }
    }
}

/// `POST /api/targets/{id}/browser/run` : jouer le scénario enregistré
/// maintenant. Le passage est rangé comme un passage planifié.
async fn run(State(state): State<AppState>, Path(id): Path<TargetId>) -> ApiResult<Json<RunView>> {
    let target = load(&state, id).await?;
    let collector = BrowserCollector::new(Context::from_state(&state));
    Ok(Json(RunView::of(collector.run_once(&target, Priority::Manual).await, false)))
}

/// `GET /api/targets/{id}/browser/last` : le dernier passage, `null` avant le
/// premier.
async fn last(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<Option<store::LastRun>>> {
    load(&state, id).await?;
    Ok(Json(store::last(&state.pool, id).await?))
}

/// `GET /api/targets/{id}/browser/screenshot` : la capture du dernier échec.
async fn screenshot(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Response> {
    load(&state, id).await?;
    let (mime, image) = store::screenshot(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::NotFound("No screenshot for this monitor.".into()))?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(image))
        .map_err(|error| ApiError::Internal(error.into()))
}

/// Corps de `POST /api/browser/test`.
#[derive(Deserialize)]
struct TestBody {
    address: String,
    /// Les étapes, tableau JSON (pas un texte).
    steps: Value,
    /// Absent avec `target_id` : l'identifiant enregistré de cette cible.
    #[serde(default)]
    credential: Option<CredentialInput>,
    /// Les autres options du formulaire, sous leurs clés d'étiquette.
    #[serde(default)]
    options: BTreeMap<String, Value>,
    /// La cible en cours de modification.
    #[serde(default)]
    target_id: Option<TargetId>,
}

/// Options du formulaire en étiquettes : texte, nombre ou booléen.
fn tags_of(options: BTreeMap<String, Value>) -> ApiResult<BTreeMap<String, String>> {
    let mut tags = BTreeMap::new();
    for (key, value) in options {
        let text = match value {
            Value::Null => continue,
            Value::String(text) => text,
            Value::Bool(flag) => flag.to_string(),
            Value::Number(number) => number.to_string(),
            _ => return Err(ApiError::BadRequest(format!("Option \"{key}\" must be a value."))),
        };
        if key != "steps" {
            tags.insert(key, text);
        }
    }
    Ok(tags)
}

/// `POST /api/browser/test` : jouer un scénario du formulaire, sans
/// l'enregistrer ni ranger son résultat. La capture revient en ligne.
///
/// Un secret enregistré (identifiant absent, ou champs secrets laissés vides)
/// n'est repris que si l'adresse, les étapes, `insecure_tls` et
/// `allow_private_targets` sont ceux de la cible : comme pour une
/// modification, il ne part jamais vers une destination qu'il n'a pas connue
/// sans être ressaisi.
async fn test(
    State(state): State<AppState>,
    Json(body): Json<TestBody>,
) -> ApiResult<Json<RunView>> {
    let saved = match body.target_id {
        Some(id) => Some(load(&state, id).await?),
        None => None,
    };
    let options = tags_of(body.options)?;
    let (credential, reused) = match body.credential {
        Some(input) => {
            let resolved = input
                .resolve(saved.as_ref().map(|target| &target.credential))
                .map_err(|error| ApiError::BadRequest(format!("Credential: {error}")))?;
            (resolved.credential, resolved.reused_secret)
        }
        None => match &saved {
            Some(target) => (target.credential.clone(), true),
            None => (Credential::None, false),
        },
    };
    if reused && let Some(before) = &saved {
        check_destination(before, &body.address, &body.steps, &options)?;
    }
    let request = TestRequest {
        address: body.address.trim().to_string(),
        steps: body.steps,
        credential,
        options,
        target_id: body.target_id,
    };
    let outcome = browser::test_run(Context::from_state(&state), request).await;
    Ok(Json(RunView::of(outcome, true)))
}

/// Refuse de reprendre un secret enregistré pour une autre destination.
fn check_destination(
    before: &Target,
    address: &str,
    steps: &Value,
    options: &BTreeMap<String, String>,
) -> ApiResult<()> {
    if !before.credential.has_secret() {
        return Ok(());
    }
    let saved_steps: Option<Value> =
        before.tags.get("steps").and_then(|raw| serde_json::from_str(raw).ok());
    let moved = before.address.trim() != address.trim()
        || saved_steps.as_ref() != Some(steps)
        || ["insecure_tls", "allow_private_targets"]
            .iter()
            .any(|key| on(before.tags.get(*key)) != on(options.get(*key)));
    if moved {
        return Err(ApiError::BadRequest(
            "Re-enter the credential to test a changed address, changed steps or changed \
             network settings: a stored secret is never sent to a new destination."
                .into(),
        ));
    }
    Ok(())
}

/// Une option booléenne : absente vaut faux.
fn on(value: Option<&String>) -> bool {
    value.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on")
    })
}

async fn load(state: &AppState, id: TargetId) -> ApiResult<Target> {
    let not_found = || ApiError::NotFound(format!("Browser monitor {id} not found."));
    let target = db::targets::get(&state.pool, &state.cipher, id).await?.ok_or_else(not_found)?;
    if target.kind != browser::KIND {
        return Err(not_found());
    }
    Ok(target)
}
