//! Le calcul périodique d'un service métier : lit l'instantané, évalue
//! l'arbre, retient l'état et écrit les séries.

use anyhow::Result;
use dumbmonit_proto::{MetricKind, Sample, Target, apply_identity};
use tracing::{debug, warn};

use super::{Node, samples, store, verdict};
use crate::db::{self, Db};
use crate::state::AppState;

/// État actuel du service dont la cible est `target_id`, retenu en base.
///
/// `None` quand la cible ne porte aucun service (supprimé entre-temps).
pub async fn refresh(pool: &Db, target_id: i64) -> Result<Option<Node>> {
    let Some(service) = store::by_target(pool, target_id).await? else { return Ok(None) };
    let snapshot = store::snapshot(pool).await?;
    let node = super::evaluate(&snapshot, target_id);
    let cause = node.reason.clone().unwrap_or_default();
    store::record_state(pool, &service, node.state, &cause).await?;
    Ok(Some(node))
}

/// « Sonde » d'un service métier, appelée par le planificateur à la place d'un
/// collecteur : calcule, écrit les séries et enregistre le verdict.
pub async fn probe(state: &AppState, target: &Target) {
    let outcome = match refresh(&state.pool, target.id).await {
        Ok(Some(node)) => {
            debug!(target = target.id, state = node.state.as_str(), "business service evaluated");
            let now = chrono::Utc::now().timestamp_millis();
            let mut series = samples(&node, now);
            series.push(Sample::new("up", 1.0, MetricKind::Gauge, now));
            let base = state.collectors.base_labels(target);
            for sample in &mut series {
                apply_identity(&base, &mut sample.labels);
            }
            state.sink.send(series).await;
            verdict(&node)
        }
        Ok(None) => return,
        Err(error) => {
            warn!(target = target.id, ?error, "cannot evaluate the business service");
            Some(format!("Invalid configuration: {error}"))
        }
    };
    let recorded = db::targets::record_probe(&state.pool, target.id, outcome.as_deref()).await;
    if let Err(error) = recorded {
        warn!(target = target.id, ?error, "cannot record the result");
    }
}
