//! Ce qui reste d'une cible supprimée hors de sa ligne : ses alertes et ses
//! séries. Partagé par l'API et par l'application de la configuration en
//! fichiers (`gitops`).

use std::time::Duration;

use dumbmonit_proto::TargetId;

use crate::db;
use crate::state::AppState;

/// Ce qui reste d'une cible supprimée hors de sa ligne : alertes, séries.
pub async fn forget(state: &AppState, id: TargetId) {
    forget_alerts(state, id).await;
    spawn_series_deletion(state.clone(), id);
}

/// Les alertes seules, pour une cible mise en pause.
pub async fn forget_alerts_of(state: &AppState, id: TargetId) {
    forget_alerts(state, id).await;
}

/// Éteint sans bruit les alertes d'une cible qui vient d'être supprimée ou
/// mise en pause. Un échec ne fait pas échouer la requête : le moteur d'alerting
/// écarte de toute façon ces alertes à son prochain cycle.
pub async fn forget_alerts(state: &AppState, id: TargetId) {
    match db::alerts::forget_target(&state.pool, id, chrono::Utc::now()).await {
        Ok(0) => {}
        Ok(count) => tracing::info!(target = id, count, "alerts cleared without notifying"),
        Err(error) => tracing::warn!(target = id, ?error, "alerts of the target not cleared"),
    }
}

/// Efface les séries d'une cible supprimée dans VictoriaMetrics, au mieux.
///
/// L'effacement attend qu'une interrogation encore en vol ait eu le temps de
/// finir et d'être écrite : sinon ses échantillons recréeraient la série juste
/// après. Un échec n'est qu'un avertissement — le moteur d'alerting ignore les
/// séries d'un équipement inconnu, et la rétention finira le travail.
fn spawn_series_deletion(state: AppState, id: TargetId) {
    let grace =
        state.config.probe_timeout + state.config.write_flush_interval + Duration::from_secs(2);
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        match state.victoria.delete_target_series(id).await {
            Ok(()) => tracing::info!(target = id, "time series deleted"),
            Err(error) => tracing::warn!(target = id, %error, "time series not deleted"),
        }
    });
}
