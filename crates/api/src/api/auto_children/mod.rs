//! Moniteurs enfants créés automatiquement, à la façon des prototypes d'hôtes
//! de Zabbix : un cluster Proxmox VE crée ses nœuds, qui rangent leurs VM et
//! leurs conteneurs ; un vCenter ses hôtes ESXi, qui rangent leurs VM ; un
//! Kubernetes ses nœuds ; un XCP-ng, un Hyper-V, un Nutanix ou un agent
//! (libvirt) leurs VM ; un NAS Synology, TrueNAS ou Unraid ses VM et ses
//! conteneurs.
//! Chacun reçoit le bon parent, et la suppression par dépendance des alertes
//! fait le reste : un nœud qui tombe ne fait pas sonner ses invités.
//!
//! - Désactivé par défaut, réglé par moniteur parent (`GET`/`PUT
//!   /api/targets/{id}/auto-children`) ;
//! - l'aperçu (`POST …/preview`) dit ce qui sera créé, lié, mis à jour ou
//!   retiré, sans rien écrire, et accepte des règles pas encore enregistrées ;
//! - la synchronisation tourne toutes les cinq minutes pour chaque parent
//!   actif, ou tout de suite (`POST …/sync`).
//!
//! **Aucun doublon** : voir [`plan`] pour le rapprochement avec les moniteurs
//! existants, [`apply`] pour les garanties de la base (clé d'origine unique),
//! et le verrou [`SYNC`] qui fait passer les synchronisations d'une instance
//! l'une après l'autre.

pub mod apply;
pub mod discover;
pub mod plan;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use self::discover::{ROOT_KINDS, Seen};
use self::plan::{Existing, Step};
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::Identity;
use crate::db;
use crate::db::auto_children::{self as store, Rules};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/targets/{id}/auto-children", get(get_settings).put(put_settings))
        .route("/targets/{id}/auto-children/preview", post(preview))
        .route("/targets/{id}/auto-children/sync", post(sync_now))
}

/// Une synchronisation à la fois : la tâche de fond et « Sync now » ne se
/// croisent jamais dans une instance. La base garde la même promesse entre
/// deux instances (clé d'origine unique).
static SYNC: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Période de la synchronisation de fond.
const PERIOD: Duration = Duration::from_secs(300);

/// Attente avant la première : les collecteurs ont fait une tournée.
const FIRST_DELAY: Duration = Duration::from_secs(90);

/// Synchronisation périodique de tous les parents actifs.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_DELAY).await;
        let mut ticker = tokio::time::interval(PERIOD);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(error) = sync_all(&state).await {
                warn!(error = %format!("{error:#}"), "automatic child monitors not synced");
            }
        }
    });
}

/// Ce qu'un aperçu ou une synchronisation rend.
#[derive(Debug, Serialize)]
pub struct Report {
    /// Faux : VictoriaMetrics n'a pas répondu ; rien n'a été lu ni changé.
    pub metrics_available: bool,
    /// Faux : le parent n'a rien publié (injoignable, pas encore collecté) ;
    /// aucun enfant n'est alors tenu pour disparu.
    pub observed: bool,
    pub steps: Vec<Step>,
    /// Ce que la synchronisation a fait ; absent d'un aperçu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<apply::Outcome>,
}

impl Report {
    fn unavailable() -> Self {
        Self { metrics_available: false, observed: false, steps: Vec::new(), outcome: None }
    }
}

/// Le réglage d'un parent, tel que l'interface le montre.
#[derive(Debug, Serialize)]
pub struct SettingsView {
    /// Ce type de moniteur sait-il créer des enfants ?
    pub supported: bool,
    pub enabled: bool,
    pub rules: Rules,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
    /// Moniteurs que ce parent a créés ou liés.
    pub children: usize,
}

#[derive(Debug, Deserialize)]
pub struct SettingsBody {
    pub enabled: bool,
    #[serde(default)]
    pub rules: Rules,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewBody {
    /// Règles à essayer avant de les enregistrer ; absentes : celles du parent.
    pub rules: Option<Rules>,
}

/// Le type du moniteur `id`, 404 s'il n'existe pas.
async fn kind_of(state: &AppState, id: TargetId) -> ApiResult<String> {
    let kind: Option<String> = db::query_scalar("SELECT kind FROM targets WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    kind.ok_or_else(|| ApiError::monitor_not_found(&id))
}

/// Le type du moniteur `id`, 400 s'il ne sait pas créer d'enfants.
async fn supported_kind(state: &AppState, id: TargetId) -> ApiResult<String> {
    let kind = kind_of(state, id).await?;
    if !ROOT_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "Monitors of type \"{kind}\" have no nodes or guests to create monitors for."
        )));
    }
    Ok(kind)
}

async fn view(state: &AppState, id: TargetId, kind: &str) -> ApiResult<SettingsView> {
    let settings = store::get(&state.pool, id).await?;
    let children = store::links(&state.pool)
        .await?
        .iter()
        .filter(|link| link.source_id == Some(id) && link.target_id.is_some())
        .count();
    let (enabled, rules, last_sync_at, last_error) = match settings {
        Some(s) => (s.enabled, s.rules, s.last_sync_at, s.last_error),
        None => (false, Rules::default(), None, None),
    };
    Ok(SettingsView {
        supported: ROOT_KINDS.contains(&kind),
        enabled,
        rules,
        last_sync_at,
        last_error,
        children,
    })
}

/// `GET /api/targets/{id}/auto-children`.
pub async fn get_settings(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<SettingsView>> {
    let kind = kind_of(&state, id).await?;
    Ok(Json(view(&state, id, &kind).await?))
}

/// `PUT /api/targets/{id}/auto-children` : active, désactive ou règle. Rien
/// n'est créé ici : l'aperçu d'abord, puis « Sync now » ou la tâche de fond.
/// Désactiver laisse les moniteurs déjà créés tels quels.
pub async fn put_settings(
    State(state): State<AppState>,
    Identity(who): Identity,
    ClientIp(ip): ClientIp,
    Path(id): Path<TargetId>,
    Json(body): Json<SettingsBody>,
) -> ApiResult<Json<SettingsView>> {
    let kind = supported_kind(&state, id).await?;
    let rules = body.rules.validated().map_err(ApiError::BadRequest)?;
    store::save(&state.pool, id, body.enabled, &rules).await?;
    let action = if body.enabled { "auto_children.enabled" } else { "auto_children.disabled" };
    let subject = format!("target {id}");
    audit::record(&state.pool, Some(&who.label()), action, Some(&subject), ip).await;
    Ok(Json(view(&state, id, &kind).await?))
}

/// `POST /api/targets/{id}/auto-children/preview` : ce qu'une synchronisation
/// ferait, avec les règles données ou celles du parent. N'écrit rien.
pub async fn preview(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
    Json(body): Json<PreviewBody>,
) -> ApiResult<Json<Report>> {
    let kind = supported_kind(&state, id).await?;
    let rules = match body.rules {
        Some(rules) => rules.validated().map_err(ApiError::BadRequest)?,
        None => store::get(&state.pool, id).await?.map(|s| s.rules).unwrap_or_default(),
    };
    let active = active_roots(&state).await?;
    let mut seen = match read_children(&state, &[(id, kind)]).await {
        Ok(seen) => seen,
        Err(error) => {
            warn!(target = id, error = %format!("{error:#}"), "child monitor preview: no metrics");
            return Ok(Json(Report::unavailable()));
        }
    };
    let seen = seen.remove(&id).unwrap_or_default();
    Ok(Json(run(&state, id, &rules, &seen, &active, false).await?))
}

/// `POST /api/targets/{id}/auto-children/sync` : synchronise tout de suite.
pub async fn sync_now(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<Report>> {
    let kind = supported_kind(&state, id).await?;
    let Some(settings) = store::get(&state.pool, id).await?.filter(|s| s.enabled) else {
        return Err(ApiError::Conflict(
            "Turn on automatic child monitors for this monitor first.".into(),
        ));
    };
    let _guard = SYNC.lock().await;
    let mut reports = sync_roots(&state, vec![(id, kind, settings.rules)]).await?;
    Ok(Json(reports.pop().unwrap_or_else(Report::unavailable)))
}

/// Synchronise tous les parents actifs.
pub async fn sync_all(state: &AppState) -> anyhow::Result<()> {
    let enabled: Vec<store::Settings> =
        store::list(&state.pool).await?.into_iter().filter(|s| s.enabled).collect();
    if enabled.is_empty() {
        return Ok(());
    }
    let _guard = SYNC.lock().await;
    let kinds: HashMap<TargetId, String> = load_targets(state)
        .await?
        .into_iter()
        .filter(|t| ROOT_KINDS.contains(&t.kind.as_str()))
        .map(|t| (t.id, t.kind))
        .collect();
    let roots = enabled
        .into_iter()
        .filter_map(|s| Some((s.target_id, kinds.get(&s.target_id)?.clone(), s.rules)))
        .collect();
    sync_roots(state, roots).await?;
    Ok(())
}

/// Synchronise ces parents, une seule lecture des mesures pour tous. À
/// appeler sous le verrou [`SYNC`].
async fn sync_roots(
    state: &AppState,
    roots: Vec<(TargetId, String, Rules)>,
) -> anyhow::Result<Vec<Report>> {
    let active = active_roots(state).await?;
    let wanted: Vec<(TargetId, String)> =
        roots.iter().map(|(id, kind, _)| (*id, kind.clone())).collect();
    let mut seen = match read_children(state, &wanted).await {
        Ok(seen) => seen,
        Err(error) => {
            // Sans mesures, rien n'est touché : surtout pas de faux disparus.
            warn!(error = %format!("{error:#}"), "automatic child monitors: no metrics");
            for (id, _, _) in &roots {
                store::record_sync(&state.pool, *id, Some("The metrics could not be read."))
                    .await?;
            }
            return Ok(roots.iter().map(|_| Report::unavailable()).collect());
        }
    };
    let mut reports = Vec::new();
    for (id, _, rules) in roots {
        let found = seen.remove(&id).unwrap_or_default();
        let report = run(state, id, &rules, &found, &active, true).await?;
        if let Some(outcome) = &report.outcome {
            let error = (!outcome.errors.is_empty()).then(|| outcome.errors.join("\n"));
            store::record_sync(&state.pool, id, error.as_deref()).await?;
            if !outcome.is_quiet() {
                info!(
                    target = id,
                    created = outcome.created,
                    linked = outcome.linked,
                    updated = outcome.updated,
                    marked = outcome.marked,
                    removed = outcome.removed,
                    released = outcome.released,
                    errors = outcome.errors.len(),
                    "automatic child monitors synced"
                );
            }
        }
        reports.push(report);
    }
    Ok(reports)
}

/// Le plan d'un parent, exécuté si `write`.
async fn run(
    state: &AppState,
    id: TargetId,
    rules: &Rules,
    seen: &Seen,
    active: &HashSet<TargetId>,
    write: bool,
) -> anyhow::Result<Report> {
    let targets = load_targets(state).await?;
    let Some(root) = targets.iter().find(|t| t.id == id) else {
        anyhow::bail!("monitor {id} no longer exists");
    };
    let links = store::links(&state.pool).await?;
    let neighbours = neighbours(state).await?;
    let ctx = plan::Context {
        root,
        rules,
        targets: &targets,
        links: &links,
        neighbours: &neighbours,
        active_roots: active,
        observed: seen.observed,
        now: Utc::now(),
    };
    let steps = plan::plan(&seen.items, &ctx);
    let outcome = if write {
        let exec = apply::Run {
            state,
            root,
            rules,
            links: links.iter().map(|link| (link.id, link)).collect(),
            targets: targets.iter().map(|t| (t.id, t)).collect(),
        };
        Some(apply::apply(&exec, &steps).await)
    } else {
        None
    };
    Ok(Report { metrics_available: true, observed: seen.observed, steps, outcome })
}

/// Les parents dont la synchronisation est active.
async fn active_roots(state: &AppState) -> anyhow::Result<HashSet<TargetId>> {
    let settings = store::list(&state.pool).await?;
    Ok(settings.into_iter().filter(|s| s.enabled).map(|s| s.target_id).collect())
}

/// Les enfants vus dans les mesures.
async fn read_children(
    state: &AppState,
    roots: &[(TargetId, String)],
) -> anyhow::Result<HashMap<TargetId, Seen>> {
    let series = state.victoria.query(&discover::query()).await?;
    // Facultatif : sans les dates, la première série lue donne l'hôte.
    let placements = match state.victoria.query(&discover::placement_query()).await {
        Ok(placements) => placements,
        Err(error) => {
            warn!(error = %format!("{error:#}"), "child monitors: placement dates unavailable");
            Vec::new()
        }
    };
    Ok(discover::parse_placed(&series, &placements, roots))
}

/// Les moniteurs, tels que le rapprochement les lit.
async fn load_targets(state: &AppState) -> anyhow::Result<Vec<Existing>> {
    let rows = db::query(
        "SELECT t.id AS id, t.name AS name, t.address AS address, t.kind AS kind,
                t.parent_id AS parent_id, t.via_agent AS via_agent, t.group_name AS group_name,
                t.client_id AS client_id, t.managed_by AS managed_by, t.enabled AS enabled,
                t.tags AS tags, h.hostname AS hostname
         FROM targets t LEFT JOIN agent_hosts h ON h.target_id = t.id
         ORDER BY t.id",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let tags: String = row.try_get("tags")?;
        let tags: BTreeMap<String, String> = serde_json::from_str(&tags).unwrap_or_default();
        out.push(Existing {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            address: row.try_get("address")?,
            kind: row.try_get("kind")?,
            parent_id: row.try_get("parent_id")?,
            via_agent: row.try_get("via_agent")?,
            group_name: row.try_get("group_name")?,
            client: row.try_get("client_id")?,
            managed: row.try_get::<Option<String>, _>("managed_by")?.is_some(),
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            hostname: row
                .try_get::<Option<String>, _>("hostname")?
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty()),
            mac: tags.get("mac").and_then(|mac| plan::normalize_mac(mac)),
        });
    }
    Ok(out)
}

/// Adresses IP de chaque adresse matérielle, d'après l'inventaire du réseau
/// (scans planifiés) : une VM sans agent s'y retrouve par sa MAC.
async fn neighbours(state: &AppState) -> anyhow::Result<HashMap<String, Vec<IpAddr>>> {
    let rows = db::query("SELECT mac, ip FROM netscan_devices WHERE mac IS NOT NULL")
        .fetch_all(&state.pool)
        .await?;
    let mut out: HashMap<String, Vec<IpAddr>> = HashMap::new();
    for row in &rows {
        let mac: Option<String> = row.try_get("mac")?;
        let ip: String = row.try_get("ip")?;
        let Some(mac) = mac.as_deref().and_then(plan::normalize_mac) else { continue };
        let Ok(ip) = ip.trim().parse::<IpAddr>() else { continue };
        let list = out.entry(mac).or_default();
        if !list.contains(&ip) {
            list.push(ip);
        }
    }
    Ok(out)
}
