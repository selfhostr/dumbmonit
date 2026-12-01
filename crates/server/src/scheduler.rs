//! Planificateur d'interrogations.
//!
//! Une boucle unique réveille les cibles échues et les interroge dans des tâches
//! bornées par un sémaphore. Ce choix — plutôt qu'une tâche permanente par cible —
//! garde la concurrence maîtrisée : cinq cents équipements ne déclenchent jamais
//! cinq cents requêtes réseau simultanées.
//!
//! Les sites (`website`) passent en plus par leurs propres bornes
//! ([`crate::website::throttle`]) : plafond général, plafond et écart par
//! domaine. Ils attendent dans leur tâche, jamais dans la boucle.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use dumbmonit_proto::TargetId;
use tokio::sync::Semaphore;
use tokio::time::{Instant, MissedTickBehavior, interval};
use tracing::{debug, info, warn};

use crate::collectors::relay::{self, EnqueueError, JobResult};
use crate::db;
use crate::state::AppState;
use crate::stats::stats;
use crate::website::{self, throttle::Throttle};

/// Granularité de la boucle. Plus fin serait inutile : la période minimale
/// d'interrogation est de dix secondes.
const TICK: Duration = Duration::from_secs(1);

/// Période de rechargement de la liste des cibles depuis la base.
const RELOAD_EVERY: Duration = Duration::from_secs(15);

/// Nombre de cibles neuves sondées dès leur apparition, par tour. Au-delà (un
/// import de cinq cents moniteurs), les suivantes reprennent l'étalement
/// ordinaire : la boucle n'attend jamais cinq cents jetons d'un coup.
const IMMEDIATE_FIRST_PROBES: usize = 20;

/// Génération des demandes de rechargement. Un compteur plutôt qu'un drapeau :
/// chaque boucle garde la dernière valeur vue, et aucune ne « consomme » la
/// demande d'une autre (les tests en font tourner plusieurs dans un processus).
static WAKE: AtomicU64 = AtomicU64::new(0);

/// Demande à la boucle de relire les cibles au prochain tour (une seconde au
/// plus) plutôt qu'au prochain rechargement périodique.
///
/// Appelé à la création et à la modification d'une cible : le moniteur qu'on
/// vient d'ajouter est sondé tout de suite, sans attendre jusqu'à quinze
/// secondes de rechargement puis jusqu'à une période entière de décalage.
pub fn wake() {
    WAKE.fetch_add(1, Ordering::Relaxed);
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        if let Err(error) = run(state).await {
            tracing::error!(?error, "scheduler stopped");
        }
    });
}

async fn run(state: AppState) -> anyhow::Result<()> {
    let permits = Arc::new(Semaphore::new(state.config.max_concurrent_probes));
    state.multisite().set_permits(permits.clone());
    let websites = Arc::new(Throttle::new(state.config.website));
    let mut next_run: HashMap<TargetId, Instant> = HashMap::new();
    let mut ticker = interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_reload = Instant::now() - RELOAD_EVERY;
    let mut seen_wake = WAKE.load(Ordering::Relaxed);
    // Faux jusqu'à la fin du premier tour : les cibles déjà là au démarrage sont
    // étalées sur leur période ; celles qui apparaissent ensuite sont neuves.
    let mut warmed = false;
    let mut targets = Vec::new();
    // Cibles interrogées par un agent relais plutôt que par le serveur.
    let mut relays: HashMap<TargetId, TargetId> = HashMap::new();
    // Cibles sondées depuis plusieurs emplacements (voir `crate::multisite`).
    let mut multisite: HashMap<TargetId, db::multisite::MultisiteConfig> = HashMap::new();
    // Groupes de relais : présence des relais d'un passage à l'autre, et
    // moniteurs confiés à un groupe dont aucun relais n'est disponible.
    let mut liveness = crate::collectors::relay_groups::Liveness::new(Instant::now());
    let mut unrouted: HashMap<TargetId, String> = HashMap::new();

    info!(
        max_concurrent = state.config.max_concurrent_probes,
        timeout = ?state.config.probe_timeout,
        website_max_concurrent = websites.limits().max_concurrent,
        website_max_per_host = websites.limits().max_per_host,
        website_host_spacing = ?websites.limits().host_spacing,
        "scheduler started"
    );

    loop {
        ticker.tick().await;
        let now = Instant::now();

        let wake = WAKE.load(Ordering::Relaxed);
        if wake != seen_wake || now.duration_since(last_reload) >= RELOAD_EVERY {
            seen_wake = wake;
            match db::targets::list_enabled(&state.pool, &state.cipher).await {
                Ok(loaded) => {
                    // Oublier les cibles supprimées évite que la table ne grossisse
                    // indéfiniment sur une instance de longue durée.
                    let live: std::collections::HashSet<_> = loaded.iter().map(|t| t.id).collect();
                    next_run.retain(|id, _| live.contains(id));
                    targets = loaded;
                }
                Err(error) => warn!(?error, "cannot reload targets"),
            }
            // Les relais déclarés d'abord : les groupes de relais en ont besoin
            // pour savoir qui peut recevoir des sondes.
            let relay_agents: Option<std::collections::HashSet<TargetId>> =
                match crate::collectors::agent::list_hosts(&state.pool).await {
                    Ok(hosts) => Some(
                        hosts
                            .into_iter()
                            .filter(|(_, _, info)| info.relay)
                            .map(|(id, _, _)| id)
                            .collect(),
                    ),
                    Err(error) => {
                        warn!(?error, "cannot reload relay agents");
                        None
                    }
                };
            if let Some(relay_agents) = &relay_agents {
                let contacts = state.relay().contacts();
                if let Err(error) = crate::collectors::relay_groups::sync(
                    &state.pool,
                    &mut liveness,
                    relay_agents,
                    &contacts,
                    now,
                )
                .await
                {
                    warn!(?error, "cannot balance the relay groups");
                }
            }
            match db::targets::relay_map(&state.pool).await {
                Ok(loaded) => {
                    // Un moniteur qui change de relais (bascule d'un groupe,
                    // relais changé à la main) est sondé aussitôt par le nouveau :
                    // son dernier verdict venait de l'ancien.
                    if warmed {
                        for (id, agent) in &loaded {
                            if relays.get(id) != Some(agent) && next_run.contains_key(id) {
                                next_run.insert(*id, now);
                            }
                        }
                    }
                    relays = loaded;
                }
                Err(error) => warn!(?error, "cannot reload relay assignments"),
            }
            match db::relay_groups::unrouted(&state.pool).await {
                Ok(loaded) => unrouted = loaded,
                Err(error) => warn!(?error, "cannot reload the monitors of relay groups"),
            }
            match db::multisite::all(&state.pool).await {
                Ok(loaded) => {
                    let live = loaded.keys().copied().collect();
                    state.multisite().retain(&live);
                    multisite = loaded;
                }
                Err(error) => warn!(?error, "cannot reload multi-location probes"),
            }
            if let Some(relay_agents) = relay_agents {
                state.multisite().set_relays(relay_agents);
            }
            last_reload = now;
        }

        // Les sondes déléguées que personne n'a rapportées à temps comptent
        // comme un échec, exactement comme un délai dépassé en local.
        for job in state.relay().expire(now) {
            relay::settle(&state, job, JobResult::Expired).await;
        }

        // Un balayage de découverte confié à un agent relais resté muet trop
        // longtemps est abandonné avec un message clair.
        state.discovery().expire_silent();

        // Rondes multi-emplacements échues : les emplacements muets sont exclus
        // et la décision tombe.
        crate::multisite::expire(&state, now).await;

        let mut immediate = 0;
        for target in &targets {
            let fresh = warmed && !next_run.contains_key(&target.id);
            let first_now = fresh && immediate < IMMEDIATE_FIRST_PROBES;
            if first_now {
                immediate += 1;
            }
            let due = next_run
                .entry(target.id)
                .or_insert_with(|| first_due(now, target.id, target.interval, first_now));

            if *due > now {
                continue;
            }
            // Une cible sondée d'emblée garde ensuite son décalage : cent moniteurs
            // ajoutés ensemble ne se retrouvent pas sondés à la même seconde,
            // indéfiniment.
            let spread =
                if first_now { initial_offset(target.id, target.interval) } else { Duration::ZERO };
            *due = now + target.interval + spread;

            if let Some(config) = multisite.get(&target.id)
                && crate::multisite::supports(&target.kind)
            {
                // Une ronde encore en cours n'est pas doublée : le tour est sauté.
                if crate::multisite::start(&state, target, config, false).is_none() {
                    debug!(target = target.id, "multi-location round still running");
                }
                continue;
            }

            // Confié à un groupe de relais dont aucun relais n'est disponible :
            // l'équipement est dans un autre réseau, le serveur ne le sonde pas
            // à sa place. Le moniteur dit pourquoi, sans alerte de panne.
            if !relays.contains_key(&target.id)
                && let Some(group) = unrouted.get(&target.id)
            {
                let message = db::relay_groups::unrouted_message(group);
                if let Err(error) =
                    db::targets::record_probe(&state.pool, target.id, Some(&message)).await
                {
                    warn!(target = target.id, ?error, "cannot record the result");
                }
                continue;
            }

            // Une sauvegarde de configuration relayée passe par sa propre tâche
            // (`netconfig`) : la sonde périodique ne fait que relire la base.
            if let Some(agent_id) = relays.get(&target.id)
                && target.kind != crate::netconfig::KIND
            {
                delegate(&state, target, *agent_id, now);
                continue;
            }

            if target.kind == website::KIND {
                // Un site encore en file depuis le tour précédent n'y est pas
                // remis : il serait sondé deux fois de suite.
                let Some(claim) = websites.claim(target.id) else {
                    debug!(target = target.id, "website still queued, round skipped");
                    continue;
                };
                let (domain, spacing) = website::throttle::plan(target);
                let websites = websites.clone();
                let permits = permits.clone();
                let state = state.clone();
                let target = target.clone();
                tokio::spawn(async move {
                    let _pass = websites.admit(claim, &domain, spacing).await;
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return; // sémaphore fermé : arrêt du serveur
                    };
                    probe_once(state, target).await;
                });
                continue;
            }

            let Ok(permit) = permits.clone().acquire_owned().await else {
                return Ok(()); // sémaphore fermé : arrêt du serveur
            };

            let state = state.clone();
            let target = target.clone();
            tokio::spawn(async move {
                let _permit = permit;
                probe_once(state, target).await;
            });
        }

        // Ce qui reste dû après le tour : des cibles que la boucle n'a pas pu
        // lancer faute de jeton d'exécution. C'est la seule mesure de retard qui
        // ait un sens — `/metrics` la publie sous `dumbmonit_scheduler_backlog`.
        warmed = true;
        let ended = Instant::now();
        let backlog = next_run.values().filter(|due| **due <= ended).count();
        stats().scheduler_cycle(ended.duration_since(now), backlog);
    }
}

async fn probe_once(state: AppState, target: dumbmonit_proto::Target) {
    // Un service métier se calcule depuis la base, sans collecteur ni réseau.
    if target.kind == crate::business::KIND {
        crate::business::engine::probe(&state, &target).await;
        return;
    }
    let result = state.collectors.probe(&target, state.config.probe_timeout).await;
    stats().probe(&target.kind, result.is_err());

    let error_message = match result {
        Ok(samples) => {
            debug!(target = target.id, count = samples.len(), "probe succeeded");
            // Une sonde de disponibilité réussie peut constater une panne.
            let verdict = db::targets::service_failure(&samples);
            state.sink.send(samples).await;
            verdict
        }
        Err(error) => {
            // Une cible injoignable est un événement métier normal, journalisé en
            // `debug` : c'est l'alerte `host_down` qui porte l'information, pas les
            // journaux, qui seraient autrement noyés par un seul équipement éteint.
            if error.means_down() {
                debug!(target = target.id, %error, "target unreachable");
            } else {
                warn!(target = target.id, %error, "probe failed");
            }
            Some(error.to_string())
        }
    };

    if let Err(error) =
        db::targets::record_probe(&state.pool, target.id, error_message.as_deref()).await
    {
        warn!(target = target.id, ?error, "cannot record the result");
    }
}

/// Confie la sonde à l'agent relais de la cible plutôt que de l'exécuter ici.
///
/// Rien n'attend la réponse : elle arrive par l'API, qui range les mesures et
/// le verdict elle-même. Une sonde encore en vol n'est pas doublée — le relais
/// est lent ou absent, empiler n'y changerait rien.
fn delegate(state: &AppState, target: &dumbmonit_proto::Target, agent_id: TargetId, now: Instant) {
    // Même relèvement que `Registry::probe` pour le délai propre à la sonde.
    let timeout = dumbmonit_collectors::Registry::deadline_for(target, state.config.probe_timeout);
    match state.relay().enqueue(
        agent_id,
        target.clone(),
        timeout,
        false,
        now + relay::deadline_for(timeout),
    ) {
        Ok(_) => debug!(target = target.id, agent = agent_id, "probe delegated to relay"),
        Err(EnqueueError::Busy) => {
            debug!(target = target.id, agent = agent_id, "relay still busy with the previous probe")
        }
    }
}

/// Première échéance d'une cible que la boucle découvre.
///
/// Au démarrage, les cibles sont étalées sur leur période ([`initial_offset`]).
/// Une cible neuve (créée, ou remise en service, après le démarrage) est due
/// tout de suite : c'est elle que l'utilisateur regarde, et une première mesure
/// qui tarderait d'une minute ressemble à une panne du produit.
fn first_due(now: Instant, id: TargetId, interval: Duration, immediate: bool) -> Instant {
    if immediate { now } else { now + initial_offset(id, interval) }
}

/// Décalage initial déterministe, réparti sur la période d'interrogation.
///
/// Sans lui, toutes les cibles créées ensemble seraient interrogées à la même
/// seconde, à chaque cycle et indéfiniment.
fn initial_offset(id: TargetId, interval: Duration) -> Duration {
    let slots = interval.as_secs().max(1);
    Duration::from_secs((id.unsigned_abs()) % slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_spread_targets_across_the_interval() {
        let interval = Duration::from_secs(60);
        let offsets: Vec<_> = (1..=5).map(|id| initial_offset(id, interval).as_secs()).collect();
        assert_eq!(offsets, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_fresh_target_is_due_at_once_a_known_one_is_spread() {
        let now = Instant::now();
        let interval = Duration::from_secs(60);
        assert_eq!(first_due(now, 42, interval, true), now);
        assert_eq!(first_due(now, 42, interval, false), now + Duration::from_secs(42));
    }

    #[test]
    fn wake_moves_the_generation_forward() {
        let before = WAKE.load(Ordering::Relaxed);
        wake();
        assert_ne!(WAKE.load(Ordering::Relaxed), before);
    }

    #[test]
    fn offset_stays_within_the_interval() {
        let interval = Duration::from_secs(30);
        for id in [1, 29, 30, 31, 12_345, i64::MAX] {
            assert!(initial_offset(id, interval) < interval, "identifiant {id}");
        }
    }
}
