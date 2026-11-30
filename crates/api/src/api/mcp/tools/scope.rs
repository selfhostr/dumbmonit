//! Droits d'équipe et de client du porteur d'un appel d'outil.
//!
//! Un jeton vaut ce que vaut son propriétaire : restreint à des équipes ou, en
//! mode MSP, à des clients, il ne voit par l'assistant que ce qu'il verrait par
//! l'API REST. Les droits sont calculés une fois par appel ([`super::call`]) et
//! portés par une variable locale à la tâche, que lisent les outils et les
//! gestionnaires REST qu'ils réutilisent (`TeamAccess`).
//!
//! Un compte restreint n'a accès qu'aux outils de [`SCOPED_TOOLS`], ceux dont
//! chaque donnée passe par un filtre d'équipe : les autres couvrent l'instance
//! entière (agents, pages de statut, canaux de test, découverte…).

use std::future::Future;
use std::sync::Arc;

use crate::auth::AuthError;
use crate::auth::teams::{Access, Level, Scope as TeamScope, TeamAccess};

use super::*;

tokio::task_local! {
    /// Droits de l'appel en cours.
    static ACCESS: Access;
}

/// Outils ouverts à un compte restreint : lectures filtrées par équipe et par
/// client, et gestes sur un équipement ou une alerte dont le niveau est vérifié.
pub(super) const SCOPED_TOOLS: &[&str] = &[
    "get_status",
    "list_devices",
    "get_device",
    "list_alerts",
    "alert_history",
    "query_metrics",
    "list_silences",
    "list_rules",
    "list_device_types",
    "list_containers",
    "silence_device",
    "schedule_maintenance",
    "acknowledge_alert",
    "dismiss_alert",
    "probe_device",
    "set_device_enabled",
];

/// Exécute `run` avec les droits `access`.
pub async fn with_access<F: Future>(access: Access, run: F) -> F::Output {
    ACCESS.scope(access, run).await
}

/// Droits de l'appel en cours. Hors de [`with_access`], on ne présume rien :
/// aucun équipement visible.
pub(super) fn access() -> Access {
    ACCESS
        .try_with(Clone::clone)
        .unwrap_or_else(|_| Access::Scoped(Arc::new(TeamScope::nothing(Level::Read))))
}

/// Les mêmes droits, sous la forme qu'attendent les gestionnaires REST.
pub(super) fn team_access() -> TeamAccess {
    TeamAccess(access())
}

/// Refus d'un outil qui couvre toute l'instance.
pub(super) fn instance_wide(name: &str) -> ToolError {
    failed(format!(
        "{name} covers the whole instance, and the owner of this token only sees some teams or \
         clients. Ask an administrator."
    ))
}

/// Exige `level` sur l'équipement `id`, comme le garde d'équipe de l'API REST.
pub(super) async fn require_device(
    state: &AppState,
    id: TargetId,
    level: Level,
) -> Result<(), ToolError> {
    match access().require_target(&state.pool, id, level).await {
        Ok(()) => Ok(()),
        Err(AuthError::NotFound(_)) => Err(failed(format!("No device matches \"{id}\"."))),
        Err(AuthError::Forbidden(message)) => Err(failed(message)),
        Err(_) => Err(failed("This device is out of the reach of this token.")),
    }
}

/// Exige de pouvoir traiter l'alerte `fingerprint` : son équipement au niveau
/// `operate`. Une alerte sans équipement (toute l'instance) reste aux comptes
/// sans restriction.
pub(super) async fn require_alert(state: &AppState, fingerprint: &str) -> Result<(), ToolError> {
    if !access().is_scoped() {
        return Ok(());
    }
    let target =
        db::query_scalar::<Option<i64>>("SELECT target_id FROM alert_state WHERE fingerprint = ?")
            .bind(fingerprint)
            .fetch_optional(&state.pool)
            .await
            .map_err(anyhow::Error::from)?;
    match target {
        Some(Some(id)) => require_device(state, id, Level::Operate).await,
        _ => Err(failed(format!("No active alert has the fingerprint \"{fingerprint}\"."))),
    }
}
