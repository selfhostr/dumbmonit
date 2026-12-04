//! Réception des lots poussés par les agents.
//!
//! Ce module porte toute la logique — authentification, enregistrement
//! automatique, mise en forme des échantillons — pour que le gestionnaire HTTP ne
//! soit qu'une façade et reste vérifiable d'un coup d'œil.

use std::collections::BTreeMap;

use dumbmonit_proto::{
    AgentIdentity, ENROLMENT_PENDING, ENROLMENT_REJECTED, MAX_BATCH_SAMPLES, MAX_HARDWARE_DISKS,
    MAX_INVENTORY_PACKAGES, MetricKind, PUSH_PROTOCOL_VERSION, PushAck, PushBatch, Sample,
    SoftwareInventory, Target,
};

use crate::crypto::Cipher;
use crate::db;
use crate::db::Db;
use crate::tsdb::SampleSink;

use super::enrolment::{EnrolOrigin, Refusal};
use super::eventlog;
use super::modules::{self, Module};
use super::scripts;
use super::store::RegisterError;
use super::{store, token};
use crate::collectors::{MAX_BACKFILL_MS, MAX_SKEW_AHEAD_MS};

#[derive(Debug)]
pub enum IngestError {
    /// Jeton absent, inconnu ou révoqué.
    Unauthorized,
    /// Jeton valide, mais cette machine-là n'est pas celle qu'il prétend être —
    /// ou son jeton ne peut plus enrôler. Distinct de [`Self::Unauthorized`] :
    /// changer de jeton n'y changerait rien, il faut une décision humaine.
    Forbidden(String),
    /// Lot compréhensible mais invalide. Le réémettre à l'identique échouerait
    /// pareillement : l'agent doit l'abandonner.
    BadRequest(String),
    /// La machine attend la validation d'un administrateur (403, message
    /// [`ENROLMENT_PENDING`]). Distinct de [`Self::Forbidden`] : ce n'est pas un
    /// échec, il ne doit compter ni comme tentative ratée ni comme refus.
    Pending(String),
    /// Trop de demandes : débit du jeton dépassé ou liste d'attente pleine
    /// (429). L'agent garde ses mesures et réessaie plus tard.
    TooMany(String),
    Internal(anyhow::Error),
}

/// Ce que le serveur répond à un agent lié dont il ne reconnaît pas le secret.
///
/// Défini dans `dumbmonit_proto` : l'agent le reconnaît pour décider d'oublier
/// son secret, il doit donc être le même des deux côtés.
pub use dumbmonit_proto::BINDING_MISMATCH;

/// Ce que le serveur répond à une machine connue mais jamais liée à son agent
/// (enrôlée avant la liaison). Même destinataire : la personne qui lit le journal.
pub const NOT_BOUND: &str = "This machine was enrolled before agent binding and was never bound to \
     its agent installation, so the server no longer accepts it. Re-enrol this host: open its \
     device page in DumbMonit, click 'Allow re-enrolment', then restart the agent (re-run the \
     install command first if the agent is older than binding).";

/// Ce que le serveur répond à un binaire qui ne sait pas recevoir de secret.
pub const AGENT_TOO_OLD: &str = "This agent is too old to be bound to its machine, and the server \
     no longer accepts unbound agents. Re-run the install command from DumbMonit to update it; \
     for a machine already listed, click 'Allow re-enrolment' on its device page first.";

/// Ce que le serveur répond quand trop de machines attendent déjà leur
/// validation.
pub const TOO_MANY_PENDING: &str = "Too many machines are already waiting for approval on this \
     server. An administrator must accept or reject them in DumbMonit (Settings > Agents) before \
     new ones can ask; the agent retries on its own.";

/// Ce que le serveur répond quand un jeton dépasse son débit d'enrôlement.
pub const ENROLMENT_RATE_LIMITED: &str = "Too many machines enrolled with this token in the last \
     hour; the agent retries later. An administrator was notified (enrolment burst).";

impl From<RegisterError> for IngestError {
    fn from(error: RegisterError) -> Self {
        match error {
            RegisterError::BindingMismatch => Self::Forbidden(BINDING_MISMATCH.to_string()),
            RegisterError::NotBound => Self::Forbidden(NOT_BOUND.to_string()),
            RegisterError::AgentTooOld => Self::Forbidden(AGENT_TOO_OLD.to_string()),
            RegisterError::EnrolmentDenied(denied) => Self::Forbidden(denied.message().to_string()),
            RegisterError::Held(refusal) => match refusal {
                Refusal::Pending => Self::Pending(ENROLMENT_PENDING.to_string()),
                Refusal::Rejected => Self::Forbidden(ENROLMENT_REJECTED.to_string()),
                Refusal::TooManyPending => Self::TooMany(TOO_MANY_PENDING.to_string()),
                Refusal::RateLimited => Self::TooMany(ENROLMENT_RATE_LIMITED.to_string()),
                Refusal::Dormant => {
                    Self::Forbidden(store::EnrolmentDenied::Dormant.message().to_string())
                }
            },
            RegisterError::Internal(error) => Self::Internal(error),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for IngestError {
    fn from(error: E) -> Self {
        Self::Internal(error.into())
    }
}

/// Enrôlement sur le canal chiffré : même contrôle qu'un premier lot (jeton,
/// liaison, garde de l'enrôlement), sans mesure. Rend la machine, créée au
/// besoin, et le secret de liaison si celui-ci vient d'être attribué.
pub async fn enrol(
    pool: &Db,
    cipher: &Cipher,
    bearer: Option<&str>,
    agent_secret: Option<&str>,
    identity: &AgentIdentity,
    origin: &EnrolOrigin,
) -> Result<store::Registration, IngestError> {
    if identity.hostname.trim().is_empty() {
        return Err(IngestError::BadRequest("The host name is required.".to_string()));
    }
    let presented = token::extract_bearer(bearer).ok_or(IngestError::Unauthorized)?;
    let token_id = store::find_active_token(pool, &token::fingerprint(presented))
        .await?
        .ok_or(IngestError::Unauthorized)?;
    let secret = token::extract_secret(agent_secret);
    let registration =
        store::register_with(pool, cipher, identity, token_id, secret, origin).await?;
    store::touch_token(pool, token_id).await?;
    Ok(registration)
}

/// Client (MSP) du jeton d'enrôlement présenté, `None` si le jeton est absent,
/// inconnu ou révoqué. Sert à refuser qu'un relais enrôle une machine pour un
/// autre client que le sien.
pub async fn token_client_of(pool: &Db, bearer: Option<&str>) -> anyhow::Result<Option<i64>> {
    let Some(presented) = token::extract_bearer(bearer) else { return Ok(None) };
    let Some(token_id) = store::find_active_token(pool, &token::fingerprint(presented)).await?
    else {
        return Ok(None);
    };
    Ok(Some(crate::auth::clients::token_client(pool, token_id).await?))
}

/// Accepte un lot : vérifie le jeton, rattache la machine, range les mesures.
///
/// Une machine inconnue passe d'abord par la garde de l'enrôlement : tant
/// qu'elle attend sa validation, son lot est refusé et rien n'est rangé.
pub async fn ingest(
    pool: &Db,
    cipher: &Cipher,
    sink: &SampleSink,
    bearer: Option<&str>,
    agent_secret: Option<&str>,
    batch: PushBatch,
    origin: &EnrolOrigin,
) -> Result<PushAck, IngestError> {
    validate(&batch).map_err(IngestError::BadRequest)?;

    let presented = token::extract_bearer(bearer).ok_or(IngestError::Unauthorized)?;
    let token_id = store::find_active_token(pool, &token::fingerprint(presented))
        .await?
        .ok_or(IngestError::Unauthorized)?;

    let registration = store::register_with(
        pool,
        cipher,
        &batch.identity,
        token_id,
        token::extract_secret(agent_secret),
        origin,
    )
    .await?;
    if registration.created {
        tracing::info!(
            cible = registration.target_id,
            hote = batch.identity.hostname,
            systeme = batch.identity.os,
            "nouvelle machine enregistrée par son agent"
        );
    }

    let target =
        db::targets::get(pool, cipher, registration.target_id).await?.ok_or_else(|| {
            IngestError::Internal(anyhow::anyhow!("target not found after registration"))
        })?;

    // L'inventaire logiciel du jour, s'il accompagne le lot : gardé pour la
    // recherche de failles (`vulns/`), jamais écrit dans VictoriaMetrics.
    if let Some(inventory) = batch.inventory.as_ref().and_then(sanitize_inventory) {
        crate::vulns::store::save_agent_inventory(pool, target.id, &inventory).await?;
        crate::inventory::record_agent(pool, target.id, &batch.identity, &inventory).await;
    }

    let received_at_ms = chrono::Utc::now().timestamp_millis();
    let (machine, services) = split_by_module(batch.samples);

    // Les mesures de la machine restent sous l'hôte ; celles de chaque service
    // détecté partent sous son propre appareil, créé au besoin.
    let mut states = modules::states(pool, target.id).await?;
    let (mut samples, mut accepted) = prepare(&target, machine, received_at_ms);
    for (module, readings) in services.into_values() {
        modules::mark_seen(pool, target.id, module.id, received_at_ms).await?;
        let state = states.entry(module.id.to_string()).or_insert_with(|| modules::ModuleState {
            module: module.id.to_string(),
            enabled: None,
            target_id: None,
            last_seen_ms: None,
        });
        state.last_seen_ms = Some(received_at_ms);
        if !state.wanted() {
            // Décoché : rien n'est gardé, ni sous le service ni sous l'hôte.
            continue;
        }
        let child = modules::ensure_device(pool, cipher, &target, module, state).await?;
        state.target_id = Some(child);
        let Some(child) = db::targets::get(pool, cipher, child).await? else {
            continue;
        };
        let (prepared, count) = prepare(&child, readings, received_at_ms);
        samples.extend(prepared);
        accepted += count;
        db::targets::record_probe(pool, child.id, None).await?;
    }

    // Journal d'événements Windows : les événements reçus sont rangés, puis la
    // jauge de chaque sévérité est réécrite à chaque lot d'une machine qui a
    // des règles, pour que l'alerte retombe quand les événements cessent.
    if let Some(report) = batch.event_log.as_ref().filter(|report| !report.is_empty()) {
        eventlog::record(pool, target.id, report, received_at_ms).await?;
    }
    samples.extend(eventlog::gauges(pool, &target, received_at_ms).await?);
    // Les règles ne partent que vers une machine Windows : ailleurs, l'agent n'a
    // pas de journal à lire et l'accusé reste celui d'avant.
    let event_rules = if batch.identity.os.eq_ignore_ascii_case("windows") {
        Some(eventlog::agent_rules(pool, target.id).await?)
    } else {
        None
    };

    // Contrôles personnalisés confiés à cette machine, et les verdicts qu'elle
    // en rapporte : seuls ceux de ses propres contrôles sont retenus.
    let script_checks = scripts::offered(pool, cipher, target.id, received_at_ms).await?;
    if let Some(results) = batch.script_results {
        let verdicts = scripts::record(pool, target.id, &script_checks, results, received_at_ms);
        samples.extend(verdicts.await?);
    }

    sink.send(samples).await;
    let previous_ms = store::last_seen_ms(pool, target.id).await?;
    store::record_batch(pool, target.id, received_at_ms, accepted).await?;
    note_return(&target, previous_ms, received_at_ms);
    store::touch_token(pool, token_id).await?;
    // La même trace que pour une interrogation classique : l'interface affiche
    // « vu à » sans avoir à connaître la particularité des cibles en poussée.
    db::targets::record_probe(pool, target.id, None).await?;

    Ok(PushAck {
        target_id: target.id,
        accepted,
        interval_secs: target.interval.as_secs(),
        registered: registration.created,
        // Seule occasion de voir le secret : le serveur n'en garde que
        // l'empreinte, et ne saura jamais le redonner.
        agent_secret: registration.issued_secret,
        bound: registration.bound,
        disabled_modules: modules::disabled(&states),
        // Le mode relais réglé dans l'interface : l'agent l'applique à chaud.
        relay: store::relay_setting(pool, target.id).await?,
        event_rules,
        // Posée par la route, qui connaît les binaires livrés : `selfupdate`.
        agent_update: None,
        // La collecte de journaux réglée dans l'interface (désactivée par défaut).
        logs: Some(super::logs::setting(pool, target.id).await?),
        // Posée par la route, qui sait si le canal est chiffré : `api/ingest.rs`.
        sentinel: None,
        script_checks: Some(script_checks.into_iter().map(|offered| offered.check).collect()),
    })
}

/// Journalise le retour d'une machine restée muette au-delà de son délai de
/// fraîcheur, avec la durée de la coupure. Une ligne par retour : un lot
/// ordinaire ne laisse aucune trace.
fn note_return(target: &Target, previous_ms: Option<i64>, received_at_ms: i64) -> bool {
    let Some(previous_ms) = previous_ms else { return false };
    let gap_ms = received_at_ms.saturating_sub(previous_ms).max(0) as u64;
    let gap = std::time::Duration::from_millis(gap_ms);
    if gap <= super::staleness_deadline(target.interval) {
        return false;
    }
    tracing::info!(
        target = target.id,
        name = %target.name,
        outage = %super::human_duration(gap),
        "agent back online"
    );
    true
}

/// Mesures d'un lot réparties par module, la machine à part.
type Split = (Vec<Sample>, BTreeMap<&'static str, (&'static Module, Vec<Sample>)>);

/// Sépare les mesures de la machine de celles de chacun de ses services.
fn split_by_module(samples: Vec<Sample>) -> Split {
    let mut machine = Vec::with_capacity(samples.len());
    let mut services: BTreeMap<&'static str, (&'static Module, Vec<Sample>)> = BTreeMap::new();
    for sample in samples {
        match modules::module_of(&sample.metric) {
            Some(module) => {
                services.entry(module.id).or_insert((module, Vec::new())).1.push(sample)
            }
            None => machine.push(sample),
        }
    }
    (machine, services)
}

/// Longueur maximale d'un nom ou d'une version d'inventaire.
const MAX_INVENTORY_FIELD: usize = 256;

/// Un inventaire raisonnable, ou rien : trop de paquets, et il est écarté
/// (le lot, lui, reste accepté) ; les champs démesurés ou vides sont ôtés.
fn sanitize_inventory(inventory: &SoftwareInventory) -> Option<SoftwareInventory> {
    if inventory.packages.len() > MAX_INVENTORY_PACKAGES {
        tracing::warn!(
            packages = inventory.packages.len(),
            "software inventory too large, ignored"
        );
        return None;
    }
    let fits = |value: &str| !value.trim().is_empty() && value.len() <= MAX_INVENTORY_FIELD;
    let optional = |value: &Option<String>| value.clone().filter(|v| fits(v));
    let mut clean = inventory.clone();
    clean.packages.retain(|p| fits(&p.name) && fits(&p.version));
    for package in &mut clean.packages {
        package.source_name = optional(&package.source_name);
        package.source_version = optional(&package.source_version);
        package.publisher = optional(&package.publisher);
    }
    clean.hotfixes.retain(|h| fits(h));
    clean.distro_id = optional(&clean.distro_id);
    clean.distro_version = optional(&clean.distro_version);
    clean.distro_codename = optional(&clean.distro_codename);
    clean.os_product = optional(&clean.os_product);
    clean.os_release = optional(&clean.os_release);
    clean.os_build = optional(&clean.os_build);
    // Le matériel : un nombre de disques borné, sans disque anonyme. Les textes
    // sont bornés plus loin, comme tout fait d'inventaire.
    if let Some(hardware) = clean.hardware.as_mut() {
        hardware.disks.retain(|disk| fits(&disk.name));
        hardware.disks.truncate(MAX_HARDWARE_DISKS);
    }
    Some(clean)
}

/// Contrôles qui ne dépendent d'aucun accès à la base.
fn validate(batch: &PushBatch) -> Result<(), String> {
    if batch.protocol > PUSH_PROTOCOL_VERSION {
        return Err(format!(
            "protocol {} is not supported by this server (maximum version \
             {PUSH_PROTOCOL_VERSION}), update the server",
            batch.protocol
        ));
    }
    if batch.identity.hostname.trim().is_empty() {
        return Err("hostname is required".to_string());
    }
    if batch.samples.len() > MAX_BATCH_SAMPLES {
        return Err(format!(
            "batch too large: {} samples, maximum is {MAX_BATCH_SAMPLES}",
            batch.samples.len()
        ));
    }
    Ok(())
}

/// Prépare les échantillons reçus pour l'écriture, et renvoie combien de mesures
/// de l'agent ont été retenues.
///
/// Ce décompte exclut le témoin `up` ajouté ici : l'accusé de réception doit dire
/// à l'agent ce qu'il est advenu de *ses* mesures, pas y mêler celles du serveur.
///
/// Les étiquettes d'identité de la cible sont appliquées ici, et elles priment sur
/// celles de l'agent : c'est ce qui empêche une machine d'écrire dans les séries
/// d'une autre, même en forgeant ses étiquettes. Le pendant exact de ce que le
/// registre fait pour les collecteurs en interrogation.
fn prepare(target: &Target, samples: Vec<Sample>, received_at_ms: i64) -> (Vec<Sample>, usize) {
    let base_labels = target.base_labels();
    let oldest = received_at_ms - MAX_BACKFILL_MS;
    let newest = received_at_ms + MAX_SKEW_AHEAD_MS;

    let mut prepared: Vec<Sample> = samples
        .into_iter()
        .filter(|sample| {
            // Une valeur non finie ferait rejeter tout le lot par VictoriaMetrics,
            // et une horloge déréglée écrirait dans un passé ou un futur arbitraire.
            sample.value.is_finite() && sample.ts_ms >= oldest && sample.ts_ms <= newest
        })
        .map(|mut sample| {
            dumbmonit_proto::apply_identity(&base_labels, &mut sample.labels);
            sample
        })
        .collect();
    let accepted = prepared.len();

    // Témoin de disponibilité posé à l'heure du serveur, et non à celle des
    // mesures : un lot de rattrapage prouve que la machine est joignable
    // maintenant, pas qu'elle l'était pendant la coupure.
    let mut up = Sample::new("up", 1.0, MetricKind::Gauge, received_at_ms);
    up.labels = base_labels;
    prepared.push(up);

    (prepared, accepted)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    #[test]
    fn only_a_return_after_a_real_silence_is_logged() {
        let target = target();
        // Période de 30 s : muette au-delà de 90 s.
        assert!(!super::note_return(&target, None, 1_000_000), "première réception");
        assert!(!super::note_return(&target, Some(1_000_000 - 30_000), 1_000_000));
        assert!(!super::note_return(&target, Some(1_000_000 - 90_000), 1_000_000));
        assert!(super::note_return(&target, Some(1_000_000 - 91_000), 1_000_000));
    }

    use dumbmonit_proto::{AgentIdentity, Credential};

    use super::*;

    fn target() -> Target {
        Target {
            id: 7,
            name: "nas".into(),
            address: "id-nas".into(),
            kind: "agent".into(),
            profile_id: None,
            parent_id: None,
            interval: std::time::Duration::from_secs(30),
            enabled: true,
            tags: BTreeMap::from([("salle".to_string(), "cave".to_string())]),
            credential: Credential::None,
            group_name: String::new(),
            position: 0,
        }
    }

    fn batch(samples: Vec<Sample>) -> PushBatch {
        PushBatch::new(
            AgentIdentity {
                hostname: "nas".into(),
                os: "linux".into(),
                os_version: None,
                kernel_version: None,
                arch: None,
                agent_version: "0.1.0".into(),
                commands_enabled: Some(true),
                relay: false,
                site: None,
                relay_control: false,
                relay_local: false,
                machine_id: None,
                tags: BTreeMap::new(),
                binding_supported: true,
                self_update: None,
                relay_gateway: None,
                relay_gateway_check: None,
                relay_gateway_state: None,
                server_link: None,
                remediation: None,
            },
            samples,
            0,
        )
    }

    #[test]
    fn identity_labels_are_applied_and_cannot_be_overridden() {
        // L'agent tente de se faire passer pour une autre cible : ses étiquettes
        // doivent être écrasées, sans quoi l'authentification par jeton ne
        // protégerait plus rien.
        let samples = vec![
            Sample::new("cpu_usage_percent", 12.0, MetricKind::Gauge, 1_000)
                .with_label("target", "1")
                .with_label("host", "usurpateur"),
        ];
        let (prepared, accepted) = prepare(&target(), samples, 1_000);
        assert_eq!(accepted, 1, "le témoin « up » ne compte pas comme une mesure de l'agent");

        let cpu = prepared.iter().find(|s| s.metric == "cpu_usage_percent").expect("mesure");
        assert_eq!(cpu.labels.get("target").map(String::as_str), Some("7"));
        assert_eq!(cpu.labels.get("host").map(String::as_str), Some("nas"));
        assert_eq!(cpu.labels.get("tag_salle").map(String::as_str), Some("cave"));
    }

    #[test]
    fn a_batch_carries_its_own_proof_of_life() {
        let (prepared, accepted) = prepare(&target(), Vec::new(), 1_700_000_000_000);
        assert_eq!(accepted, 0);
        let up = prepared.iter().find(|s| s.metric == "up").expect("témoin");

        assert_eq!(up.value, 1.0);
        // Horodaté à la réception : un lot de rattrapage ne doit pas laisser croire
        // que la machine était joignable pendant la coupure.
        assert_eq!(up.ts_ms, 1_700_000_000_000);
        assert_eq!(up.labels.get("host").map(String::as_str), Some("nas"));
    }

    #[test]
    fn non_finite_values_are_dropped_rather_than_failing_the_batch() {
        let samples = vec![
            Sample::new("bon", 1.0, MetricKind::Gauge, 1_000),
            Sample::new("mauvais", f64::NAN, MetricKind::Gauge, 1_000),
        ];
        let (prepared, accepted) = prepare(&target(), samples, 1_000);
        assert_eq!(accepted, 1, "seule la mesure valide est retenue");
        assert!(prepared.iter().all(|s| s.value.is_finite()));
        assert!(prepared.iter().any(|s| s.metric == "bon"));
        assert!(!prepared.iter().any(|s| s.metric == "mauvais"));
    }

    #[test]
    fn samples_from_a_wildly_wrong_clock_are_discarded() {
        let now = 1_700_000_000_000;
        let samples = vec![
            Sample::new("passe_lointain", 1.0, MetricKind::Gauge, now - MAX_BACKFILL_MS - 1),
            Sample::new("futur", 1.0, MetricKind::Gauge, now + MAX_SKEW_AHEAD_MS + 1),
            Sample::new("rattrapage", 1.0, MetricKind::Gauge, now - 3_600_000),
        ];
        let (prepared, accepted) = prepare(&target(), samples, now);
        assert_eq!(accepted, 1, "seul le rattrapage légitime est retenu");

        // Le rattrapage légitime passe, l'aberration non.
        assert!(prepared.iter().any(|s| s.metric == "rattrapage"));
        assert!(!prepared.iter().any(|s| s.metric == "passe_lointain"));
        assert!(!prepared.iter().any(|s| s.metric == "futur"));
    }

    #[test]
    fn a_batch_from_a_newer_agent_is_refused_with_a_useful_message() {
        let mut too_new = batch(Vec::new());
        too_new.protocol = PUSH_PROTOCOL_VERSION + 1;
        let error = validate(&too_new).unwrap_err();
        assert!(error.contains("update the server"), "message inattendu : {error}");
    }

    #[test]
    fn a_nameless_machine_is_refused() {
        let mut anonymous = batch(Vec::new());
        anonymous.identity.hostname = "   ".into();
        assert!(validate(&anonymous).is_err());
    }

    #[test]
    fn an_oversized_batch_is_refused() {
        let sample = Sample::new("x", 1.0, MetricKind::Gauge, 0);
        let huge = batch(vec![sample; MAX_BATCH_SAMPLES + 1]);
        assert!(validate(&huge).is_err());
        // La borne elle-même reste acceptée.
        let sample = Sample::new("x", 1.0, MetricKind::Gauge, 0);
        assert!(validate(&batch(vec![sample; MAX_BATCH_SAMPLES])).is_ok());
    }

    #[test]
    fn service_samples_are_split_from_the_machine_ones() {
        let samples = vec![
            Sample::new("cpu_usage_percent", 1.0, MetricKind::Gauge, 0),
            Sample::new("container_up", 1.0, MetricKind::Gauge, 0).with_label("container", "a"),
            Sample::new("container_up", 0.0, MetricKind::Gauge, 0).with_label("container", "b"),
            Sample::new("agent_zfs_pool_health", 0.0, MetricKind::Gauge, 0),
            Sample::new("agent_disk_smart_ok", 1.0, MetricKind::Gauge, 0),
        ];
        let (machine, services) = split_by_module(samples);
        let names: Vec<_> = machine.iter().map(|s| s.metric.as_str()).collect();
        assert_eq!(names, ["cpu_usage_percent", "agent_disk_smart_ok"]);
        assert_eq!(services.keys().copied().collect::<Vec<_>>(), ["docker", "zfs"]);
        assert_eq!(services["docker"].1.len(), 2);
        // Chaque mesure n'est rangée qu'une fois : rien n'est compté deux fois.
        assert_eq!(machine.len() + services.values().map(|(_, v)| v.len()).sum::<usize>(), 5);
    }

    #[test]
    fn an_inventory_is_cleaned_or_dropped_when_unreasonable() {
        use dumbmonit_proto::InstalledPackage;
        let package = |name: &str, version: &str| InstalledPackage {
            name: name.into(),
            version: version.into(),
            source_name: Some(String::new()),
            ..InstalledPackage::default()
        };
        let inventory = SoftwareInventory {
            source: "dpkg".into(),
            distro_id: Some("debian".into()),
            packages: vec![
                package("bash", "5.2-1"),
                package("", "1"),
                package("x", &"9".repeat(300)),
            ],
            ..SoftwareInventory::default()
        };
        let clean = sanitize_inventory(&inventory).unwrap();
        assert_eq!(clean.packages.len(), 1);
        assert_eq!(clean.packages[0].source_name, None, "un nom source vide est ôté");

        // Matériel : disques anonymes ôtés, nombre de disques borné.
        let disk = |name: &str| dumbmonit_proto::HardwareDisk {
            name: name.into(),
            ..dumbmonit_proto::HardwareDisk::default()
        };
        let mut disks = vec![disk(" ")];
        disks.extend((0..MAX_HARDWARE_DISKS + 5).map(|i| disk(&format!("sd{i}"))));
        let with_disks = SoftwareInventory {
            hardware: Some(dumbmonit_proto::HardwareInventory {
                disks,
                ..dumbmonit_proto::HardwareInventory::default()
            }),
            ..inventory.clone()
        };
        let clean = sanitize_inventory(&with_disks).unwrap();
        let hardware = clean.hardware.expect("hardware kept");
        assert_eq!(hardware.disks.len(), MAX_HARDWARE_DISKS);
        assert_eq!(hardware.disks[0].name, "sd0");
        let huge = SoftwareInventory {
            packages: vec![package("a", "1"); MAX_INVENTORY_PACKAGES + 1],
            ..SoftwareInventory::default()
        };
        assert!(sanitize_inventory(&huge).is_none());
    }

    #[test]
    fn an_empty_batch_is_valid() {
        // Un agent qui ne trouve rien à mesurer prouve tout de même qu'il est vivant.
        assert!(validate(&batch(Vec::new())).is_ok());
    }
}
