//! Sondes déléguées aux agents relais.
//!
//! Un agent posé dans un autre réseau (`relay: true`) vient chercher ici les
//! interrogations des équipements qu'on lui a confiés (`via_agent` sur la cible),
//! les exécute avec les mêmes collecteurs que le serveur, et rapporte mesures et
//! verdict. Le serveur n'ouvre toujours aucune connexion vers l'agent : c'est le
//! canal des commandes, en attente longue.
//!
//! Tout est en mémoire, à dessein : une sonde voyage avec le secret de
//! l'équipement, déchiffré. L'écrire dans la table des commandes le mettrait en
//! clair sur disque ; ici, il n'existe que le temps d'un aller-retour, et une
//! sonde que personne n'est venu chercher s'évapore avec son échéance.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dumbmonit_proto::{
    AgentCommand, BacklogAck, PlannedProbe, ProbeJob, ProbeOutcome, RelayBacklog, RelayPlan,
    Sample, Target, TargetId, apply_identity,
};
use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::collectors::{MAX_BACKFILL_MS, MAX_SKEW_AHEAD_MS, Registry};
use crate::db;
use crate::state::AppState;

/// Marge accordée au relais au-delà du délai de la sonde elle-même : le temps
/// d'une attente longue complète, plus le trajet aller-retour.
pub const RELAY_GRACE: Duration = Duration::from_secs(dumbmonit_proto::RELAY_POLL_HOLD_SECS + 10);

/// Échéance d'une sonde : passé ce délai, elle est retirée et comptée en échec.
pub fn deadline_for(probe_timeout: Duration) -> Duration {
    probe_timeout + RELAY_GRACE
}

/// Ce qu'une sonde est devenue, pour qui attendait sa réponse.
#[derive(Debug)]
pub enum JobResult {
    Done(ProbeOutcome),
    /// Le relais n'est pas venu la chercher, ou n'a pas répondu à temps.
    Expired,
}

/// Une sonde confiée à un agent.
pub struct Job {
    pub id: i64,
    pub agent_id: TargetId,
    pub target: Target,
    pub timeout: Duration,
    pub discover: bool,
    /// Relevé de la fiche d'inventaire ([`dumbmonit_proto::CMD_PROBE_INVENTORY`]).
    pub inventory: bool,
    pub deadline: Instant,
    /// Renseigné une fois l'agent venu la chercher.
    pub taken_at: Option<Instant>,
    /// Ronde multi-emplacements dont la sonde fait partie (voir
    /// [`crate::multisite`]) : son compte rendu va à la ronde, pas à la cible.
    pub round: Option<u64>,
    reply: Option<oneshot::Sender<JobResult>>,
}

impl Job {
    fn command(&self, now_ms: i64) -> AgentCommand {
        let job = ProbeJob {
            target: self.target.clone(),
            timeout_secs: self.timeout.as_secs().max(1),
            discover: self.discover,
            // Un paquet d'intégration voyage avec sa sonde : le relais n'en a
            // pas d'autre copie.
            pack: crate::packs::relay_source(&self.target.kind).map(|yaml| yaml.to_string()),
        };
        if self.inventory {
            job.into_inventory_command(self.id, now_ms)
        } else {
            job.into_command(self.id, now_ms)
        }
    }

    /// Prévient l'éventuel appelant qui attendait cette sonde.
    pub fn reply(&mut self, result: JobResult) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(result);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EnqueueError {
    /// Une sonde équivalente attend déjà ou est entre les mains de l'agent.
    Busy,
}

impl std::fmt::Display for EnqueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => {
                write!(f, "a probe of this device is already in flight through its relay")
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    next_id: i64,
    /// En attente, par agent, dans l'ordre de dépôt.
    queued: HashMap<TargetId, VecDeque<Job>>,
    /// Prises par leur agent, en attente de compte rendu.
    in_flight: HashMap<i64, Job>,
    /// Réveil des attentes longues, un par agent.
    wakers: HashMap<TargetId, Arc<Notify>>,
    /// Dernière demande de chaque agent relais, pour journaliser ses retours.
    last_poll: HashMap<TargetId, Instant>,
    /// Relais dont le réglage vient de changer : leur attente longue est
    /// rendue aussitôt, avec l'en-tête qui leur fait envoyer un lot.
    resync: HashSet<TargetId>,
    /// Dernière demande de sondes de chaque agent, quel que soit le chemin
    /// (route HTTP, démonstration) : ce que les groupes de relais lisent pour
    /// savoir qui est vivant (voir [`crate::collectors::relay_groups`]).
    contacts: HashMap<TargetId, Instant>,
}

/// Absence au-delà de laquelle un relais qui revient demander ses sondes est
/// journalisé comme reconnecté : une attente longue complète, plus une marge
/// large pour l'aller-retour d'un site distant.
pub const RECONNECT_GAP: Duration = Duration::from_secs(dumbmonit_proto::RELAY_POLL_HOLD_SECS + 35);

/// Ce que dit une demande d'un relais de sa connexion.
#[derive(Debug, PartialEq, Eq)]
pub enum PollGap {
    /// Il était là il y a un instant.
    Regular,
    /// Première demande depuis le démarrage du serveur.
    First,
    /// De retour après une absence de cette durée.
    Back(Duration),
}

/// File des sondes déléguées, partagée par le planificateur et l'API.
#[derive(Default)]
pub struct RelayHub {
    inner: Mutex<Inner>,
}

impl RelayHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Dépose une sonde pour `agent_id`. La réponse arrive sur le récepteur
    /// renvoyé, après que le serveur a rangé les mesures.
    pub fn enqueue(
        &self,
        agent_id: TargetId,
        target: Target,
        timeout: Duration,
        discover: bool,
        deadline: Instant,
    ) -> Result<oneshot::Receiver<JobResult>, EnqueueError> {
        self.push(agent_id, target, timeout, (discover, false), deadline, None)
    }

    /// Dépose le relevé de la fiche d'inventaire d'un équipement relayé : la
    /// réponse porte la fiche ([`ProbeOutcome::inventory`]), rien n'est mesuré.
    pub fn enqueue_inventory(
        &self,
        agent_id: TargetId,
        target: Target,
        timeout: Duration,
        deadline: Instant,
    ) -> Result<oneshot::Receiver<JobResult>, EnqueueError> {
        self.push(agent_id, target, timeout, (false, true), deadline, None)
    }

    /// Dépose la sonde d'une ronde multi-emplacements : même file, mais le
    /// compte rendu est remis à la ronde `round`.
    pub fn enqueue_round(
        &self,
        agent_id: TargetId,
        target: Target,
        timeout: Duration,
        deadline: Instant,
        round: u64,
    ) -> Result<oneshot::Receiver<JobResult>, EnqueueError> {
        self.push(agent_id, target, timeout, (false, false), deadline, Some(round))
    }

    fn push(
        &self,
        agent_id: TargetId,
        target: Target,
        timeout: Duration,
        (discover, inventory): (bool, bool),
        deadline: Instant,
        round: Option<u64>,
    ) -> Result<oneshot::Receiver<JobResult>, EnqueueError> {
        let mut inner = self.lock();
        // Une même cible peut être sondée par plusieurs agents à la fois (sonde
        // multi-emplacements) : le doublon s'apprécie par agent.
        let same = |job: &Job| {
            job.agent_id == agent_id
                && job.target.id == target.id
                && job.discover == discover
                && job.inventory == inventory
        };
        let queued_already = inner.queued.get(&agent_id).is_some_and(|q| q.iter().any(same));
        if queued_already || inner.in_flight.values().any(same) {
            return Err(EnqueueError::Busy);
        }
        inner.next_id += 1;
        let id = inner.next_id;
        let (tx, rx) = oneshot::channel();
        inner.queued.entry(agent_id).or_default().push_back(Job {
            id,
            agent_id,
            target,
            timeout,
            discover,
            inventory,
            deadline,
            taken_at: None,
            round,
            reply: Some(tx),
        });
        inner.waker(agent_id).notify_one();
        Ok(rx)
    }

    /// Remet à l'agent tout ce qui l'attend, en patientant au plus `hold` si la
    /// file est vide. Les sondes remises passent « en vol » jusqu'au compte rendu.
    pub async fn take(&self, agent_id: TargetId, hold: Duration) -> Vec<AgentCommand> {
        let until = Instant::now() + hold;
        self.lock().contacts.insert(agent_id, Instant::now());
        loop {
            let waker = {
                let mut inner = self.lock();
                let now_ms = chrono::Utc::now().timestamp_millis();
                let taken = Instant::now();
                let jobs: Vec<Job> = inner.queued.remove(&agent_id).unwrap_or_default().into();
                if !jobs.is_empty() {
                    let mut commands = Vec::with_capacity(jobs.len());
                    for mut job in jobs {
                        job.taken_at = Some(taken);
                        commands.push(job.command(now_ms));
                        inner.in_flight.insert(job.id, job);
                    }
                    return commands;
                }
                if inner.resync.contains(&agent_id) {
                    return Vec::new();
                }
                inner.waker(agent_id)
            };
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Vec::new();
            }
            if tokio::time::timeout(remaining, waker.notified()).await.is_err() {
                return Vec::new();
            }
        }
    }

    /// Le réglage de ce relais vient de changer (passerelle, adresse du site) :
    /// son attente longue en cours, ou la prochaine, est rendue aussitôt, et
    /// [`RelayHub::take_resync`] le dit à la route, qui le signale au relais.
    pub fn nudge(&self, agent_id: TargetId) {
        let mut inner = self.lock();
        inner.resync.insert(agent_id);
        inner.waker(agent_id).notify_one();
    }

    /// Vrai, une seule fois, si le réglage de ce relais a changé depuis sa
    /// dernière demande.
    pub fn take_resync(&self, agent_id: TargetId) -> bool {
        self.lock().resync.remove(&agent_id)
    }

    /// Note qu'un relais vient chercher ses sondes, et dit s'il revient de loin.
    pub fn note_poll(&self, agent_id: TargetId, now: Instant) -> PollGap {
        let mut inner = self.lock();
        match inner.last_poll.insert(agent_id, now) {
            None => PollGap::First,
            Some(previous) => {
                let gap = now.saturating_duration_since(previous);
                if gap > RECONNECT_GAP { PollGap::Back(gap) } else { PollGap::Regular }
            }
        }
    }

    /// Retire une sonde en vol pour la clore. `None` si elle n'existe pas ou
    /// n'appartient pas à cet agent — un agent ne rend jamais compte pour un autre.
    pub fn complete(&self, agent_id: TargetId, id: i64) -> Option<Job> {
        let mut inner = self.lock();
        match inner.in_flight.get(&id) {
            Some(job) if job.agent_id == agent_id => inner.in_flight.remove(&id),
            _ => None,
        }
    }

    /// Retire et renvoie les sondes dont l'échéance est passée, en attente
    /// comme en vol.
    pub fn expire(&self, now: Instant) -> Vec<Job> {
        let mut inner = self.lock();
        let mut expired = Vec::new();
        for queue in inner.queued.values_mut() {
            let mut kept = VecDeque::new();
            for job in queue.drain(..) {
                if job.deadline <= now { expired.push(job) } else { kept.push_back(job) }
            }
            *queue = kept;
        }
        inner.queued.retain(|_, queue| !queue.is_empty());
        let late: Vec<i64> =
            inner.in_flight.iter().filter(|(_, j)| j.deadline <= now).map(|(id, _)| *id).collect();
        for id in late {
            if let Some(job) = inner.in_flight.remove(&id) {
                expired.push(job);
            }
        }
        expired
    }

    /// Dernière demande de sondes de chaque agent relais.
    pub fn contacts(&self) -> HashMap<TargetId, Instant> {
        self.lock().contacts.clone()
    }

    /// Nombre de sondes en attente ou en vol pour un agent.
    pub fn pending(&self, agent_id: TargetId) -> usize {
        let inner = self.lock();
        inner.queued.get(&agent_id).map_or(0, VecDeque::len)
            + inner.in_flight.values().filter(|j| j.agent_id == agent_id).count()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Rien n'est tenu à travers un `await` : un verrou empoisonné ne peut venir
        // que d'une panique dans une section triviale, on continue avec l'état tel quel.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Inner {
    fn waker(&mut self, agent_id: TargetId) -> Arc<Notify> {
        self.wakers.entry(agent_id).or_default().clone()
    }
}

/// Message d'erreur d'une sonde restée sans réponse. Le préfixe « Timed out »
/// est celui que l'interface classe comme « injoignable » : sans relais, on ne
/// sait rien de plus de l'équipement.
pub fn expired_message(job: &Job) -> String {
    match job.taken_at {
        Some(_) => format!(
            "Timed out: relay agent {} did not report the probe within {}s",
            job.agent_id,
            deadline_for(job.timeout).as_secs()
        ),
        None => format!(
            "Timed out: relay agent {} did not pick up the probe within {}s (is it running with relay enabled?)",
            job.agent_id,
            deadline_for(job.timeout).as_secs()
        ),
    }
}

/// Range le compte rendu d'une sonde exactement comme si le serveur l'avait
/// exécutée : mesures vers la base de séries, verdict sur la cible, profil s'il
/// a été reconnu. Puis répond à qui attendait.
pub async fn settle(state: &AppState, mut job: Job, result: JobResult) {
    // Relevé d'inventaire : son demandeur range la fiche ; ni mesure ni verdict.
    if job.inventory {
        job.reply(result);
        return;
    }
    let target = job.target.clone();
    if let Some(round) = job.round {
        let outcome = crate::multisite::from_relay(state, &job, &result);
        crate::stats::stats().probe(&target.kind, !outcome.is_up());
        crate::multisite::deliver(
            state,
            target.id,
            round,
            crate::multisite::Location::Agent(job.agent_id),
            outcome,
        )
        .await;
        job.reply(result);
        return;
    }
    // Relevé de configuration (`netconfig`) : son demandeur range le texte et
    // le verdict lui-même ; rien ne part vers la base de séries.
    if target.kind == crate::netconfig::KIND && !job.discover {
        job.reply(result);
        return;
    }
    // Le moniteur a changé de relais entre-temps (bascule d'un groupe de
    // relais, relais changé à la main) : le compte rendu — ou l'échéance —
    // de l'ancien n'écrase pas le verdict que le nouveau va rendre.
    if !job.discover && !still_relayed_by(state, target.id, job.agent_id).await {
        debug!(target = target.id, agent = job.agent_id, "result of a former relay ignored");
        job.reply(result);
        return;
    }
    match &result {
        JobResult::Done(outcome) => {
            if job.discover {
                match &outcome.profile_id {
                    Some(profile_id) if outcome.error.is_none() => {
                        match db::targets::set_profile(&state.pool, target.id, profile_id).await {
                            Ok(()) => {
                                info!(target = target.id, profile = %profile_id, "profile detected through relay")
                            }
                            Err(error) => {
                                warn!(target = target.id, ?error, "profile detected but not saved")
                            }
                        }
                    }
                    _ => {
                        debug!(target = target.id, error = ?outcome.error, "no profile through relay")
                    }
                }
            } else {
                let error = outcome.error.as_deref();
                // Une sonde de disponibilité réussie peut constater une panne.
                let mut verdict = outcome.error.clone();
                if error.is_none() {
                    let samples = prepare(
                        &state.collectors,
                        &target,
                        outcome.samples.clone(),
                        chrono::Utc::now().timestamp_millis(),
                    );
                    verdict = db::targets::service_failure(&samples);
                    debug!(
                        target = target.id,
                        agent = job.agent_id,
                        count = samples.len(),
                        "relayed probe succeeded"
                    );
                    state.sink.send(samples).await;
                } else {
                    debug!(target = target.id, agent = job.agent_id, error, "relayed probe failed");
                }
                crate::stats::stats().probe(&target.kind, error.is_some());
                let error = verdict.as_deref();
                if let Err(error) = db::targets::record_probe(&state.pool, target.id, error).await {
                    warn!(target = target.id, ?error, "cannot record the relayed result");
                }
            }
        }
        JobResult::Expired => {
            if !job.discover {
                let message = expired_message(&job);
                debug!(target = target.id, agent = job.agent_id, %message, "relayed probe expired");
                crate::stats::stats().probe(&target.kind, true);
                if let Err(error) =
                    db::targets::record_probe(&state.pool, target.id, Some(&message)).await
                {
                    warn!(target = target.id, ?error, "cannot record the relayed result");
                }
            }
        }
    }
    job.reply(result);
}

/// Vrai si `agent_id` est toujours le relais qui sonde ce moniteur. Une base
/// illisible ne fait rien perdre : le résultat est rangé comme avant.
async fn still_relayed_by(state: &AppState, target_id: TargetId, agent_id: TargetId) -> bool {
    match db::relay_groups::route(&state.pool, target_id).await {
        Ok(route) => route == db::relay_groups::Route::Relay(agent_id),
        Err(error) => {
            warn!(target = target_id, ?error, "cannot read the relay of the monitor");
            true
        }
    }
}

/// Planning des sondes de ce relais, remis pour qu'il le garde (chiffré) et
/// continue de sonder pendant une coupure du lien.
///
/// Exactement ce que le planificateur lui confierait : les cibles actives qui
/// passent par lui, sauf la sauvegarde de configuration (qui a sa propre
/// tâche) et les sondes multi-emplacements (dont la décision se prend ici).
pub async fn plan_for(state: &AppState, agent_id: TargetId) -> anyhow::Result<RelayPlan> {
    let relays = db::targets::relay_map(&state.pool).await?;
    let multisite = db::multisite::all(&state.pool).await?;
    let probes = db::targets::list_enabled(&state.pool, &state.cipher)
        .await?
        .into_iter()
        .filter(|target| relays.get(&target.id) == Some(&agent_id))
        .filter(|target| target.kind != crate::netconfig::KIND)
        .filter(|target| {
            !(multisite.contains_key(&target.id) && crate::multisite::supports(&target.kind))
        })
        .map(|target| {
            let timeout =
                dumbmonit_collectors::Registry::deadline_for(&target, state.config.probe_timeout);
            let pack = crate::packs::relay_source(&target.kind).map(|yaml| yaml.to_string());
            PlannedProbe { target, timeout_secs: timeout.as_secs().max(1), pack }
        })
        .collect();
    Ok(RelayPlan { probes, issued_at_ms: chrono::Utc::now().timestamp_millis() })
}

/// Range un lot de résultats obtenus par le relais pendant une coupure.
///
/// - **Dédoublonnage** : chaque résultat porte le numéro de séquence du tampon
///   du relais ; ce qui ne dépasse pas le dernier numéro reçu (accusé perdu,
///   lot renvoyé) est écarté sans rien écrire.
/// - **Horodatages d'origine** : les échantillons passent par [`prepare`],
///   comme une sonde relayée ordinaire — identité de la cible imposée, fenêtre
///   de rattrapage de [`MAX_BACKFILL_MS`] (30 jours).
/// - **Garde-fou** : un résultat pour un équipement qui ne passe pas (ou plus)
///   par ce relais est ignoré ; un relais n'écrit jamais dans les séries d'un
///   autre.
///
/// Le verdict courant des équipements (`last_error`) n'est pas touché : il
/// appartient aux sondes du présent, que le serveur a reprises.
pub async fn ingest_backlog(
    state: &AppState,
    agent_id: TargetId,
    backlog: RelayBacklog,
) -> anyhow::Result<BacklogAck> {
    let previous = db::relay_backlog::cursor(&state.pool, agent_id).await?;
    let same_spool = previous.as_ref().filter(|c| c.spool_id == backlog.spool_id);
    if previous.is_some() && same_spool.is_none() {
        info!(agent = agent_id, "relay buffer replaced (reinstalled relay?): numbering restarts");
    }
    let known = same_spool.map_or(0, |c| c.last_seq);
    let dropped_before = same_spool.map_or(0, |c| c.dropped);

    let relays = db::targets::relay_map(&state.pool).await?;
    let mut results = backlog.results;
    results.sort_by_key(|result| result.seq);
    // Chaque équipement n'est lu qu'une fois par lot.
    let wanted: HashSet<TargetId> = results
        .iter()
        .filter(|result| relays.get(&result.target_id) == Some(&agent_id))
        .map(|result| result.target_id)
        .collect();
    let mut targets: HashMap<TargetId, Target> = HashMap::with_capacity(wanted.len());
    for id in wanted {
        if let Some(target) = db::targets::get(&state.pool, &state.cipher, id).await? {
            targets.insert(id, target);
        }
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut ack = BacklogAck { acked_seq: known, ..BacklogAck::default() };
    let mut samples = Vec::new();
    for result in results {
        if result.seq <= ack.acked_seq {
            ack.duplicates += 1;
            continue;
        }
        ack.acked_seq = result.seq;
        if relays.get(&result.target_id) != Some(&agent_id) {
            ack.ignored += 1;
            continue;
        }
        let target = targets
            .get(&result.target_id)
            .filter(|target| target.enabled && target.kind != crate::netconfig::KIND);
        let Some(target) = target else {
            ack.ignored += 1;
            continue;
        };
        samples.extend(prepare(&state.collectors, target, result.outcome.samples, now_ms));
        ack.accepted += 1;
    }

    let written = samples.len();
    state.sink.send(samples).await;
    let cursor = db::relay_backlog::BacklogCursor {
        spool_id: backlog.spool_id,
        last_seq: ack.acked_seq,
        dropped: backlog.dropped,
    };
    if previous.as_ref() != Some(&cursor) {
        db::relay_backlog::save(&state.pool, agent_id, &cursor).await?;
    }
    if backlog.dropped > dropped_before {
        warn!(
            agent = agent_id,
            lost = backlog.dropped - dropped_before,
            "the relay buffer filled up during the outage: the oldest results were lost"
        );
    }
    debug!(
        agent = agent_id,
        accepted = ack.accepted,
        duplicates = ack.duplicates,
        ignored = ack.ignored,
        samples = written,
        "relay backlog received"
    );
    Ok(ack)
}

/// Prépare les mesures rapportées par le relais : les étiquettes d'identité de
/// la cible priment sur ce que l'agent a envoyé — même garde-fou qu'à
/// l'ingestion, un relais ne peut pas écrire dans les séries d'une autre cible —
/// et une valeur non finie ferait rejeter le lot entier.
///
/// Les étiquettes sont celles du registre du serveur, sans les options du type :
/// les `tag_*` que l'agent relais a posés d'après ses propres règles sont retirés
/// (`apply_identity`).
pub fn prepare(
    registry: &Registry,
    target: &Target,
    samples: Vec<Sample>,
    now_ms: i64,
) -> Vec<Sample> {
    let base_labels = registry.base_labels(target);
    let oldest = now_ms - MAX_BACKFILL_MS;
    let newest = now_ms + MAX_SKEW_AHEAD_MS;
    samples
        .into_iter()
        // Même fenêtre que pour les agents en poussée : une horloge déréglée sur
        // le relais écrirait dans un passé ou un futur arbitraire.
        .filter(|sample| {
            sample.value.is_finite() && sample.ts_ms >= oldest && sample.ts_ms <= newest
        })
        .map(|mut sample| {
            apply_identity(&base_labels, &mut sample.labels);
            sample
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dumbmonit_proto::{Credential, MetricKind};

    use super::*;

    fn target(id: TargetId) -> Target {
        Target {
            id,
            name: format!("cible-{id}"),
            address: "10.0.0.1".into(),
            kind: "http".into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: BTreeMap::from([("salle".to_string(), "cave".to_string())]),
            credential: Credential::ApiToken { token: "s3cr3t".into() },
            group_name: String::new(),
            position: 0,
        }
    }

    #[tokio::test]
    async fn a_queued_probe_is_handed_to_its_agent_with_its_secret() {
        let hub = RelayHub::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        let rx =
            hub.enqueue(9, target(1), Duration::from_secs(10), false, deadline).expect("dépôt");
        assert_eq!(hub.pending(9), 1);

        // Un autre agent ne voit rien.
        assert!(hub.take(8, Duration::from_millis(10)).await.is_empty());

        let commands = hub.take(9, Duration::from_millis(10)).await;
        assert_eq!(commands.len(), 1);
        let job = ProbeJob::from_command(&commands[0]).expect("sonde");
        assert_eq!(job.target.id, 1);
        assert_eq!(job.timeout_secs, 10);
        assert_eq!(job.target.credential, Credential::ApiToken { token: "s3cr3t".into() });
        // Prise : toujours comptée, mais plus dans la file.
        assert_eq!(hub.pending(9), 1);
        assert!(hub.take(9, Duration::from_millis(10)).await.is_empty());

        // Le compte rendu clôt la sonde et réveille l'appelant.
        let mut job = hub.complete(9, commands[0].id).expect("en vol");
        job.reply(JobResult::Done(ProbeOutcome {
            duration_ms: 3,
            error: None,
            samples: Vec::new(),
            profile_id: None,
            netconfig: None,
            inventory: Vec::new(),
        }));
        assert!(matches!(rx.await, Ok(JobResult::Done(_))));
        assert_eq!(hub.pending(9), 0);
    }

    #[tokio::test]
    async fn a_long_poll_wakes_up_when_a_probe_arrives() {
        let hub = Arc::new(RelayHub::new());
        let waiter = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.take(9, Duration::from_secs(30)).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = Instant::now();
        hub.enqueue(
            9,
            target(1),
            Duration::from_secs(10),
            false,
            started + Duration::from_secs(30),
        )
        .expect("dépôt");
        let commands = waiter.await.expect("tâche");
        assert_eq!(commands.len(), 1);
        // Bien avant la fin de l'attente longue (30 s), même sur une machine chargée.
        assert!(started.elapsed() < Duration::from_secs(10), "réveil immédiat attendu");
    }

    #[tokio::test]
    async fn a_changed_setting_ends_the_long_poll_once_and_says_so() {
        let hub = Arc::new(RelayHub::new());
        let waiter = {
            let hub = hub.clone();
            tokio::spawn(async move { hub.take(9, Duration::from_secs(30)).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = Instant::now();
        hub.nudge(9);
        assert!(waiter.await.expect("tâche").is_empty());
        // Bien avant la fin de l'attente longue (30 s), même sur une machine chargée.
        assert!(started.elapsed() < Duration::from_secs(10), "réveil immédiat attendu");
        assert!(!hub.take_resync(8), "un autre relais n'est pas concerné");
        assert!(hub.take_resync(9));
        assert!(!hub.take_resync(9), "une seule fois");
        // L'attente suivante dure de nouveau.
        let started = Instant::now();
        assert!(hub.take(9, Duration::from_millis(200)).await.is_empty());
        assert!(started.elapsed() >= Duration::from_millis(150));
    }

    #[tokio::test]
    async fn a_duplicate_probe_is_refused_until_the_first_is_settled() {
        let hub = RelayHub::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        hub.enqueue(9, target(1), Duration::from_secs(10), false, deadline).expect("dépôt");
        assert_eq!(
            hub.enqueue(9, target(1), Duration::from_secs(10), false, deadline).err(),
            Some(EnqueueError::Busy)
        );
        // Une identification n'est pas une mesure : elle passe.
        hub.enqueue(9, target(1), Duration::from_secs(10), true, deadline).expect("identification");
        // Une autre cible aussi.
        hub.enqueue(9, target(2), Duration::from_secs(10), false, deadline).expect("autre cible");
        assert_eq!(hub.pending(9), 3);
        // La même cible confiée à un autre agent (sonde multi-emplacements) aussi.
        hub.enqueue_round(8, target(1), Duration::from_secs(10), deadline, 1).expect("autre agent");
        assert_eq!(hub.pending(8), 1);
    }

    #[tokio::test]
    async fn probes_past_their_deadline_are_expired_queued_or_in_flight() {
        let hub = RelayHub::new();
        let now = Instant::now();
        hub.enqueue(9, target(1), Duration::from_secs(10), false, now + Duration::from_secs(1))
            .expect("dépôt");
        hub.enqueue(9, target(2), Duration::from_secs(10), false, now + Duration::from_secs(100))
            .expect("dépôt");
        // La première est prise par l'agent, la seconde reste en file.
        let commands = hub.take(9, Duration::from_millis(10)).await;
        assert_eq!(commands.len(), 2);
        hub.enqueue(9, target(3), Duration::from_secs(10), false, now + Duration::from_secs(1))
            .expect("dépôt");

        assert!(hub.expire(now).is_empty(), "rien n'est échu à l'instant du dépôt");
        let expired = hub.expire(now + Duration::from_secs(2));
        let mut ids: Vec<_> = expired.iter().map(|j| j.target.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 3]);
        assert_eq!(hub.pending(9), 1);

        // Le message dit si l'agent est venu ou non.
        let taken = expired.iter().find(|j| j.target.id == 1).unwrap();
        assert!(expired_message(taken).starts_with("Timed out"));
        assert!(expired_message(taken).contains("did not report"));
        let never = expired.iter().find(|j| j.target.id == 3).unwrap();
        assert!(expired_message(never).contains("did not pick up"));

        // Un compte rendu tardif ne trouve plus rien.
        assert!(hub.complete(9, commands[0].id).is_none());
    }

    #[test]
    fn a_relay_coming_back_after_a_long_absence_is_told_apart() {
        let hub = RelayHub::new();
        let start = Instant::now();
        assert_eq!(hub.note_poll(9, start), PollGap::First);
        // Une attente longue complète puis la demande suivante : rien à dire.
        let next = start + Duration::from_secs(26);
        assert_eq!(hub.note_poll(9, next), PollGap::Regular);
        let back = next + Duration::from_secs(300);
        assert_eq!(hub.note_poll(9, back), PollGap::Back(Duration::from_secs(300)));
        assert_eq!(hub.note_poll(8, back), PollGap::First, "chaque relais a son compte");
    }

    #[tokio::test]
    async fn a_report_from_another_agent_is_ignored() {
        let hub = RelayHub::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        hub.enqueue(9, target(1), Duration::from_secs(10), false, deadline).expect("dépôt");
        let commands = hub.take(9, Duration::ZERO).await;
        assert_eq!(commands.len(), 1);
        assert!(hub.complete(8, commands[0].id).is_none());
        assert!(hub.complete(9, commands[0].id).is_some());
    }

    #[test]
    fn relayed_samples_get_the_target_identity_and_drop_non_finite_values() {
        let samples = vec![
            Sample::new("http_status", 200.0, MetricKind::Gauge, 1_000)
                .with_label("target", "42")
                .with_label("host", "usurpateur")
                .with_label("tag_port", "8443"),
            Sample::new("mauvais", f64::NAN, MetricKind::Gauge, 1_000),
        ];
        let prepared = prepare(&Registry::new(), &target(7), samples, 1_000);
        assert_eq!(prepared.len(), 1);
        assert_eq!(prepared[0].labels.get("target").map(String::as_str), Some("7"));
        assert_eq!(prepared[0].labels.get("host").map(String::as_str), Some("cible-7"));
        assert_eq!(prepared[0].labels.get("tag_salle").map(String::as_str), Some("cave"));
        // L'identité forgée reste visible sous `exported_*`, sans rien écraser ;
        // un `tag_*` que la cible n'a pas disparaît.
        assert_eq!(prepared[0].labels.get("exported_host").map(String::as_str), Some("usurpateur"));
        assert!(!prepared[0].labels.contains_key("tag_port"));
    }

    #[test]
    fn relayed_samples_outside_the_accepted_time_window_are_dropped() {
        let now = 10_000_000_000_000;
        let samples = vec![
            Sample::new("ok", 1.0, MetricKind::Gauge, now),
            Sample::new("limite_basse", 1.0, MetricKind::Gauge, now - MAX_BACKFILL_MS),
            Sample::new("trop_ancien", 1.0, MetricKind::Gauge, now - MAX_BACKFILL_MS - 1),
            Sample::new("limite_haute", 1.0, MetricKind::Gauge, now + MAX_SKEW_AHEAD_MS),
            Sample::new("futur", 1.0, MetricKind::Gauge, now + MAX_SKEW_AHEAD_MS + 1),
        ];
        let prepared = prepare(&Registry::new(), &target(7), samples, now);
        let names: Vec<&str> = prepared.iter().map(|s| s.metric.as_str()).collect();
        assert_eq!(names, ["ok", "limite_basse", "limite_haute"]);
    }
}
