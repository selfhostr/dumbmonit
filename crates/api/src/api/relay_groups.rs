//! Groupes de relais : plusieurs agents relais d'un site se partagent les
//! moniteurs qu'on confie au groupe (voir `collectors::relay_groups`).
//!
//! Composer un groupe décide quels relais reçoivent les identifiants déchiffrés
//! de quels équipements : comme le mode relais (`agent_trust.rs`), c'est un
//! geste de session d'administrateur, inscrit au journal d'audit. La lecture
//! est ouverte à toute session : le formulaire d'équipement propose les groupes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::clients;
use crate::auth::middleware::{AdminUser, Authenticated};
use crate::collectors::agent;
use crate::db;
use crate::db::relay_groups::{MAX_FAILOVER_SECS, MIN_FAILOVER_SECS};
use crate::state::AppState;

/// Longueur maximale du nom d'un groupe.
const MAX_NAME_CHARS: usize = 80;
/// Relais d'un groupe, au plus.
const MAX_MEMBERS: usize = 32;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/relay-groups", get(list).post(create))
        .route("/relay-groups/{id}", put(update).delete(remove))
}

/// État d'un relais du groupe, tel que l'interface l'affiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    /// Il est venu chercher ses sondes depuis moins que le délai de bascule.
    Online,
    /// Silencieux depuis plus que le délai : ses moniteurs sont passés aux autres.
    Offline,
    /// Il n'a pas déclaré le mode relais : il ne recevra rien.
    NotRelay,
    /// Il ne peut pas être de ce groupe (il se connecte par un autre relais,
    /// ou appartient à un autre client) : il ne recevra rien.
    Ineligible,
}

#[derive(Debug, Serialize)]
pub struct MemberView {
    pub agent_id: TargetId,
    pub name: String,
    pub site: Option<String>,
    pub status: MemberStatus,
    /// Moniteurs du groupe qu'il sonde en ce moment.
    pub monitors: usize,
}

#[derive(Debug, Serialize)]
pub struct RelayGroupView {
    pub id: i64,
    pub name: String,
    pub client_id: i64,
    pub failover_delay_secs: u64,
    pub members: Vec<MemberView>,
    /// Moniteurs confiés au groupe.
    pub monitors: usize,
    /// Parmi eux, ceux qu'aucun relais du groupe ne sonde (aucun disponible).
    pub unassigned: usize,
}

#[derive(Debug, Deserialize)]
pub struct RelayGroupPayload {
    pub name: String,
    /// Absent : deux minutes.
    #[serde(default)]
    pub failover_delay_secs: Option<u64>,
    #[serde(default)]
    pub members: Vec<TargetId>,
    /// Mode MSP : client du groupe. Absent : celui de ses relais, sinon le
    /// client par défaut.
    #[serde(default)]
    pub client_id: Option<i64>,
}

/// Ce qu'une demande valide donne à enregistrer.
struct Checked {
    name: String,
    delay: u64,
    members: Vec<TargetId>,
    client: i64,
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Relay group {id} not found."))
}

/// Un nom déjà pris chez ce client est une erreur de saisie, pas une panne.
fn name_conflict(error: anyhow::Error) -> ApiError {
    if db::is_unique_violation(&error) {
        ApiError::Conflict("A relay group with this name already exists.".into())
    } else {
        ApiError::Internal(error)
    }
}

/// Valide une demande. `group` : le groupe modifié (`None` à la création).
async fn check(
    state: &AppState,
    payload: RelayGroupPayload,
    group: Option<&db::relay_groups::RelayGroup>,
) -> ApiResult<Checked> {
    let name = payload.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("The group needs a name.".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::BadRequest(format!(
            "The group name must be at most {MAX_NAME_CHARS} characters."
        )));
    }
    let delay = payload
        .failover_delay_secs
        .or(group.map(|g| g.failover_delay_secs))
        .unwrap_or(db::relay_groups::DEFAULT_FAILOVER_SECS);
    if !(MIN_FAILOVER_SECS..=MAX_FAILOVER_SECS).contains(&delay) {
        return Err(ApiError::BadRequest(format!(
            "The failover delay must be between {MIN_FAILOVER_SECS} and {MAX_FAILOVER_SECS} \
             seconds."
        )));
    }
    let mut members = payload.members;
    members.sort_unstable();
    members.dedup();
    if members.len() > MAX_MEMBERS {
        return Err(ApiError::BadRequest(format!(
            "A relay group holds at most {MAX_MEMBERS} relays."
        )));
    }

    let mut member_client = None;
    for agent_id in &members {
        let row = db::query("SELECT name, kind, via_agent, client_id FROM targets WHERE id = ?")
            .bind(agent_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or_else(|| ApiError::BadRequest(format!("Relay agent {agent_id} not found.")))?;
        let name: String = row.try_get("name")?;
        let kind: String = row.try_get("kind")?;
        if kind != "agent" {
            return Err(ApiError::BadRequest(format!(
                "Monitor {agent_id} ({name}) is not an agent: only an agent can relay probes."
            )));
        }
        // Pas de relais en chaîne : un relais se connecte toujours en direct.
        if row.try_get::<Option<TargetId>, _>("via_agent")?.is_some() {
            return Err(ApiError::BadRequest(format!(
                "{name} connects through another relay: a relay always connects to this server \
                 directly, so it cannot join a relay group."
            )));
        }
        let client: i64 = row.try_get("client_id")?;
        match member_client {
            None => member_client = Some(client),
            Some(first) if first != client => {
                return Err(ApiError::BadRequest(
                    "The relays of a group must belong to the same client.".into(),
                ));
            }
            Some(_) => {}
        }
        if let Some(other) = db::relay_groups::group_of_member(&state.pool, *agent_id).await?
            && Some(other) != group.map(|g| g.id)
        {
            let other = db::relay_groups::get(&state.pool, other).await?;
            let other = other.map(|g| g.name).unwrap_or_default();
            return Err(ApiError::Conflict(format!(
                "{name} is already in the relay group \"{other}\": a relay belongs to one group."
            )));
        }
    }

    let client = match (member_client, payload.client_id, group) {
        (Some(theirs), Some(wanted), _) if theirs != wanted => {
            return Err(ApiError::BadRequest(
                "The relays of this group belong to another client.".into(),
            ));
        }
        (Some(theirs), _, _) => theirs,
        (None, Some(wanted), _) => wanted,
        (None, None, Some(group)) => group.client_id,
        (None, None, None) => clients::DEFAULT_CLIENT,
    };
    if !clients::exists(&state.pool, client).await? {
        return Err(ApiError::BadRequest("This client does not exist.".into()));
    }
    // Les moniteurs déjà confiés au groupe restent chez leur client : un groupe
    // ne passe pas à un autre client sous eux.
    if let Some(group) = group
        && group.client_id != client
    {
        let others: i64 = db::query_scalar(
            "SELECT COUNT(*) FROM relay_group_targets g JOIN targets t ON t.id = g.target_id
             WHERE g.group_id = ? AND t.client_id <> ?",
        )
        .bind(group.id)
        .bind(client)
        .fetch_one(&state.pool)
        .await?;
        if others > 0 {
            return Err(ApiError::BadRequest(
                "The monitors of this group belong to another client than these relays.".into(),
            ));
        }
    }
    Ok(Checked { name, delay, members, client })
}

/// Vues de tous les groupes, avec l'état de leurs relais.
async fn views(state: &AppState) -> ApiResult<Vec<RelayGroupView>> {
    let groups = db::relay_groups::list(&state.pool).await?;
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let hosts: HashMap<TargetId, (String, agent::HostInfo)> = agent::list_hosts(&state.pool)
        .await?
        .into_iter()
        .map(|(id, name, info)| (id, (name, info)))
        .collect();
    let names: HashMap<TargetId, String> =
        db::query_as::<(TargetId, String)>("SELECT id, name FROM targets WHERE kind = 'agent'")
            .fetch_all(&state.pool)
            .await?
            .into_iter()
            .collect();
    let eligible = db::relay_groups::eligible_members(&state.pool).await?;
    let routes = db::relay_groups::target_views(&state.pool).await?;
    let contacts = state.relay().contacts();
    let now = tokio::time::Instant::now();

    let mut monitors: HashMap<i64, usize> = HashMap::new();
    let mut unassigned: HashMap<i64, usize> = HashMap::new();
    let mut carried: HashMap<TargetId, usize> = HashMap::new();
    for view in routes.values() {
        *monitors.entry(view.group_id).or_default() += 1;
        match view.agent_id {
            Some(agent) => *carried.entry(agent).or_default() += 1,
            None => *unassigned.entry(view.group_id).or_default() += 1,
        }
    }

    Ok(groups
        .into_iter()
        .map(|group| {
            let delay = Duration::from_secs(group.failover_delay_secs.max(MIN_FAILOVER_SECS));
            let valid: HashSet<TargetId> =
                eligible.get(&group.id).into_iter().flatten().copied().collect();
            let members = group
                .members
                .iter()
                .map(|agent_id| {
                    let host = hosts.get(agent_id);
                    let relay = host.is_some_and(|(_, info)| info.relay);
                    let status = if !valid.contains(agent_id) {
                        MemberStatus::Ineligible
                    } else if !relay {
                        MemberStatus::NotRelay
                    } else if contacts
                        .get(agent_id)
                        .is_some_and(|seen| now.saturating_duration_since(*seen) <= delay)
                    {
                        MemberStatus::Online
                    } else {
                        MemberStatus::Offline
                    };
                    MemberView {
                        agent_id: *agent_id,
                        name: names
                            .get(agent_id)
                            .cloned()
                            .or_else(|| host.map(|(name, _)| name.clone()))
                            .unwrap_or_default(),
                        site: host.and_then(|(_, info)| {
                            info.site.clone().or_else(|| info.relay_wanted_site.clone())
                        }),
                        status,
                        monitors: carried.get(agent_id).copied().unwrap_or(0),
                    }
                })
                .collect();
            RelayGroupView {
                id: group.id,
                name: group.name,
                client_id: group.client_id,
                failover_delay_secs: group.failover_delay_secs,
                members,
                monitors: monitors.get(&group.id).copied().unwrap_or(0),
                unassigned: unassigned.get(&group.id).copied().unwrap_or(0),
            }
        })
        .collect())
}

async fn view(state: &AppState, id: i64) -> ApiResult<RelayGroupView> {
    views(state).await?.into_iter().find(|group| group.id == id).ok_or_else(|| not_found(id))
}

/// `GET /api/relay-groups` : les groupes, leurs relais et ce que chacun sonde.
pub async fn list(
    Authenticated(_): Authenticated,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<RelayGroupView>>> {
    Ok(Json(views(&state).await?))
}

/// `POST /api/relay-groups` : crée un groupe.
pub async fn create(
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Json(payload): Json<RelayGroupPayload>,
) -> ApiResult<(StatusCode, Json<RelayGroupView>)> {
    let checked = check(&state, payload, None).await?;
    let id = db::relay_groups::create(&state.pool, &checked.name, checked.client, checked.delay)
        .await
        .map_err(name_conflict)?;
    db::relay_groups::set_members(&state.pool, id, &checked.members).await?;
    let subject = format!("{id} ({}): {} relays", checked.name, checked.members.len());
    audit::record(&state.pool, Some(&me.username), "relay_group.created", Some(&subject), ip)
        .await;
    Ok((StatusCode::CREATED, Json(view(&state, id).await?)))
}

/// `PUT /api/relay-groups/{id}` : renomme le groupe, change son délai de
/// bascule et ses relais. Les moniteurs d'un relais retiré sont répartis sur
/// les autres au passage suivant (quinze secondes au plus).
pub async fn update(
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<RelayGroupPayload>,
) -> ApiResult<Json<RelayGroupView>> {
    let group = db::relay_groups::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let checked = check(&state, payload, Some(&group)).await?;
    db::relay_groups::update(&state.pool, id, &checked.name, checked.client, checked.delay)
        .await
        .map_err(name_conflict)?;
    db::relay_groups::set_members(&state.pool, id, &checked.members).await?;
    let subject = format!("{id} ({}): {} relays", checked.name, checked.members.len());
    audit::record(&state.pool, Some(&me.username), "relay_group.updated", Some(&subject), ip)
        .await;
    Ok(Json(view(&state, id).await?))
}

/// `DELETE /api/relay-groups/{id}` : refusé tant que des moniteurs lui sont
/// confiés — sans groupe, le serveur les sonderait lui-même, depuis un réseau
/// qui n'est pas le leur.
pub async fn remove(
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let group = db::relay_groups::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let count = db::relay_groups::target_counts(&state.pool).await?.get(&id).copied().unwrap_or(0);
    if count > 0 {
        return Err(ApiError::Conflict(format!(
            "{count} monitors go through this relay group: move them to a relay or to another \
             group first."
        )));
    }
    if !db::relay_groups::delete(&state.pool, id).await? {
        return Err(not_found(id));
    }
    let subject = format!("{id} ({})", group.name);
    audit::record(&state.pool, Some(&me.username), "relay_group.deleted", Some(&subject), ip)
        .await;
    Ok(StatusCode::NO_CONTENT)
}
