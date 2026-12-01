//! Tableaux de bord personnalisés : `GET|POST /dashboards`,
//! `GET|PUT|DELETE /dashboards/{id}` (voir [`dumbmonit_server::dashboards`]).
//!
//! Un tableau appartient au compte qui l'a fait, quel que soit son rôle : les
//! écritures sont ouvertes à tous les comptes dans `auth::middleware` (comme le
//! mot de passe), ce module ne laisse chacun toucher qu'aux siens. Partagé, un
//! tableau se lit par tous les comptes (le lien `/dashboards/{id}` de
//! l'interface) ; un administrateur peut aussi le modifier ou le retirer.
//!
//! Un compte restreint par ses équipes ou ses clients ne voit que ses propres
//! tableaux et n'en partage aucun : la mise en page d'un autre nommerait des
//! dossiers et des requêtes hors de son périmètre. Les données, elles, viennent
//! toujours des routes de lecture, filtrées pour celui qui regarde.
//!
//! Session seulement : un jeton d'API n'a pas de compte à qui rattacher un
//! tableau. L'export et l'import JSON se font dans l'interface, avec ces mêmes
//! routes (le fichier exporté se renvoie tel quel à `POST /dashboards`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use dumbmonit_server::dashboards::store::{self, Dashboard};
use dumbmonit_server::dashboards::{self, Draft, Payload, Widget};
use serde::Serialize;

use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{Identity, Principal};
use crate::auth::teams::{Access, TeamAccess};
use crate::auth::users::User;
use crate::db;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dashboards", get(list).post(create))
        .route("/dashboards/{id}", get(get_one).put(update).delete(remove))
}

/// Un tableau tel que l'interface le lit.
#[derive(Debug, Serialize)]
pub struct DashboardView {
    pub id: i64,
    pub name: String,
    pub shared: bool,
    /// Identifiant du compte propriétaire.
    pub owner: String,
    /// Le tableau est au compte courant.
    pub mine: bool,
    /// Le compte courant peut le modifier et le supprimer.
    pub can_edit: bool,
    pub range_secs: i64,
    pub widgets: Vec<Widget>,
    pub created_at: String,
    pub updated_at: String,
}

/// Qui demande : un compte (un jeton est refusé), restreint ou non.
struct Who {
    user: User,
    scoped: bool,
}

impl Who {
    fn of(principal: Principal, access: &Access) -> ApiResult<Self> {
        match principal {
            Principal::User(user) => Ok(Self { user, scoped: access.is_scoped() }),
            Principal::Token(_) => Err(ApiError::Forbidden(
                "Dashboards belong to accounts: open them in the web interface.".into(),
            )),
        }
    }

    fn sees(&self, dashboard: &Dashboard) -> bool {
        dashboard.owner_id == self.user.id || (dashboard.shared && !self.scoped)
    }

    fn may_edit(&self, dashboard: &Dashboard) -> bool {
        dashboard.owner_id == self.user.id
            || (dashboard.shared && !self.scoped && self.user.role.is_admin())
    }

    fn view(&self, dashboard: Dashboard) -> DashboardView {
        DashboardView {
            mine: dashboard.owner_id == self.user.id,
            can_edit: self.may_edit(&dashboard),
            id: dashboard.id,
            name: dashboard.name,
            shared: dashboard.shared,
            owner: dashboard.owner,
            range_secs: dashboard.range_secs,
            widgets: dashboard.widgets,
            created_at: dashboard.created_at,
            updated_at: dashboard.updated_at,
        }
    }
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Dashboard {id} not found."))
}

fn checked(who: &Who, payload: Payload) -> ApiResult<Draft> {
    let draft = dashboards::validate(payload).map_err(ApiError::BadRequest)?;
    if draft.shared && who.scoped {
        return Err(ApiError::Forbidden(
            "An account limited by its teams or clients cannot share a dashboard.".into(),
        ));
    }
    Ok(draft)
}

/// Un nom déjà pris par ce compte est une erreur de saisie, pas une panne.
fn name_conflict(error: anyhow::Error, name: &str) -> ApiError {
    if db::is_unique_violation(&error) {
        ApiError::Conflict(format!("You already have a dashboard named \"{name}\"."))
    } else {
        ApiError::Internal(error)
    }
}

/// Le tableau, s'il existe et que ce compte le voit (sinon 404, sans révéler
/// l'existence d'un tableau privé d'autrui).
async fn visible(state: &AppState, who: &Who, id: i64) -> ApiResult<Dashboard> {
    store::get(&state.pool, id).await?.filter(|d| who.sees(d)).ok_or_else(|| not_found(id))
}

async fn editable(state: &AppState, who: &Who, id: i64) -> ApiResult<Dashboard> {
    let dashboard = visible(state, who, id).await?;
    if !who.may_edit(&dashboard) {
        return Err(ApiError::Forbidden(
            "Only its owner or an administrator can change this dashboard: export it and \
             import the copy to make your own."
                .into(),
        ));
    }
    Ok(dashboard)
}

/// `GET /api/dashboards` : les tableaux du compte, puis ceux que les autres partagent.
pub async fn list(
    State(state): State<AppState>,
    Identity(principal): Identity,
    TeamAccess(access): TeamAccess,
) -> ApiResult<Json<Vec<DashboardView>>> {
    let who = Who::of(principal, &access)?;
    let all = store::list_for(&state.pool, who.user.id, !who.scoped).await?;
    Ok(Json(all.into_iter().map(|d| who.view(d)).collect()))
}

/// `GET /api/dashboards/{id}`
pub async fn get_one(
    State(state): State<AppState>,
    Identity(principal): Identity,
    TeamAccess(access): TeamAccess,
    Path(id): Path<i64>,
) -> ApiResult<Json<DashboardView>> {
    let who = Who::of(principal, &access)?;
    let dashboard = visible(&state, &who, id).await?;
    Ok(Json(who.view(dashboard)))
}

/// `POST /api/dashboards` : un nouveau tableau au compte courant (aussi
/// l'import d'un fichier exporté).
pub async fn create(
    State(state): State<AppState>,
    Identity(principal): Identity,
    TeamAccess(access): TeamAccess,
    ClientIp(ip): ClientIp,
    Json(payload): Json<Payload>,
) -> ApiResult<(StatusCode, Json<DashboardView>)> {
    let who = Who::of(principal, &access)?;
    let draft = checked(&who, payload)?;
    if store::count_owned(&state.pool, who.user.id).await? >= dashboards::MAX_PER_ACCOUNT {
        return Err(ApiError::Conflict(format!(
            "At most {} dashboards per account: delete one first.",
            dashboards::MAX_PER_ACCOUNT
        )));
    }
    let id = store::insert(&state.pool, who.user.id, &draft)
        .await
        .map_err(|e| name_conflict(e, &draft.name))?;
    audit::record(
        &state.pool,
        Some(&who.user.username),
        "dashboard.created",
        Some(&draft.name),
        ip,
    )
    .await;
    let dashboard = visible(&state, &who, id).await?;
    Ok((StatusCode::CREATED, Json(who.view(dashboard))))
}

/// `PUT /api/dashboards/{id}` : remplace le tableau ; il garde son propriétaire.
pub async fn update(
    State(state): State<AppState>,
    Identity(principal): Identity,
    TeamAccess(access): TeamAccess,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<Payload>,
) -> ApiResult<Json<DashboardView>> {
    let who = Who::of(principal, &access)?;
    let draft = checked(&who, payload)?;
    let current = editable(&state, &who, id).await?;
    if current.shared != draft.shared && current.owner_id != who.user.id {
        return Err(ApiError::Forbidden(
            "Only its owner can share this dashboard or stop sharing it.".into(),
        ));
    }
    let updated =
        store::update(&state.pool, id, &draft).await.map_err(|e| name_conflict(e, &draft.name))?;
    if !updated {
        return Err(not_found(id));
    }
    let action = match (current.shared, draft.shared) {
        (false, true) => "dashboard.shared",
        (true, false) => "dashboard.unshared",
        _ => "dashboard.updated",
    };
    audit::record(&state.pool, Some(&who.user.username), action, Some(&draft.name), ip).await;
    let dashboard = visible(&state, &who, id).await?;
    Ok(Json(who.view(dashboard)))
}

/// `DELETE /api/dashboards/{id}`
pub async fn remove(
    State(state): State<AppState>,
    Identity(principal): Identity,
    TeamAccess(access): TeamAccess,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let who = Who::of(principal, &access)?;
    let dashboard = editable(&state, &who, id).await?;
    store::delete(&state.pool, id).await?;
    audit::record(
        &state.pool,
        Some(&who.user.username),
        "dashboard.deleted",
        Some(&dashboard.name),
        ip,
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
