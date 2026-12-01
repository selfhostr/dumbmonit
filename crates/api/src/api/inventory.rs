//! Fiche d'inventaire des équipements (`crate::inventory`).
//!
//! * `GET /targets/{id}/inventory` — la fiche d'un équipement (modèle, série,
//!   micrologiciels, système, processeurs, mémoire, disques, paquets).
//! * `GET /targets/{id}/inventory/changes` — son historique.
//! * `GET /inventory` — la vue globale, filtrable (`category`, `q`, `target`) et paginée.
//! * `GET /inventory/changes` — l'historique du parc (`days`, `kind`, `category`, `q`).
//! * `GET /inventory/export.csv` — la vue globale (mêmes filtres) en CSV.
//! * `POST /inventory/refresh` — relevé immédiat de tous les collecteurs (administrateur).
//!
//! Tout est lu en base : aucune de ces routes n'interroge un équipement. Les
//! numéros de série sont des valeurs de la fiche, jamais des étiquettes de série.

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use dumbmonit_proto::{INVENTORY_CATEGORIES, TargetId};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiResult};
use crate::auth::audit::csv_cell;
use crate::auth::middleware::AdminIdentity;
use crate::auth::teams::TeamAccess;
use crate::inventory::store::{self, ChangeFilter, ItemFilter, Kind};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/targets/{id}/inventory", get(target_sheet))
        .route("/targets/{id}/inventory/changes", get(target_changes))
        .route("/inventory", get(list))
        .route("/inventory/changes", get(changes))
        .route("/inventory/export.csv", get(export))
        .route("/inventory/refresh", post(refresh))
}

/// Lignes rendues d'un coup au plus, vue globale.
const PAGE_MAX: usize = 1000;
const PAGE_DEFAULT: usize = 200;
/// Lignes d'une fiche d'équipement (une machine a rarement plus de quelques milliers de paquets).
const SHEET_MAX: usize = 30_000;
/// Lignes d'un export CSV.
const EXPORT_MAX: usize = 250_000;
const CHANGES_MAX: i64 = 1000;
const CHANGES_DEFAULT: i64 = 200;

#[derive(Debug, Serialize)]
pub struct InventoryItem {
    pub target_id: TargetId,
    pub target_name: String,
    pub target_kind: String,
    pub category: String,
    pub key: String,
    pub label: String,
    pub value: String,
    pub source: String,
    /// Depuis quand la valeur est en place (UTC, sans suffixe).
    pub changed_at: String,
}

#[derive(Debug, Serialize)]
pub struct CategoryCount {
    pub category: String,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct InventoryList {
    pub items: Vec<InventoryItem>,
    /// Lignes qui répondent au filtre, avant pagination.
    pub total: usize,
    /// Lignes par catégorie, filtre de catégorie mis à part : de quoi dessiner les onglets.
    pub categories: Vec<CategoryCount>,
    /// Dernier relevé réussi (l'équipement demandé, sinon le plus récent du parc).
    pub synced_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InventoryChange {
    pub id: i64,
    pub target_id: TargetId,
    pub target_name: String,
    pub at: String,
    pub category: String,
    pub key: String,
    pub label: String,
    /// `added`, `removed` ou `changed`.
    pub kind: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct ChangeList {
    pub changes: Vec<InventoryChange>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub target: Option<TargetId>,
    pub category: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ChangesQuery {
    pub target: Option<TargetId>,
    pub category: Option<String>,
    pub kind: Option<String>,
    pub q: Option<String>,
    /// Fenêtre en jours (1 à 365) ; absente, tout l'historique conservé.
    pub days: Option<i64>,
    pub limit: Option<i64>,
}

fn check_category(category: Option<&String>) -> ApiResult<Option<String>> {
    match category.map(|c| c.trim()).filter(|c| !c.is_empty()) {
        None => Ok(None),
        Some(c) if INVENTORY_CATEGORIES.contains(&c) => Ok(Some(c.to_string())),
        Some(c) => Err(ApiError::BadRequest(format!("Unknown inventory category: {c}."))),
    }
}

fn check_query(text: Option<&String>) -> ApiResult<Option<String>> {
    let text = text.map(|t| t.trim()).filter(|t| !t.is_empty());
    match text {
        Some(t) if t.chars().count() > 100 => {
            Err(ApiError::BadRequest("The search text is too long.".into()))
        }
        other => Ok(other.map(str::to_string)),
    }
}

fn category_rank(category: &str) -> usize {
    INVENTORY_CATEGORIES.iter().position(|c| *c == category).unwrap_or(usize::MAX)
}

/// Les lignes visibles, nommées et triées (équipement, catégorie, libellé).
async fn visible_items(
    state: &AppState,
    access: &crate::auth::teams::Access,
    filter: &ItemFilter,
) -> ApiResult<Vec<InventoryItem>> {
    let pool = &state.pool;
    let visible = access.visible_targets(pool).await?;
    let names = store::target_names(pool).await?;
    let mut items: Vec<InventoryItem> = store::items(pool, filter)
        .await?
        .into_iter()
        .filter(|item| visible.as_ref().is_none_or(|v| v.contains(&item.target_id)))
        .filter_map(|item| {
            let (target_name, target_kind) = names.get(&item.target_id)?.clone();
            Some(InventoryItem {
                target_id: item.target_id,
                target_name,
                target_kind,
                category: item.category,
                key: item.key,
                label: item.label,
                value: item.value,
                source: item.source,
                changed_at: item.changed_at,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        a.target_name
            .to_lowercase()
            .cmp(&b.target_name.to_lowercase())
            .then(a.target_id.cmp(&b.target_id))
            .then(category_rank(&a.category).cmp(&category_rank(&b.category)))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });
    Ok(items)
}

async fn build_list(
    state: &AppState,
    access: &crate::auth::teams::Access,
    query: &ListQuery,
    default_limit: usize,
    max_limit: usize,
) -> ApiResult<InventoryList> {
    let category = check_category(query.category.as_ref())?;
    let text = check_query(query.q.as_ref())?;
    // Les comptes par catégorie ignorent le filtre de catégorie : ils servent
    // justement à passer de l'une à l'autre.
    let all = visible_items(
        state,
        access,
        &ItemFilter { target_id: query.target, category: None, query: text },
    )
    .await?;
    let mut counts: BTreeMap<usize, (String, usize)> = BTreeMap::new();
    for item in &all {
        let rank = category_rank(&item.category);
        counts.entry(rank).or_insert_with(|| (item.category.clone(), 0)).1 += 1;
    }
    let categories =
        counts.into_values().map(|(category, count)| CategoryCount { category, count }).collect();
    let selected: Vec<InventoryItem> = all
        .into_iter()
        .filter(|item| category.as_deref().is_none_or(|c| c == item.category))
        .collect();
    let total = selected.len();
    let limit = query.limit.unwrap_or(default_limit).clamp(1, max_limit);
    let offset = query.offset.unwrap_or(0);
    let items = selected.into_iter().skip(offset).take(limit).collect();

    let synced = store::last_synced(&state.pool).await?;
    let synced_at = match query.target {
        Some(id) => synced.get(&id).cloned(),
        None => synced.values().max().cloned(),
    };
    Ok(InventoryList { items, total, categories, synced_at })
}

async fn list(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<InventoryList>> {
    Ok(Json(build_list(&state, &access, &query, PAGE_DEFAULT, PAGE_MAX).await?))
}

async fn target_sheet(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
    Query(mut query): Query<ListQuery>,
) -> ApiResult<Json<InventoryList>> {
    // Le garde des équipes couvre déjà `/targets/{id}/…` ; l'équipement absent
    // ou invisible rend la même réponse.
    let exists = store::target_names(&state.pool).await?.contains_key(&id);
    if !exists || !access.can_see(&state.pool, id).await? {
        return Err(ApiError::monitor_not_found(&id));
    }
    query.target = Some(id);
    Ok(Json(build_list(&state, &access, &query, SHEET_MAX, SHEET_MAX).await?))
}

async fn build_changes(
    state: &AppState,
    access: &crate::auth::teams::Access,
    query: &ChangesQuery,
) -> ApiResult<ChangeList> {
    let category = check_category(query.category.as_ref())?;
    let kind = match query.kind.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => None,
        Some(raw) => Some(
            Kind::parse(raw)
                .ok_or_else(|| ApiError::BadRequest(format!("Unknown change kind: {raw}.")))?
                .as_str()
                .to_string(),
        ),
    };
    let since = query.days.map(|days| {
        crate::db::timestamp(chrono::Utc::now() - chrono::Duration::days(days.clamp(1, 365)))
    });
    let filter = ChangeFilter {
        target_id: query.target,
        category,
        kind,
        query: check_query(query.q.as_ref())?,
        since,
    };
    let limit = query.limit.unwrap_or(CHANGES_DEFAULT).clamp(1, CHANGES_MAX);
    let visible = access.visible_targets(&state.pool).await?;
    let names: HashMap<TargetId, String> = store::target_names(&state.pool)
        .await?
        .into_iter()
        .map(|(id, (name, _))| (id, name))
        .collect();
    // Les équipes retirent des lignes après la lecture : on lit plus large pour
    // que la page reste pleine, dans la limite du plafond.
    let read = if visible.is_some() { CHANGES_MAX * 5 } else { limit };
    let changes = store::changes(&state.pool, &filter, read)
        .await?
        .into_iter()
        .filter(|c| visible.as_ref().is_none_or(|v| v.contains(&c.target_id)))
        .filter_map(|c| {
            let target_name = names.get(&c.target_id)?.clone();
            Some(InventoryChange {
                id: c.id,
                target_id: c.target_id,
                target_name,
                at: c.at,
                category: c.category,
                key: c.key,
                label: c.label,
                kind: c.kind,
                old_value: c.old_value,
                new_value: c.new_value,
                source: c.source,
            })
        })
        .take(limit as usize)
        .collect();
    Ok(ChangeList { changes })
}

async fn changes(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Query(query): Query<ChangesQuery>,
) -> ApiResult<Json<ChangeList>> {
    Ok(Json(build_changes(&state, &access, &query).await?))
}

async fn target_changes(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
    Query(mut query): Query<ChangesQuery>,
) -> ApiResult<Json<ChangeList>> {
    if !access.can_see(&state.pool, id).await? {
        return Err(ApiError::monitor_not_found(&id));
    }
    query.target = Some(id);
    Ok(Json(build_changes(&state, &access, &query).await?))
}

/// Une ligne CSV, cellules protégées contre l'interprétation en formule.
fn csv_line(cells: &[&str]) -> String {
    let mut line = cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(",");
    line.push_str("\r\n");
    line
}

/// Le contenu CSV d'une liste de lignes.
pub fn to_csv(items: &[InventoryItem]) -> String {
    let mut out = csv_line(&["target", "category", "item", "value", "source", "since"]);
    for item in items {
        out.push_str(&csv_line(&[
            item.target_name.as_str(),
            item.category.as_str(),
            item.label.as_str(),
            item.value.as_str(),
            item.source.as_str(),
            item.changed_at.as_str(),
        ]));
    }
    out
}

async fn export(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Query(mut query): Query<ListQuery>,
) -> ApiResult<Response> {
    query.offset = None;
    let list = build_list(&state, &access, &query, EXPORT_MAX, EXPORT_MAX).await?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(
            axum::http::header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"dumbmonit-inventory-{stamp}.csv\""),
        )
        .header(axum::http::header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from(to_csv(&list.items)))
        .map_err(|error| ApiError::Internal(error.into()))
}

#[derive(Debug, Serialize)]
pub struct Refreshing {
    pub started: bool,
}

async fn refresh(_: AdminIdentity) -> ApiResult<(StatusCode, Json<Refreshing>)> {
    crate::inventory::request_refresh();
    Ok((StatusCode::ACCEPTED, Json(Refreshing { started: true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, value: &str) -> InventoryItem {
        InventoryItem {
            target_id: 1,
            target_name: name.into(),
            target_kind: "redfish".into(),
            category: "system".into(),
            key: "serial_number".into(),
            label: "Serial number".into(),
            value: value.into(),
            source: "probe".into(),
            changed_at: "2026-12-01 10:00:00".into(),
        }
    }

    #[test]
    fn the_csv_has_a_header_and_cannot_become_a_formula() {
        let csv = to_csv(&[item("srv, \"one\"", "=1+1")]);
        let mut lines = csv.lines();
        let header = "\"target\",\"category\",\"item\",\"value\",\"source\",\"since\"";
        assert_eq!(lines.next().unwrap(), header);
        let row = lines.next().unwrap();
        assert!(row.starts_with("\"srv, \"\"one\"\"\""));
        assert!(row.contains("\"'=1+1\""));
    }

    #[test]
    fn unknown_categories_and_kinds_are_refused() {
        assert!(check_category(Some(&"bogus".to_string())).is_err());
        assert_eq!(
            check_category(Some(&"disk".to_string())).ok().flatten().as_deref(),
            Some("disk")
        );
        assert!(matches!(check_category(None), Ok(None)));
        assert!(check_query(Some(&"x".repeat(101))).is_err());
    }
}
