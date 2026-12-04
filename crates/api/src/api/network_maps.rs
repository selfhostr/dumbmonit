//! Cartes réseau dessinées : plusieurs cartes nommées, des nœuds posés à la
//! main, une image de fond facultative (voir [`crate::web::network_maps`]).
//!
//! Seul le dessin est stocké. `GET /network-maps/{id}/view` assemble tout ce
//! qu'il faut pour l'afficher : les nœuds et les liens de la topologie qui
//! tombent sur la carte, avec le trafic des ports (weathermap) que
//! `topology_traffic` joint déjà aux liens. L'état de chaque équipement, lui,
//! vient des listes d'équipements et d'alertes que l'interface lit de toute
//! façon : le mode mural n'a donc besoin que de cette route et de celle du fond.
//!
//! La lecture est ouverte à tous les rôles ; un compte restreint par ses
//! équipes ne voit que les nœuds de ses équipements. L'écriture est réservée à
//! l'administrateur.

use std::collections::{HashMap, HashSet};

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::topology::{self, EdgeView, NodeView};
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{AdminIdentity, Identity};
use crate::auth::teams::TeamAccess;
use crate::state::AppState;
use crate::web::network_maps::{
    self as store, DEFAULT_HEIGHT, DEFAULT_WIDTH, LINKS_ALL, MAX_BACKGROUND_BYTES, MAX_MAPS,
    MAX_NAME_CHARS, MapDetail, MapInput, MapSummary, NETWORK_SOURCES, NetworkMapDoc, Placed,
};

/// Corps d'un dépôt de fond ou d'un import : l'image, en base64, plus un peu.
const MAX_UPLOAD_BODY: usize = MAX_BACKGROUND_BYTES * 4 / 3 + 256 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/network-maps", get(list).post(create))
        .route("/network-maps/import", post(import).layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY)))
        .route("/network-maps/{id}", get(detail).put(update).delete(remove))
        .route("/network-maps/{id}/view", get(view))
        .route("/network-maps/{id}/export", get(export))
        .route(
            "/network-maps/{id}/background",
            put(upload_background)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY))
                .get(background)
                .delete(remove_background),
        )
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Network map {id} not found."))
}

fn bad(why: String) -> ApiError {
    ApiError::BadRequest(why)
}

fn name_taken(name: &str) -> ApiError {
    ApiError::Conflict(format!("A map named \"{name}\" already exists."))
}

// ---------------------------------------------------------------- lecture

/// `GET /api/network-maps` : les cartes, sans leur dessin.
pub async fn list(
    State(state): State<AppState>,
    _who: Identity,
) -> ApiResult<Json<Vec<MapSummary>>> {
    Ok(Json(store::list(&state.pool).await?))
}

/// `GET /api/network-maps/{id}` : la carte et la position de ses nœuds. Un
/// compte restreint par ses équipes n'y voit que celles de ses équipements.
pub async fn detail(
    State(state): State<AppState>,
    TeamAccess(access): TeamAccess,
    Path(id): Path<i64>,
) -> ApiResult<Json<MapDetail>> {
    let mut detail = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    if let Some(visible) = access.visible_targets(&state.pool).await? {
        detail.nodes.retain(|p| {
            crate::web::topology_edits::parse_node(&p.node)
                .is_some_and(|n| visible.contains(&n.host()))
        });
    }
    Ok(Json(detail))
}

/// Ce qu'il faut pour dessiner une carte.
#[derive(Debug, Serialize)]
pub struct MapView {
    pub map: MapSummary,
    /// Nœuds posés qui existent dans la topologie, avec leur position.
    pub placed: Vec<Placed>,
    pub nodes: Vec<NodeView>,
    /// Liens entre deux nœuds posés, trafic des ports compris.
    pub edges: Vec<EdgeView>,
    /// Nœuds posés que la topologie ne connaît plus (invité supprimé…). Vide
    /// pour un compte restreint par ses équipes.
    pub missing: Vec<String>,
    /// Faux quand VictoriaMetrics n'a pas répondu : liens et débits manquent.
    pub metrics_available: bool,
}

/// `GET /api/network-maps/{id}/view` : lecture seule, ouverte au mode mural.
pub async fn view(
    State(state): State<AppState>,
    TeamAccess(access): TeamAccess,
    Path(id): Path<i64>,
) -> ApiResult<Json<MapView>> {
    let detail = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let mut full = topology::compute(&state).await?;
    let visible = access.visible_targets(&state.pool).await?;
    if let Some(visible) = &visible {
        topology::restrict(&mut full.nodes, &mut full.edges, visible);
    }
    let positions: HashMap<&str, &Placed> =
        detail.nodes.iter().map(|p| (p.node.as_str(), p)).collect();
    let nodes: Vec<NodeView> =
        full.nodes.into_iter().filter(|n| positions.contains_key(n.id.as_str())).collect();
    let shown: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let all_links = detail.summary.links == LINKS_ALL;
    let edges: Vec<EdgeView> = full
        .edges
        .into_iter()
        .filter(|e| {
            shown.contains(e.from.as_str())
                && shown.contains(e.to.as_str())
                && (all_links || NETWORK_SOURCES.contains(&e.source))
        })
        .collect();
    let placed: Vec<Placed> =
        detail.nodes.iter().filter(|p| shown.contains(p.node.as_str())).cloned().collect();
    let missing = if visible.is_some() {
        Vec::new()
    } else {
        detail
            .nodes
            .iter()
            .filter(|p| !shown.contains(p.node.as_str()))
            .map(|p| p.node.clone())
            .collect()
    };
    Ok(Json(MapView {
        map: detail.summary,
        placed,
        nodes,
        edges,
        missing,
        metrics_available: full.metrics_available,
    }))
}

// --------------------------------------------------------------- écriture

#[derive(Debug, Deserialize)]
pub struct CreatePayload {
    pub name: String,
    pub links: Option<String>,
    pub nodes: Option<Vec<Placed>>,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePayload {
    pub name: Option<String>,
    pub links: Option<String>,
    /// Remplace tous les nœuds posés ; absent, ils restent.
    pub nodes: Option<Vec<Placed>>,
}

fn checked_links(links: Option<String>, default: &str) -> ApiResult<String> {
    let links = links.unwrap_or_else(|| default.to_string());
    if store::valid_links(&links) {
        Ok(links)
    } else {
        Err(bad("The links must be \"network\" or \"all\".".into()))
    }
}

async fn checked_nodes(state: &AppState, nodes: &[Placed]) -> ApiResult<Vec<Placed>> {
    let nodes = store::validate_nodes(nodes).map_err(bad)?;
    let missing = store::missing_hosts(&state.pool, &nodes).await?;
    if let Some(first) = missing.first() {
        return Err(bad(format!("The device of \"{first}\" does not exist.")));
    }
    Ok(nodes)
}

/// `POST /api/network-maps`
pub async fn create(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<CreatePayload>,
) -> ApiResult<(StatusCode, Json<MapDetail>)> {
    let name = store::validate_name(&payload.name).map_err(bad)?;
    let links = checked_links(payload.links, store::LINKS_NETWORK)?;
    let nodes = checked_nodes(&state, payload.nodes.as_deref().unwrap_or_default()).await?;
    if store::count(&state.pool).await? >= MAX_MAPS {
        return Err(ApiError::Conflict(format!(
            "At most {MAX_MAPS} maps are kept: delete one first."
        )));
    }
    let input =
        MapInput { name: name.clone(), width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT, links, nodes };
    let author = principal.label();
    let id = persist_new(&state, &input, None, &author).await.map_err(|error| {
        if crate::db::is_unique_violation(&error) { name_taken(&name) } else { error.into() }
    })?;
    audit::record(&state.pool, Some(&author), "network_map.created", Some(&id.to_string()), ip)
        .await;
    let created = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Écrit une carte neuve (et son fond) en une transaction.
async fn persist_new(
    state: &AppState,
    input: &MapInput,
    background: Option<(&str, &[u8])>,
    author: &str,
) -> anyhow::Result<i64> {
    let mut tx = state.pool.begin().await?;
    let id = store::insert(&mut tx, input, author).await?;
    if let Some((kind, bytes)) = background {
        store::set_background(&mut tx, id, kind, bytes, input.width, input.height).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// `PUT /api/network-maps/{id}` : renomme, change les liens tracés, remplace
/// les nœuds posés. Ce qui manque du corps reste tel quel.
pub async fn update(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<UpdatePayload>,
) -> ApiResult<Json<MapDetail>> {
    let existing = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let name = match &payload.name {
        Some(name) => store::validate_name(name).map_err(bad)?,
        None => existing.summary.name.clone(),
    };
    let links = checked_links(payload.links, &existing.summary.links)?;
    let nodes = match &payload.nodes {
        Some(nodes) => checked_nodes(&state, nodes).await?,
        None => existing.nodes.clone(),
    };
    let input = MapInput {
        name: name.clone(),
        width: existing.summary.width,
        height: existing.summary.height,
        links,
        nodes,
    };
    let saved = async {
        let mut tx = state.pool.begin().await?;
        let found = store::replace(&mut tx, id, &input).await?;
        tx.commit().await?;
        anyhow::Ok(found)
    }
    .await
    .map_err(|error| {
        if crate::db::is_unique_violation(&error) { name_taken(&name) } else { error.into() }
    })?;
    if !saved {
        return Err(not_found(id));
    }
    let author = principal.label();
    audit::record(&state.pool, Some(&author), "network_map.updated", Some(&id.to_string()), ip)
        .await;
    Ok(Json(store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?))
}

/// `DELETE /api/network-maps/{id}`
pub async fn remove(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !store::delete(&state.pool, id).await? {
        return Err(not_found(id));
    }
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "network_map.deleted",
        Some(&id.to_string()),
        ip,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------- fond

#[derive(Debug, Deserialize)]
pub struct BackgroundPayload {
    /// Contenu du fichier en base64 (standard, avec ou sans préfixe `data:`).
    pub data: String,
    /// Dimensions de l'image en pixels : elles fixent le rapport du plan.
    pub width: i64,
    pub height: i64,
}

fn decode_image(raw: &str) -> ApiResult<Vec<u8>> {
    use base64::Engine as _;
    let raw = raw.trim();
    let encoded = match raw.split_once(',') {
        Some((prefix, rest)) if prefix.starts_with("data:") => rest,
        _ => raw,
    };
    if encoded.len() > MAX_BACKGROUND_BYTES * 4 / 3 + 8 {
        return Err(bad(store::too_large()));
    }
    base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| bad("The image could not be read (invalid base64).".into()))
}

/// `PUT /api/network-maps/{id}/background` : PNG, JPEG ou WebP reconnu à sa
/// signature (jamais au nom ni au type annoncé), 2 Mio au plus.
pub async fn upload_background(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<BackgroundPayload>,
) -> ApiResult<Json<MapDetail>> {
    store::validate_dimensions(payload.width, payload.height).map_err(bad)?;
    let bytes = decode_image(&payload.data)?;
    if bytes.is_empty() {
        return Err(bad("The image is empty.".into()));
    }
    if bytes.len() > MAX_BACKGROUND_BYTES {
        return Err(bad(store::too_large()));
    }
    let kind = store::sniff_image(&bytes)
        .ok_or_else(|| bad("The background must be a PNG, JPEG or WebP image.".into()))?;
    let mut tx = state.pool.begin().await.map_err(anyhow::Error::from)?;
    let found =
        store::set_background(&mut tx, id, kind, &bytes, payload.width, payload.height).await?;
    if !found {
        return Err(not_found(id));
    }
    tx.commit().await.map_err(anyhow::Error::from)?;
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "network_map.background",
        Some(&id.to_string()),
        ip,
    )
    .await;
    tracing::info!(map = id, kind, size = bytes.len(), "network map background stored");
    Ok(Json(store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?))
}

/// `GET /api/network-maps/{id}/background` : l'image, avec le type relu de sa
/// signature. Lisible du mode mural.
pub async fn background(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let none = || ApiError::NotFound("This map has no background.".into());
    let (kind, bytes) = store::background(&state.pool, id).await?.ok_or_else(none)?;
    let kind = match store::sniff_image(&bytes) {
        Some(sniffed) if sniffed == kind => sniffed,
        _ => return Err(none()),
    };
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            // L'adresse porte `?v=` (date du fond) : le navigateur le garde.
            (header::CACHE_CONTROL, "private, max-age=3600"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_DISPOSITION, "inline; filename=\"background\""),
        ],
        bytes,
    )
        .into_response())
}

/// `DELETE /api/network-maps/{id}/background` : la carte garde son plan.
pub async fn remove_background(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if store::summary(&state.pool, id).await?.is_none() {
        return Err(not_found(id));
    }
    store::clear_background(&state.pool, id).await?;
    audit::record(
        &state.pool,
        Some(&principal.label()),
        "network_map.background_removed",
        Some(&id.to_string()),
        ip,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// ----------------------------------------------------- export et import

/// `GET /api/network-maps/{id}/export` : la carte en JSON portable, ses
/// équipements désignés par type et adresse. Réservée à l'administrateur
/// (ce fichier nomme des équipements).
pub async fn export(
    State(state): State<AppState>,
    _admin: AdminIdentity,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let detail = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let background = store::background(&state.pool, id).await?;
    let refs = store::refs_by_id(&state.pool).await?;
    let doc = store::to_doc(&detail, background, &refs);
    let disposition = format!("attachment; filename=\"network-map-{id}.json\"");
    Ok(([(header::CONTENT_DISPOSITION, disposition)], Json(doc)).into_response())
}

/// Résultat d'un import.
#[derive(Debug, Serialize)]
pub struct ImportReport {
    pub map: MapDetail,
    /// Nœuds laissés de côté : leur équipement n'est pas dans cette instance.
    pub skipped: usize,
}

/// Un nom libre : celui du fichier, ou suivi de `(2)`, `(3)`…
fn free_name(wanted: &str, taken: &HashSet<String>) -> Option<String> {
    if !taken.contains(wanted) {
        return Some(wanted.to_string());
    }
    (2..100).find_map(|n| {
        let suffix = format!(" ({n})");
        let keep = MAX_NAME_CHARS - suffix.chars().count();
        let base: String = wanted.chars().take(keep).collect();
        let candidate = format!("{base}{suffix}");
        (!taken.contains(&candidate)).then_some(candidate)
    })
}

/// `POST /api/network-maps/import` : crée une carte depuis un fichier exporté.
/// Un nom déjà pris reçoit un numéro ; les équipements absents d'ici sont
/// comptés (`skipped`), pas refusés.
pub async fn import(
    State(state): State<AppState>,
    AdminIdentity(principal): AdminIdentity,
    ClientIp(ip): ClientIp,
    Json(doc): Json<NetworkMapDoc>,
) -> ApiResult<(StatusCode, Json<ImportReport>)> {
    let ids = store::ids_by_ref(&state.pool).await?;
    let mut resolved = store::resolve(&doc, &ids).map_err(bad)?;
    if store::count(&state.pool).await? >= MAX_MAPS {
        return Err(ApiError::Conflict(format!(
            "At most {MAX_MAPS} maps are kept: delete one first."
        )));
    }
    let taken: HashSet<String> =
        store::list(&state.pool).await?.into_iter().map(|m| m.name).collect();
    resolved.input.name = free_name(&resolved.input.name, &taken)
        .ok_or_else(|| ApiError::Conflict("Too many maps share this name.".into()))?;
    let author = principal.label();
    let background = resolved.background.as_ref().map(|(kind, bytes)| (*kind, bytes.as_slice()));
    let name = resolved.input.name.clone();
    let id = persist_new(&state, &resolved.input, background, &author).await.map_err(|error| {
        if crate::db::is_unique_violation(&error) { name_taken(&name) } else { error.into() }
    })?;
    audit::record(&state.pool, Some(&author), "network_map.imported", Some(&id.to_string()), ip)
        .await;
    let map = store::get(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    Ok((StatusCode::CREATED, Json(ImportReport { map, skipped: resolved.skipped })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imported_map_never_takes_a_name_that_is_used() {
        let taken: HashSet<String> = ["Salle".to_string(), "Salle (2)".to_string()].into();
        assert_eq!(free_name("Autre", &taken).as_deref(), Some("Autre"));
        assert_eq!(free_name("Salle", &taken).as_deref(), Some("Salle (3)"));
        let long = "x".repeat(MAX_NAME_CHARS);
        let taken: HashSet<String> = [long.clone()].into();
        let renamed = free_name(&long, &taken).unwrap();
        assert!(renamed.chars().count() <= MAX_NAME_CHARS);
        assert!(renamed.ends_with(" (2)"));
    }
}
