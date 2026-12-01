//! Fiche d'inventaire par équipement : modèle, fabricant, numéro de série,
//! micrologiciels, système, processeurs, mémoire, disques, paquets installés,
//! et l'historique de ce qui change (micrologiciel mis à jour, disque remplacé,
//! paquet ajouté).
//!
//! # D'où vient la fiche
//!
//! Trois sources, chacune propriétaire de ses lignes ([`store::sync`]) :
//!
//! * `agent` : l'identité et l'inventaire logiciel quotidien de l'agent, rangés
//!   dès que le lot arrive ([`record_agent`]) ;
//! * `metrics` : ce que les séries déjà collectées disent du matériel (processeurs
//!   et mémoire, systèmes des invités Proxmox) et les produits reconnus pour la
//!   recherche de failles, relus toutes les heures dans VictoriaMetrics ;
//! * `probe` : la fiche que les collecteurs savent lire (`Collector::inventory`,
//!   Redfish et SNMP aujourd'hui), relue une fois par jour — par l'agent relais
//!   pour un équipement qui passe par un relais, comme ses mesures.
//!
//! L'identité de l'agent porte aussi le matériel d'une machine Linux (carte
//! mère, BIOS, disques lus dans `/sys`), rangé avec la source `agent`.
//!
//! Les numéros de série sont des valeurs de la base, jamais des étiquettes de
//! série de mesures. Le premier relevé d'une source pose la référence ; les
//! suivants notent chaque ajout, retrait et modification.

pub mod facts;
pub mod store;

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use dumbmonit_proto::{AgentIdentity, ProbeOutcome, SoftwareInventory, TargetId};
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::{debug, warn};

use crate::collectors::relay::{self, JobResult};
use crate::db::Db;
use crate::db::relay_groups::Route;
use crate::state::AppState;
use crate::vulns;
use crate::vulns::inventory::{Builder, Series};

pub const SOURCE_AGENT: &str = "agent";
pub const SOURCE_METRICS: &str = "metrics";
pub const SOURCE_PROBE: &str = "probe";

/// Les sources, dans l'ordre d'affichage.
pub const SOURCES: [&str; 3] = [SOURCE_AGENT, SOURCE_METRICS, SOURCE_PROBE];

/// Historique conservé.
pub const KEEP_DAYS: i64 = 365;

/// Relevé des séries de mesures.
const METRICS_EVERY: Duration = Duration::from_secs(3600);
/// Relevé des collecteurs : une fois par jour.
const PROBES_EVERY: Duration = Duration::from_secs(24 * 3600);
/// Laisse aux collecteurs le temps d'une première passe.
const FIRST_DELAY: Duration = Duration::from_secs(180);
/// Délai accordé à la lecture d'une fiche (plusieurs requêtes chez un BMC).
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
/// Séries de mesures qui disent le matériel : la valeur des quatre premières est le
/// fait lui-même, `proxmox_guest_os_info` le porte dans ses étiquettes.
const HARDWARE_METRICS: [&str; 5] = [
    "cpu_count",
    "memory_total_bytes",
    "proxmox_node_cpu_count",
    "proxmox_node_memory_total_bytes",
    "proxmox_guest_os_info",
];

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Demande un relevé complet (collecteurs compris) au prochain tour.
pub fn request_refresh() {
    wake().notify_one();
}

/// Range ce qu'un lot d'agent apporte : son identité, et son inventaire logiciel
/// quand il l'accompagne. Une erreur de base ne fait pas échouer le lot.
pub async fn record_agent(
    pool: &Db,
    target_id: TargetId,
    identity: &AgentIdentity,
    inventory: &SoftwareInventory,
) {
    let found = facts::sanitize(facts::agent_facts(identity, Some(inventory)));
    if let Err(error) = store::sync(pool, target_id, SOURCE_AGENT, &found).await {
        warn!(?error, target = target_id, "agent inventory not recorded");
    }
}

/// Relit les séries de mesures et range, par équipement, les faits qu'elles révèlent.
pub async fn refresh_metrics(state: &AppState) -> anyhow::Result<usize> {
    let catalog = vulns::catalog::catalog();
    let mut per_target: BTreeMap<TargetId, Vec<dumbmonit_proto::InventoryFact>> = BTreeMap::new();

    // Produits et paquets déjà reconnus pour la recherche de failles.
    let series = state.victoria.query(&vulns::inventory_query(&catalog.metric_names())).await?;
    for (target_id, list) in vulns::group_series(series) {
        let mut builder = Builder::new(catalog);
        builder.add_series(target_id, &list);
        per_target.entry(target_id).or_default().extend(facts::component_facts(&builder.finish()));
    }

    // Processeurs, mémoire et système des invités.
    let mut guests: BTreeMap<TargetId, Vec<Series>> = BTreeMap::new();
    for one in state.victoria.query(&vulns::inventory_query(&HARDWARE_METRICS)).await? {
        let target = one.metric.get("target").and_then(|raw| raw.parse::<TargetId>().ok());
        let name = one.metric.get("__name__").map(|raw| raw.trim_start_matches("dumbmonit_"));
        let (Some(target_id), Some(name)) = (target, name) else { continue };
        if name == "proxmox_guest_os_info" {
            let labels = one
                .metric
                .iter()
                .filter(|(key, _)| key.as_str() != "__name__" && key.as_str() != "target")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            guests.entry(target_id).or_default().push(Series { name: name.to_string(), labels });
        } else if let Ok(value) = one.value.1.parse::<f64>() {
            let node = one.metric.get("node").map(String::as_str).filter(|n| !n.is_empty());
            if let Some(fact) = facts::scalar_facts(name, node, value) {
                per_target.entry(target_id).or_default().push(fact);
            }
        }
    }
    for (target_id, list) in guests {
        per_target.entry(target_id).or_default().extend(facts::series_facts(&list));
    }

    let known = store::target_names(&state.pool).await?;
    let mut synced = 0;
    for (target_id, list) in per_target {
        // Une cible supprimée peut encore avoir des séries : la clé étrangère refuserait.
        if !known.contains_key(&target_id) {
            continue;
        }
        let list = facts::sanitize(list);
        if list.is_empty() {
            continue;
        }
        match store::sync(&state.pool, target_id, SOURCE_METRICS, &list).await {
            Ok(_) => synced += 1,
            Err(error) => warn!(?error, target = target_id, "metrics inventory not recorded"),
        }
    }
    Ok(synced)
}

/// Demande leur fiche aux collecteurs, équipement par équipement. Un
/// équipement derrière un relais la fait lire par son relais : les relevés
/// relayés partent d'abord, et leurs réponses sont rangées à la fin.
pub async fn refresh_probes(state: &AppState) -> anyhow::Result<usize> {
    let targets = crate::db::targets::list_enabled(&state.pool, &state.cipher).await?;
    let mut synced = 0;
    let mut direct = Vec::with_capacity(targets.len());
    let mut relayed = Vec::new();
    for target in targets {
        match crate::db::relay_groups::route(&state.pool, target.id).await {
            Ok(Route::Direct) => direct.push(target),
            Ok(Route::Relay(agent)) => {
                // Seuls les types qui savent lire une fiche coûtent un aller-retour.
                if !state.collectors.has_inventory(&target.kind) {
                    continue;
                }
                let deadline = Instant::now() + relay::deadline_for(PROBE_TIMEOUT);
                let id = target.id;
                match state.relay().enqueue_inventory(agent, target, PROBE_TIMEOUT, deadline) {
                    Ok(reply) => relayed.push((id, reply)),
                    Err(_) => debug!(target = id, agent, "relay busy, inventory skipped"),
                }
            }
            // Personne ne l'interroge : sa dernière fiche reste.
            Ok(Route::Unrouted(_)) => {}
            Err(error) => warn!(?error, target = target.id, "route of the monitor not read"),
        }
    }
    for target in direct {
        // Un équipement injoignable garde sa dernière fiche : on ne la vide pas.
        let found = match state.collectors.inventory(&target, PROBE_TIMEOUT).await {
            Ok(found) => facts::sanitize(found),
            Err(error) => {
                debug!(target = target.id, %error, "inventory not read");
                continue;
            }
        };
        if found.is_empty() {
            continue;
        }
        match store::sync(&state.pool, target.id, SOURCE_PROBE, &found).await {
            Ok(_) => synced += 1,
            Err(error) => warn!(?error, target = target.id, "probe inventory not recorded"),
        }
    }
    for (target_id, reply) in relayed {
        let found = match reply.await {
            Ok(JobResult::Done(outcome)) => relayed_facts(outcome),
            Ok(JobResult::Expired) | Err(_) => None,
        };
        // Relais muet ou équipement injoignable : la dernière fiche reste.
        let Some(found) = found else {
            debug!(target = target_id, "relayed inventory not read");
            continue;
        };
        match store::sync(&state.pool, target_id, SOURCE_PROBE, &found).await {
            Ok(_) => synced += 1,
            Err(error) => warn!(?error, target = target_id, "relayed inventory not recorded"),
        }
    }
    Ok(synced)
}

/// La fiche rapportée par un relais, nettoyée ; `None` quand il n'y a rien à
/// ranger (erreur, relais antérieur qui ne connaît pas la commande, fiche vide).
pub fn relayed_facts(outcome: ProbeOutcome) -> Option<Vec<dumbmonit_proto::InventoryFact>> {
    if outcome.error.is_some() {
        return None;
    }
    let found = facts::sanitize(outcome.inventory);
    (!found.is_empty()).then_some(found)
}

/// La tâche de fond : séries toutes les heures, collecteurs une fois par jour (ou
/// sur demande), purge de l'historique.
pub fn spawn(state: AppState) {
    if state.config.demo {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_DELAY).await;
        let mut last_probes: Option<std::time::Instant> = None;
        loop {
            if let Err(error) = refresh_metrics(&state).await {
                warn!(?error, "inventory from metrics failed");
            }
            let due = last_probes.is_none_or(|at| at.elapsed() >= PROBES_EVERY);
            if due {
                match refresh_probes(&state).await {
                    Ok(count) => debug!(count, "inventory read from collectors"),
                    Err(error) => warn!(?error, "inventory from collectors failed"),
                }
                last_probes = Some(std::time::Instant::now());
                if let Err(error) = store::purge(&state.pool, KEEP_DAYS).await {
                    warn!(?error, "inventory history not purged");
                }
            }
            tokio::select! {
                () = tokio::time::sleep(METRICS_EVERY) => {}
                () = wake().notified() => {
                    last_probes = None;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use dumbmonit_proto::InventoryFact;

    use super::*;

    fn outcome(error: Option<&str>, inventory: Vec<InventoryFact>) -> ProbeOutcome {
        ProbeOutcome {
            duration_ms: 1,
            error: error.map(str::to_string),
            samples: Vec::new(),
            profile_id: None,
            netconfig: None,
            inventory,
        }
    }

    #[test]
    fn a_relayed_sheet_is_kept_only_when_it_says_something() {
        let serial = InventoryFact::new("system", "serial_number", "Serial number", " SN1 ");
        let bogus = InventoryFact::new("bogus", "k", "k", "v");
        let kept = relayed_facts(outcome(None, vec![serial, bogus])).expect("a sheet");
        assert_eq!(kept.len(), 1, "unknown categories dropped");
        assert_eq!(kept[0].value, "SN1");

        // Un relais antérieur rapporte la commande inconnue en erreur.
        let refused = outcome(Some("not a probe command: probe.inventory"), Vec::new());
        assert_eq!(relayed_facts(refused), None);
        assert_eq!(relayed_facts(outcome(None, Vec::new())), None);
    }
}
