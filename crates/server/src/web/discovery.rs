//! Lancement d'un balayage de découverte, par le serveur ou par un agent relais.
//! Partagé par l'API (`POST /api/discovery/jobs`) et par les scans planifiés
//! (`netinventory`) : un seul chemin de lancement, les mêmes garde-fous.

use dumbmonit_collectors::netscan::{self, Cancel, ScanConfig, ScanUpdate};
use dumbmonit_proto::{DiscoveryScanJob, ScanDepth, ScanProgress};

use crate::collectors::discovery::{self, CreateError};
use crate::state::AppState;
use crate::web::{ApiError, ApiResult};

/// Démarre un balayage, par le serveur ou par un agent relais, et rend son id.
/// Partagé par l'API et par les scans planifiés (`netinventory`) : un seul
/// chemin de lancement, les mêmes garde-fous.
pub async fn start_scan(
    state: &AppState,
    cidr: &str,
    agent_id: Option<dumbmonit_proto::TargetId>,
    community: String,
    depth: ScanDepth,
) -> ApiResult<String> {
    // Garde-fou : réseau lisible et borné à 1024 adresses (/22).
    let hosts = check_network(cidr)?;

    let id = match agent_id {
        Some(agent_id) => {
            let name = relay_agent_name(state, agent_id).await?;
            let job =
                DiscoveryScanJob { cidr: cidr.to_string(), snmp_community: Some(community), depth };
            let id = state
                .discovery()
                .start_agent(agent_id, name.clone(), cidr.to_string(), job)
                .map_err(busy)?;
            discovery::log_started(cidr, Some(&name));
            id
        }
        None => {
            let id = state.discovery().start_local(cidr.to_string(), hosts.len()).map_err(busy)?;
            discovery::log_started(cidr, None);
            spawn_local_scan(state.clone(), id.clone(), cidr.to_string(), community, depth);
            id
        }
    };
    Ok(id)
}

/// Vérifie qu'un réseau est lisible et dans les bornes d'un balayage.
pub fn check_network(cidr: &str) -> ApiResult<Vec<std::net::IpAddr>> {
    netscan::hosts_of(cidr).map_err(|error| match error {
        netscan::ScanError::BadCidr(cidr) => {
            ApiError::BadRequest(format!("Invalid network \"{cidr}\"."))
        }
        netscan::ScanError::TooLarge(max) => ApiError::BadRequest(format!(
            "Network too large: {max} addresses at most. Choose a narrower prefix (/22)."
        )),
    })
}

fn busy(_: CreateError) -> ApiError {
    ApiError::Conflict("A discovery scan is already running for this target.".to_string())
}

/// Nom d'un agent relais existant. 404 sinon.
pub async fn relay_agent_name(state: &AppState, agent_id: i64) -> Result<String, ApiError> {
    let hosts = crate::collectors::agent::list_hosts(&state.pool).await?;
    hosts
        .into_iter()
        .find(|(id, _, _)| *id == agent_id)
        .map(|(_, name, _)| name)
        .ok_or_else(|| ApiError::NotFound("Unknown relay agent.".to_string()))
}

/// Lance le balayage dans une tâche de fond, met à jour le job au fil de l'eau.
fn spawn_local_scan(
    state: AppState,
    id: String,
    cidr: String,
    community: String,
    depth: ScanDepth,
) {
    let cancel = Cancel::new();
    state.discovery().set_cancel(&id, cancel.clone());
    tokio::spawn(async move {
        let fingerprints = std::sync::Arc::new(state.collectors.fingerprints());
        let config = ScanConfig { depth, community, ..ScanConfig::default() };
        let targets = existing_targets(&state).await;
        let (tx, mut rx) = tokio::sync::mpsc::channel::<ScanUpdate>(256);
        let scan = {
            let config = config.clone();
            let cancel = cancel.clone();
            let cidr = cidr.clone();
            tokio::spawn(
                async move { netscan::scan(&cidr, &config, fingerprints, tx, cancel).await },
            )
        };

        let mut last = ScanProgress::default();
        while let Some(update) = rx.recv().await {
            match update {
                ScanUpdate::Progress(progress) => {
                    last = progress;
                    state.discovery().update_local(&id, progress, None);
                }
                ScanUpdate::Host(mut host) => {
                    discovery::annotate_host(&mut host, &targets);
                    state.discovery().update_local(&id, last, Some(host));
                }
            }
        }
        match scan.await {
            Ok(Ok(_)) => state.discovery().finish_local(&id, None),
            Ok(Err(error)) => state.discovery().finish_local(&id, Some(error.to_string())),
            Err(_) => state
                .discovery()
                .finish_local(&id, Some("the discovery scan stopped unexpectedly".to_string())),
        }
    });
}

/// Les cibles existantes, en couples `(id, adresse)`, pour rapprocher un service
/// découvert d'une cible déjà surveillée.
pub async fn existing_targets(state: &AppState) -> Vec<(dumbmonit_proto::TargetId, String)> {
    match crate::db::targets::list(&state.pool, &state.cipher).await {
        Ok(targets) => targets.into_iter().map(|t| (t.id, t.address)).collect(),
        Err(error) => {
            tracing::warn!(?error, "cannot list targets to annotate discovery results");
            Vec::new()
        }
    }
}
