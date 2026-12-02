//! Sondes déléguées aux agents relais.
//!
//! Deux façades, comme pour les commandes (`agent_commands.rs`) :
//!
//! - [`agent_routes`] : ce que l'agent relais appelle, avec son jeton
//!   d'enregistrement et sa clé d'identité — jamais une session. À merger dans le
//!   routeur public, à côté de `/api/ingest`.
//! - [`ui_routes`] : la liste des agents capables de relayer, pour que le
//!   formulaire d'équipement propose « Reached through ».

use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use dumbmonit_proto::{
    AgentCommand, BacklogAck, MAX_BACKLOG_RESULTS, ProbeOutcome, RELAY_POLL_HOLD_SECS,
    RELAY_RESYNC_HEADER, RelayBacklog, RelayPlan, TargetId,
};
use serde::{Deserialize, Serialize};

use crate::agent_tls::AgentCert;
use crate::api::ApiResult;
use crate::api::agent_commands::Rejection;
use crate::collectors::agent::{self as agent};
use crate::collectors::relay::{self, JobResult};
use crate::db;
use crate::state::AppState;

/// Attente longue côté serveur. Sous le délai HTTP habituel d'un mandataire
/// (60 s), et sous celui du client de l'agent.
const HOLD: Duration = Duration::from_secs(RELAY_POLL_HOLD_SECS);

// ------------------------------------------------------------- agent side

#[derive(Debug, Deserialize)]
pub struct KeyQuery {
    #[serde(default)]
    key: String,
    /// Attente maximale demandée par l'agent, en secondes ; bornée par [`HOLD`].
    /// Zéro pour un simple coup d'œil (tests, `--once`).
    #[serde(default)]
    wait: Option<u64>,
}

pub fn agent_routes() -> Router<AppState> {
    Router::new()
        .route("/agent/relay", get(pending))
        // Attention à l'ordre : la route fixe du compte rendu de découverte
        // d'abord, pour qu'elle ne soit pas happée par `{id}`.
        .route("/agent/relay/discovery/{id}", post(discovery_report))
        // Relais hors ligne : le planning qu'il garde, le rattrapage qu'il
        // renvoie. Routes fixes, prioritaires sur `{id}`.
        .route("/agent/relay/plan", get(plan))
        .route("/agent/relay/backlog", post(backlog))
        .route("/agent/relay/{id}", post(report))
}

/// Vérifie le jeton, le secret de liaison et la clé ; renvoie la cible de l'agent.
///
/// Exactement le même contrôle que le canal de commandes, et pour la même
/// raison : les sondes déléguées portent les identifiants des équipements d'un
/// site, et une machine ne doit pas pouvoir prendre celles d'une autre.
async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    key: &str,
    cert: Option<&AgentCert>,
) -> Result<(i64, TargetId), Rejection> {
    crate::api::agent_commands::authenticate(state, headers, key, cert).await
}

/// `GET /api/agent/relay?key=…&wait=…` : les sondes qui attendent cet agent.
///
/// La réponse est retenue jusqu'à `wait` secondes s'il n'y a rien à donner :
/// l'agent renvoie aussitôt une nouvelle demande, et une sonde échue est
/// remise en quelques millisecondes sans que le serveur ne soit martelé.
///
/// Quand le réglage du relais vient de changer dans l'interface, l'attente
/// est rendue aussitôt avec l'en-tête [`RELAY_RESYNC_HEADER`] : le relais
/// envoie alors un lot, dont l'accusé porte le nouveau réglage.
async fn pending(
    State(state): State<AppState>,
    headers: HeaderMap,
    cert: Option<Extension<AgentCert>>,
    Query(query): Query<KeyQuery>,
) -> Result<(HeaderMap, Json<Vec<AgentCommand>>), Rejection> {
    let (token_id, agent_id) = authenticate(&state, &headers, &query.key, cert.as_deref()).await?;
    match state.relay().note_poll(agent_id, tokio::time::Instant::now()) {
        relay::PollGap::First => tracing::info!(agent = agent_id, "relay agent connected"),
        relay::PollGap::Back(gap) => {
            tracing::info!(agent = agent_id, absent_s = gap.as_secs(), "relay agent reconnected")
        }
        relay::PollGap::Regular => {}
    }
    // Les balayages de découverte confiés à cet agent passent par le même
    // canal ; servis sans attente (ils sont prêts dès la création).
    let mut discovery = state.discovery().take_commands(agent_id);
    let hold = if discovery.is_empty() {
        query.wait.map_or(HOLD, |secs| Duration::from_secs(secs).min(HOLD))
    } else {
        Duration::ZERO
    };
    let mut jobs = state.relay().take(agent_id, hold).await;
    jobs.append(&mut discovery);
    agent::touch_token(&state.pool, token_id).await?;
    let mut answer = HeaderMap::new();
    if state.relay().take_resync(agent_id) {
        answer.insert(RELAY_RESYNC_HEADER, HeaderValue::from_static("1"));
    }
    Ok((answer, Json(jobs)))
}

/// `POST /api/agent/relay/{id}?key=…` : mesures et verdict d'une sonde.
///
/// Le corps peut être volumineux (un hyperviseur chargé produit des milliers
/// d'échantillons) : la limite de corps est relevée par l'appelant, comme pour
/// l'ingestion.
async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    cert: Option<Extension<AgentCert>>,
    Path(id): Path<i64>,
    Query(query): Query<KeyQuery>,
    Json(outcome): Json<ProbeOutcome>,
) -> Result<StatusCode, Rejection> {
    let (_, agent_id) = authenticate(&state, &headers, &query.key, cert.as_deref()).await?;
    let Some(job) = state.relay().complete(agent_id, id) else {
        // Pas une sonde connue : peut-être un agent trop ancien à qui on a confié
        // un balayage de découverte et qui l'a rendu en erreur sur cette route
        // au lieu de la route dédiée. On fait alors échouer le balayage avec un
        // message clair plutôt que de l'attendre jusqu'à son échéance.
        if state.discovery().fail_too_old(agent_id, id) {
            return Ok(StatusCode::NO_CONTENT);
        }
        // Échue entre-temps, ou jamais confiée à cet agent : le résultat est
        // simplement ignoré, la prochaine interrogation repartira normalement.
        return Err(Rejection::not_found("Probe not found for this machine (expired?)."));
    };
    relay::settle(&state, job, JobResult::Done(outcome)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/agent/relay/plan` : le planning des sondes de ce relais, qu'il
/// garde chiffré pour sonder seul pendant une coupure du lien.
///
/// Les identifiants des équipements y figurent, comme dans chaque sonde : même
/// contrôle d'identité que la demande de sondes.
async fn plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    cert: Option<Extension<AgentCert>>,
    Query(query): Query<KeyQuery>,
) -> Result<Json<RelayPlan>, Rejection> {
    let (token_id, agent_id) = authenticate(&state, &headers, &query.key, cert.as_deref()).await?;
    let plan = relay::plan_for(&state, agent_id).await?;
    agent::touch_token(&state.pool, token_id).await?;
    tracing::debug!(agent = agent_id, probes = plan.probes.len(), "relay plan handed out");
    Ok(Json(plan))
}

/// `POST /api/agent/relay/backlog` : résultats obtenus par le relais pendant une
/// coupure, renvoyés par lots avec leurs horodatages d'origine. Un lot déjà
/// reçu est écarté sur ses numéros de séquence (voir
/// [`relay::ingest_backlog`]).
async fn backlog(
    State(state): State<AppState>,
    headers: HeaderMap,
    cert: Option<Extension<AgentCert>>,
    Query(query): Query<KeyQuery>,
    Json(backlog): Json<RelayBacklog>,
) -> Result<Json<BacklogAck>, Rejection> {
    let (_, agent_id) = authenticate(&state, &headers, &query.key, cert.as_deref()).await?;
    if backlog.results.len() > MAX_BACKLOG_RESULTS {
        return Err(agent::IngestError::BadRequest(format!(
            "At most {MAX_BACKLOG_RESULTS} results per catch-up batch."
        ))
        .into());
    }
    Ok(Json(relay::ingest_backlog(&state, agent_id, backlog).await?))
}

/// `POST /api/agent/relay/discovery/{id}?key=…` : compte rendu progressif d'un
/// balayage de découverte confié à cet agent relais.
///
/// `204` : continuer. `410 Gone` : le balayage a été annulé ou n'existe plus,
/// l'agent doit s'arrêter.
async fn discovery_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    cert: Option<Extension<AgentCert>>,
    Path(id): Path<i64>,
    Query(query): Query<KeyQuery>,
    Json(mut report): Json<dumbmonit_proto::DiscoveryReport>,
) -> Result<StatusCode, Rejection> {
    let (_, agent_id) = authenticate(&state, &headers, &query.key, cert.as_deref()).await?;
    crate::api::discovery::annotate_agent_hosts(&state, &mut report.hosts).await;
    if state.discovery().apply_report(agent_id, id, report) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Rejection::gone("This discovery scan is no longer running."))
    }
}

// ---------------------------------------------------------------- UI side

pub fn ui_routes() -> Router<AppState> {
    Router::new().route("/relays", get(list)).route("/relays/kinds", get(kinds))
}

/// Types qu'un agent relais sait interroger : ceux de son registre
/// (`Registry::remote`, le même que celui de l'agent), plus la sauvegarde de
/// configuration, qu'il mène à part. Calculé une fois.
static RELAY_KINDS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut kinds: Vec<String> = dumbmonit_collectors::Registry::remote(Duration::from_secs(10))
        .kinds()
        .iter()
        .map(|kind| kind.to_string())
        .collect();
    kinds.push(dumbmonit_collectors::netconfig::KIND.to_string());
    kinds.sort();
    kinds.dedup();
    kinds
});

/// Vrai si un équipement de ce type peut être interrogé par un agent relais.
/// Les paquets d'intégration (`pack.*`) aussi : leur YAML voyage avec la sonde.
pub fn relayable(kind: &str) -> bool {
    RELAY_KINDS.iter().any(|known| known == kind) || dumbmonit_pack::id_from_kind(kind).is_some()
}

/// `GET /api/relays/kinds` : les types qu'on peut faire passer par un relais.
/// Les formulaires d'ajout n'offrent le choix du relais que pour eux.
pub async fn kinds() -> Json<Vec<String>> {
    Json(RELAY_KINDS.clone())
}

/// Un agent tel que le formulaire d'équipement le propose comme relais.
#[derive(Debug, Serialize)]
pub struct RelayView {
    /// Identifiant de la cible « agent ».
    pub id: TargetId,
    pub name: String,
    pub site: Option<String>,
    /// Vrai si l'agent a déclaré `relay: true` à son dernier lot. Un agent
    /// choisi comme relais sans l'avoir déclaré ne viendra jamais chercher les
    /// sondes : l'interface le signale plutôt que de l'interdire.
    pub relay: bool,
    pub last_seen_at: Option<String>,
    /// Nombre d'équipements qui passent par cet agent.
    pub relayed: usize,
    /// Passerelle des agents du site : port demandé (`None` : fermée), port
    /// sur lequel le relais écoute vraiment, adresse vue du site.
    pub gateway_wanted: Option<u16>,
    pub gateway_port: Option<u16>,
    pub gateway_host: Option<String>,
    /// Client (MSP) de l'agent : un relais ne sert que les machines du sien.
    pub client_id: Option<i64>,
}

/// `GET /api/relays` : toutes les machines à agent, avec ce qu'elles relaient.
///
/// Les agents qui n'ont pas déclaré `relay: true` sont inclus, marqués : on peut
/// vouloir préparer les équipements avant de reconfigurer l'agent.
pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<RelayView>>> {
    let hosts = agent::list_hosts(&state.pool).await?;
    let counts = db::targets::relayed_counts(&state.pool).await?;
    let owners = crate::auth::clients::target_clients(&state.pool).await?;
    let mut views: Vec<RelayView> = hosts
        .into_iter()
        .map(|(target_id, name, info)| RelayView {
            id: target_id,
            name,
            site: info.site.or(info.relay_wanted_site),
            relay: info.relay,
            last_seen_at: info.last_seen_at,
            relayed: counts.get(&target_id).copied().unwrap_or(0),
            gateway_wanted: info.relay_gateway_wanted,
            gateway_port: info.relay_gateway_port,
            gateway_host: info.relay_gateway_host,
            client_id: owners.get(&target_id).copied(),
        })
        .collect();
    // Les relais déclarés d'abord, puis par nom : c'est l'ordre du menu.
    views.sort_by(|a, b| b.relay.cmp(&a.relay).then_with(|| a.name.cmp(&b.name)));
    Ok(Json(views))
}
