//! Cœur d'un cycle d'évaluation, sans aucune entrée/sortie.
//!
//! [`plan_cycle`] reçoit tout ce dont il a besoin — les règles, ce que
//! VictoriaMetrics a répondu, l'état précédent, la topologie, les silences, les
//! baselines — et renvoie le nouvel état, les messages à envoyer et les
//! transitions à journaliser. Le moteur autour n'a plus qu'à faire des
//! entrées/sorties, ce qui rend l'ensemble du comportement testable sans réseau ni
//! base de données.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};

use crate::alerting::baseline::{self, Bucket, SeriesBaseline};
use crate::alerting::correlate::{self, Correlations};
use crate::alerting::evaluation;
use crate::alerting::group::{self, AlertGroup, AlertOutcome};
use crate::alerting::machine::{AlertState, Phase, Transition};
use crate::alerting::model::{
    self, Rule, TARGET_ADDRESS_LABELS, TARGET_ID_LABELS, TARGET_NAME_LABELS, TargetId, TargetNode,
};
use crate::alerting::notify_policy::ResolutionsDuringSilence;
use crate::alerting::overrides::{Effective, OverrideIndex, RuleOverride};
use crate::alerting::silence::Silence;
use crate::alerting::source::SeriesPoint;
use crate::alerting::suppress::{self, Topology};

/// Nom affiché quand une série n'a pu être rattachée à aucune cible.
pub const UNKNOWN_TARGET: &str = "no device";

/// Raison consignée dans l'historique quand une alerte s'éteint parce que sa
/// cible a été supprimée ou désactivée : rien n'est notifié.
pub const FORGOTTEN_TARGET_REASON: &str = "device removed or disabled";

/// Raison consignée dans l'historique quand une règle désactivée solde ses
/// alertes en cours.
pub const DISABLED_RULE_REASON: &str = "rule disabled";

/// Alerte telle qu'elle était en base au début du cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredAlert {
    pub fingerprint: String,
    pub rule_uid: String,
    pub target_id: Option<TargetId>,
    pub series_key: String,
    pub labels: BTreeMap<String, String>,
    pub state: AlertState,
}

/// Réponse de VictoriaMetrics pour une règle.
#[derive(Debug, Clone)]
pub struct RuleObservations {
    pub rule: Rule,
    /// `None` quand la requête a échoué.
    ///
    /// La distinction avec `Some(vec![])` est essentielle : une réponse vide veut
    /// dire « plus aucune série ne viole la règle », donc résolution ; une erreur ne
    /// veut rien dire du tout, et résoudre sur une panne de VictoriaMetrics
    /// enverrait une salve de « tout va bien » parfaitement mensongère.
    pub series: Option<Vec<SeriesPoint>>,
}

/// Baselines saisonnières chargées en mémoire pour le cycle.
#[derive(Debug, Default)]
pub struct BaselineStore {
    series: HashMap<String, SeriesBaseline>,
    buckets: HashMap<(String, usize), Bucket>,
    dirty_series: HashSet<String>,
    dirty_buckets: HashSet<(String, usize)>,
}

impl BaselineStore {
    pub fn new(
        series: HashMap<String, SeriesBaseline>,
        buckets: HashMap<(String, usize), Bucket>,
    ) -> Self {
        Self { series, buckets, dirty_series: HashSet::new(), dirty_buckets: HashSet::new() }
    }

    pub fn series(&self, key: &str) -> Option<&SeriesBaseline> {
        self.series.get(key)
    }

    pub fn bucket(&self, key: &str, index: usize) -> Option<&Bucket> {
        self.buckets.get(&(key.to_string(), index))
    }

    /// Seaux modifiés pendant le cycle : seuls ceux-là sont réécrits en base.
    pub fn dirty(&self) -> impl Iterator<Item = (&str, usize, &Bucket)> {
        self.dirty_buckets
            .iter()
            .filter_map(|key| self.buckets.get(key).map(|bucket| (key.0.as_str(), key.1, bucket)))
    }

    pub fn dirty_series(&self) -> impl Iterator<Item = (&str, &SeriesBaseline)> {
        self.dirty_series
            .iter()
            .filter_map(|key| self.series.get(key).map(|series| (key.as_str(), series)))
    }
}

/// Ce qui accompagne une série d'une règle dérivée (prévision, dérive), par
/// empreinte : voir [`crate::alerting::derived`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Annotation {
    /// Écart à la normale en nombre d'écarts robustes (règle de dérive).
    pub score: Option<f64>,
    /// Ce que le message en dit (« now 0.480, usual 0.120 … »).
    pub detail: Option<String>,
    /// Règle de dérive : la condition a le droit de s'ouvrir (score et écart
    /// minimal atteints). Une fois ouverte, seul le seuil (et son hystérésis)
    /// la tient : un score qui frôle `k` ne doit pas la faire battre.
    pub armed: bool,
}

/// Tout ce qu'un cycle a besoin de connaître.
pub struct CycleInput {
    pub now: DateTime<Utc>,
    pub observations: Vec<RuleObservations>,
    pub targets: Vec<TargetNode>,
    pub previous: Vec<StoredAlert>,
    pub silences: Vec<Silence>,
    /// Surcharges par équipement (seuil, seuil de retour, désactivation).
    pub overrides: Vec<RuleOverride>,
    /// Délai d'escalade de la politique globale : au bout de ce temps sans
    /// acquittement, l'alerte part aussi sur le canal d'escalade. `None` quand
    /// l'instance n'en a pas configuré, et c'est le cas par défaut.
    pub unacked_after: Option<std::time::Duration>,
    /// Sort des résolutions survenues sous silence ou maintenance.
    pub resolutions_during_silence: ResolutionsDuringSilence,
    /// Faits nouveaux survenus sur une alerte qui reste active, par règle
    /// (`uid`) et par cible : voir [`Occurrence`].
    pub occurrences: HashMap<(String, TargetId), Occurrence>,
    /// Compléments des séries des règles dérivées, par empreinte.
    pub annotations: HashMap<String, Annotation>,
    /// Règles de corrélation d'événements ([`correlate`]).
    pub correlations: Correlations,
}

/// Le dernier fait qu'une alerte « événement » a constaté.
///
/// Certaines règles ne mesurent pas un état mais comptent des faits : « la
/// dernière vérification du site a trouvé 3 changements ». Tant que chaque
/// vérification en trouve, la condition reste vraie et l'alerte ne ferait
/// qu'une annonce, pour la première. Une alerte active dont la cible a
/// produit un fait plus récent que son déclenchement reparle donc
/// ([`crate::alerting::group::NotifyReason::Recurrence`]) sous la même
/// identité : silences, acquittements et graphe restent ceux de la même
/// alerte, et rien n'est résolu entre deux faits.
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    /// Quand le fait a été constaté (fin de la vérification).
    pub at: DateTime<Utc>,
    /// Valeur que la série prend pour ce fait. Tant que la série n'a pas
    /// encore été réécrite (la mesure suit la base d'une période de sonde), le
    /// fait attend : le message citerait sinon la valeur du précédent.
    pub value: f64,
    /// Ce que le message en dit (« /pricing, /contact and 2 more »).
    pub detail: Option<String>,
}

/// Une transition à journaliser.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub fingerprint: String,
    pub rule_uid: String,
    pub target_id: Option<TargetId>,
    pub transition: Transition,
    pub severity: crate::alerting::model::Severity,
    pub value: Option<f64>,
    /// Explication du mutisme, vide quand la transition a bien notifié.
    pub reason: String,
    pub at: DateTime<Utc>,
}

/// Résultat d'un cycle.
#[derive(Debug, Default)]
pub struct CycleOutcome {
    /// État de chaque empreinte évaluée, à persister tel quel.
    pub alerts: Vec<AlertOutcome>,
    /// Messages à envoyer, un par hôte au plus.
    pub groups: Vec<AlertGroup>,
    pub history: Vec<HistoryEntry>,
    /// Empreintes dont la règle n'a pas pu être évaluée : leur ligne est conservée
    /// en l'état, sans quoi la purge des empreintes obsolètes les effacerait.
    pub carried_over: Vec<String>,
}

/// Index de résolution série → cible. Partagé avec le rejeu sur l'historique
/// ([`crate::alerting::replay`]), qui rattache ses séries de la même façon.
pub struct TargetIndex {
    by_id: HashMap<TargetId, TargetNode>,
    by_name: HashMap<String, TargetId>,
    by_address: HashMap<String, TargetId>,
}

impl TargetIndex {
    pub fn new(targets: &[TargetNode]) -> Self {
        Self {
            by_id: targets.iter().map(|t| (t.id, t.clone())).collect(),
            by_name: targets.iter().map(|t| (t.name.clone(), t.id)).collect(),
            by_address: targets.iter().map(|t| (t.address.clone(), t.id)).collect(),
        }
    }

    /// Rattache une série à une cible.
    ///
    /// Une série qui porte l'identifiant de sa cible n'est rattachée que par lui :
    /// se rabattre sur le nom ferait revivre, sous l'identité d'un équipement
    /// actuel, la série d'un équipement supprimé. Sans identifiant, on essaie les
    /// autres conventions d'étiquettes : l'identité posée sur les échantillons
    /// relève des collecteurs, et une règle écrite à la main par l'utilisateur
    /// peut parfaitement agréger en ne gardant que `host`.
    pub fn resolve(&self, labels: &BTreeMap<String, String>) -> Option<&TargetNode> {
        if model::carries_target_id(labels) {
            return TARGET_ID_LABELS.iter().find_map(|label| {
                labels.get(*label)?.parse::<TargetId>().ok().and_then(|id| self.by_id.get(&id))
            });
        }
        for label in TARGET_NAME_LABELS {
            if let Some(name) = labels.get(label)
                && let Some(node) = self.by_name.get(name).and_then(|id| self.by_id.get(id))
            {
                return Some(node);
            }
        }
        for label in TARGET_ADDRESS_LABELS {
            if let Some(address) = labels.get(label) {
                // Une étiquette `instance` porte souvent un port : on compare aussi
                // sur l'hôte seul.
                let host = address.rsplit_once(':').map_or(address.as_str(), |(h, _)| h);
                if let Some(node) = self
                    .by_address
                    .get(address)
                    .or_else(|| self.by_address.get(host))
                    .and_then(|id| self.by_id.get(id))
                {
                    return Some(node);
                }
            }
        }
        None
    }

    /// Vrai si la cible existe encore et est active.
    fn is_live(&self, id: TargetId) -> bool {
        self.by_id.get(&id).is_some_and(|node| node.enabled)
    }

    /// Vrai si l'alerte stockée parle d'un équipement qui n'existe plus ou a été
    /// désactivé : elle doit s'éteindre sans bruit.
    fn is_orphan(&self, alert: &StoredAlert) -> bool {
        match alert.target_id {
            Some(id) => !self.is_live(id),
            // Une série qui portait un identifiant sans qu'on ait pu le résoudre :
            // c'est l'alerte d'un équipement déjà supprimé.
            None => model::carries_target_id(&alert.labels),
        }
    }
}

/// Une série retenue pour l'évaluation, avant dédoublonnage.
struct Candidate<'a> {
    fingerprint: String,
    target: Option<&'a TargetNode>,
    point: &'a SeriesPoint,
}

impl Candidate<'_> {
    /// Vrai si le nom porté par la série est celui que la cible a aujourd'hui.
    ///
    /// Après un renommage, l'ancienne série et la nouvelle se réduisent à la même
    /// empreinte ; seule celle qui porte le nom courant est encore alimentée.
    fn bears_current_name(&self) -> bool {
        let Some(target) = self.target else { return true };
        TARGET_NAME_LABELS
            .iter()
            .filter_map(|l| self.point.labels.get(*l))
            .all(|n| *n == target.name)
    }

    /// Nombre d'étiquettes `tag_*` que la fiche actuelle de la cible dément : tag
    /// retiré ou valeur changée. Une série qui en porte est celle d'avant la
    /// retouche, que VictoriaMetrics garde dans la fenêtre d'une requête.
    fn obsolete_tags(&self) -> usize {
        let Some(target) = self.target else { return 0 };
        let current = |key: &str, value: &str| {
            target.tags.iter().any(|(tag, v)| v == value && model::tag_label_key(tag) == key)
        };
        self.point
            .labels
            .iter()
            .filter(|(label, value)| {
                label
                    .strip_prefix(model::TAG_LABEL_PREFIX)
                    .is_some_and(|key| !current(key, value.as_str()))
            })
            .count()
    }

    /// Vrai si cette série doit remplacer `other`, de même empreinte.
    ///
    /// Les deux décrivent le même objet de la même cible et ne diffèrent que par
    /// son nom ou ses tags : une seule est encore écrite, les autres sont des
    /// variantes figées (renommage, tags retouchés, étiquettes qui ont cessé
    /// d'être exportées) qu'une requête à longue fenêtre continue de renvoyer.
    /// Garder la première rencontrée laissait l'ordre de la réponse décider, et
    /// une variante figée de `host_down` sonnait sept jours durant. Dans l'ordre :
    /// le nom courant, des tags conformes à la fiche, puis, pour `host_down` dont
    /// la valeur est l'âge du dernier échantillon, la plus fraîche.
    fn preferred_over(&self, other: &Self, rule: &Rule) -> bool {
        let rank = |c: &Self| (c.bears_current_name(), Reverse(c.obsolete_tags()));
        match rank(self).cmp(&rank(other)) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => rule.is_host_down() && self.point.value < other.point.value,
        }
    }
}

/// État intermédiaire d'une empreinte, avant application des surcouches.
struct Evaluated {
    fingerprint: String,
    rule_index: usize,
    target_id: Option<TargetId>,
    target_name: String,
    series_key: String,
    labels: BTreeMap<String, String>,
    state: AlertState,
    transition: Option<Transition>,
    value: Option<f64>,
    score: Option<f64>,
    /// Seuil réellement appliqué, surcharge comprise : c'est lui que le message
    /// doit citer, pas celui de la règle.
    threshold: f64,
    /// Un fait nouveau est survenu pendant que l'alerte était active.
    recurred: bool,
    detail: Option<String>,
    /// Qui avait écarté l'occurrence (« j'ai compris »), lue avant le cycle :
    /// la machine efface l'écartement en résolvant, l'historique doit pourtant
    /// dire pourquoi la résolution n'a pas été annoncée.
    dismissed_by: Option<String>,
}

/// Évalue un cycle complet.
///
/// `baselines` est modifié au passage — les baselines d'anomalie sont incrémentales
/// par construction. L'appelant persiste ensuite les seuls seaux marqués modifiés.
pub fn plan_cycle(input: CycleInput, baselines: &mut BaselineStore) -> CycleOutcome {
    let now = input.now;
    let index = TargetIndex::new(&input.targets);
    let topology = Topology::new(&input.targets);
    let overrides = OverrideIndex::new(&input.overrides);

    // Les alertes des équipements supprimés ou désactivés s'éteignent ici, sans
    // passer par la machine à états : elles ne sont ni évaluées, ni gelées, ni
    // notifiées, et la purge de fin de cycle efface leur ligne. Les actives
    // laissent une transition dans l'historique, pour la chronologie.
    let (orphans, live): (Vec<&StoredAlert>, Vec<&StoredAlert>) =
        input.previous.iter().partition(|alert| index.is_orphan(alert));
    let mut history: Vec<HistoryEntry> = orphans
        .iter()
        .filter(|alert| alert.state.phase.is_active())
        .map(|alert| HistoryEntry {
            fingerprint: alert.fingerprint.clone(),
            rule_uid: alert.rule_uid.clone(),
            target_id: alert.target_id,
            transition: Transition { from: alert.state.phase, to: Phase::Resolved },
            severity: input
                .observations
                .iter()
                .find(|o| o.rule.uid == alert.rule_uid)
                .map_or(crate::alerting::model::Severity::Warning, |o| o.rule.severity),
            value: None,
            reason: FORGOTTEN_TARGET_REASON.to_string(),
            at: now,
        })
        .collect();

    // Chaque alerte est retrouvable par son empreinte stockée et par celle que ses
    // étiquettes donneraient aujourd'hui : quand la formule de l'empreinte change
    // d'une version à l'autre, l'état en cours est repris tel quel au lieu de se
    // résoudre puis de se redéclencher — deux notifications pour rien.
    let mut previous: HashMap<String, &StoredAlert> =
        live.iter().map(|alert| (alert.fingerprint.clone(), *alert)).collect();
    for alert in live.iter().copied() {
        let rekeyed = model::fingerprint(&alert.rule_uid, &model::identity_key(&alert.labels));
        previous.entry(rekeyed).or_insert(alert);
    }

    let mut evaluated: Vec<Evaluated> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut carried_over: Vec<String> = Vec::new();

    for (rule_index, observation) in input.observations.iter().enumerate() {
        let rule = &observation.rule;

        let Some(series) = &observation.series else {
            // Règle non évaluable ce cycle : on gèle ses empreintes.
            carried_over.extend(
                live.iter().filter(|a| a.rule_uid == rule.uid).map(|a| a.fingerprint.clone()),
            );
            continue;
        };

        // Premier passage : rattachement et dédoublonnage. Deux séries qui se
        // réduisent à la même empreinte — la série d'avant et celle d'après un
        // renommage ou d'une retouche des tags, ou une agrégation mal écrite — ne
        // doivent pas se battre pour la même ligne d'état : celle qui décrit la
        // cible telle qu'elle est aujourd'hui gagne (voir
        // `Candidate::preferred_over`), sinon la première rencontrée.
        let mut candidates: Vec<Candidate<'_>> = Vec::with_capacity(series.len());
        let mut position: HashMap<String, usize> = HashMap::with_capacity(series.len());
        for point in series {
            let target = index.resolve(&point.labels);
            // Série d'un équipement supprimé ou désactivé : ignorée, ce qui résout
            // sans bruit l'alerte en cours (voir les orphelines plus haut).
            if target.is_some_and(|t| !t.enabled)
                || (target.is_none() && model::carries_target_id(&point.labels))
            {
                continue;
            }
            if !rule.selector.matches(target) {
                continue;
            }
            // Erreur de configuration (identifiants, option, aucun relais) :
            // l'absence de mesure est de notre fait, pas une panne. Affichée sur
            // le moniteur, elle ne fait pas sonner « Monitor unreachable » ; une
            // alerte en cours se résout par le passage « séries disparues ».
            if rule.is_host_down() && target.is_some_and(|t| t.misconfigured) {
                continue;
            }
            let fingerprint = model::fingerprint(&rule.uid, &model::identity_key(&point.labels));
            let candidate = Candidate { fingerprint: fingerprint.clone(), target, point };
            match position.get(&fingerprint) {
                Some(&at) => {
                    if candidate.preferred_over(&candidates[at], rule) {
                        candidates[at] = candidate;
                    }
                }
                None => {
                    position.insert(fingerprint, candidates.len());
                    candidates.push(candidate);
                }
            }
        }

        for Candidate { fingerprint, target, point } in candidates {
            let effective = effective_for(&overrides, rule, target);
            // Règle retirée pour cet équipement : la série est ignorée, ce qui
            // résout proprement une alerte en cours par le passage « séries
            // disparues » plus bas.
            if !effective.enabled {
                continue;
            }

            let series_key = model::series_key(&point.labels);
            seen.insert(fingerprint.clone());

            let stored = previous.get(fingerprint.as_str()).copied();
            // Alerte reprise sous une nouvelle empreinte : l'ancienne ligne ne doit
            // pas passer pour une série disparue.
            if let Some(stored) = stored
                && stored.fingerprint != fingerprint
            {
                seen.insert(stored.fingerprint.clone());
            }
            let mut before = stored.map(|a| a.state.clone()).unwrap_or_default();
            // Les surcouches du cycle précédent ne doivent pas se propager : elles
            // sont recalculées intégralement plus bas.
            before.suppressed = false;
            before.suppressed_by = None;
            before.correlated_to = None;
            before.correlation_id = None;
            before.silenced = false;

            // Hystérésis : la condition était vraie au cycle précédent si elle est
            // datée, que l'alerte soit encore en attente ou déjà partie.
            let active = evaluation::was_active(&before);
            let annotation = input.annotations.get(&fingerprint);
            let (condition, score, learning) = evaluate_point(
                rule,
                &effective,
                active,
                &series_key,
                point,
                annotation,
                now,
                baselines,
            );
            let dismissed_by = dismissal_author(&before);
            let (mut state, transition) = evaluation::step(&before, condition, now, rule);
            state.value = Some(point.value);
            state.score = score;
            state.learning = learning;

            // Un fait plus récent que le déclenchement, sur une alerte déjà
            // partie : elle repart de ce fait, sans changer d'identité. Dater le
            // déclenchement du fait le consomme, qu'il soit notifié ou tu
            // (maintenance, acquittement) : il ne reparlera pas au cycle suivant.
            let occurrence = target.and_then(|t| input.occurrences.get(&(rule.uid.clone(), t.id)));
            let recurred = occurrence.is_some_and(|occurrence| {
                transition.is_none()
                    && state.phase == Phase::Firing
                    && state.firing_since.is_some_and(|since| occurrence.at > since)
                    && point.value == occurrence.value
            });
            // Une prévision qui franchit un palier (14 puis 7 jours) reparle sous
            // la même identité, avec sa nouvelle sévérité.
            // Une consommation de budget qui passe de lente à rapide aussi.
            let tiered = matches!(rule.kind, model::RuleKind::Forecast | model::RuleKind::SloBurn);
            let tier_rose = tiered
                && transition.is_none()
                && state.phase == Phase::Firing
                && alert_severity(rule, Some(point.value)) > alert_severity(rule, before.value);
            let recurred = recurred || tier_rose;
            if recurred {
                state.firing_since = Some(now);
            }
            let detail = occurrence
                .and_then(|occurrence| occurrence.detail.clone())
                .or_else(|| annotation.and_then(|annotation| annotation.detail.clone()));

            let target_name = target
                .map(|t| t.name.clone())
                .or_else(|| TARGET_NAME_LABELS.iter().find_map(|l| point.labels.get(*l).cloned()))
                // Une série de SLO ne parle d'aucun équipement : son nom en tient lieu.
                .or_else(|| point.labels.get(model::SLO_LABEL).cloned())
                .unwrap_or_else(|| UNKNOWN_TARGET.to_string());

            evaluated.push(Evaluated {
                fingerprint,
                rule_index,
                target_id: target.map(|t| t.id),
                target_name,
                series_key,
                labels: point.labels.clone(),
                state,
                transition,
                value: Some(point.value),
                score,
                threshold: effective.threshold,
                recurred,
                detail,
                dismissed_by,
            });
        }

        // Séries disparues : sans ce passage, une alerte dont la série cesse
        // d'exister resterait `firing` éternellement.
        for stored in live.iter().copied().filter(|a| a.rule_uid == rule.uid) {
            if seen.contains(&stored.fingerprint) {
                continue;
            }
            let mut before = stored.state.clone();
            before.suppressed = false;
            before.suppressed_by = None;
            before.correlated_to = None;
            before.correlation_id = None;
            before.silenced = false;
            let dismissed_by = dismissal_author(&before);
            let (state, transition) = evaluation::step(&before, false, now, rule);

            // Une empreinte revenue au repos et jamais notifiée n'a plus rien à dire :
            // on la laisse sortir de la table plutôt que d'y accumuler du passé.
            if state.phase == Phase::Ok && transition.is_none() {
                continue;
            }
            seen.insert(stored.fingerprint.clone());
            let target = stored.target_id.and_then(|id| index.by_id.get(&id));
            evaluated.push(Evaluated {
                fingerprint: stored.fingerprint.clone(),
                rule_index,
                target_id: stored.target_id,
                target_name: target
                    .map(|t| t.name.clone())
                    .or_else(|| stored.labels.get(model::SLO_LABEL).cloned())
                    .unwrap_or_else(|| UNKNOWN_TARGET.to_string()),
                series_key: stored.series_key.clone(),
                labels: stored.labels.clone(),
                state,
                transition,
                value: None,
                score: None,
                threshold: effective_for(&overrides, rule, target).threshold,
                recurred: false,
                detail: None,
                dismissed_by,
            });
        }
    }

    // Cibles en panne, déduites du cycle courant : la suppression est ainsi
    // cohérente avec ce qu'on s'apprête à notifier, et non avec le cycle
    // précédent. S'y ajoutent les cibles que le serveur a déjà déclarées en panne
    // à leur dernière sonde : un parent (ou un relais) dont l'alerte n'est pas
    // encore partie explique quand même la panne de ses descendants — sans cela,
    // un relais muet ferait notifier chacun de ses équipements un cycle ou deux
    // avant lui, le serveur tolérant plusieurs périodes de silence d'un agent
    // avant de cesser d'écrire son `up`, et un switch surveillé par ping verrait
    // ses enfants sonner avant que sa propre confirmation ne soit écoulée.
    //
    // Deux ensembles : les injoignables (plus de mesure, délai dépassé), qui
    // étouffent aussi leurs propres alertes secondaires, et toutes les cibles en
    // panne quelle qu'en soit la cause — sonde de disponibilité en échec
    // comprise —, qui masquent leurs descendants.
    let firing_on = |down_rule: fn(&Rule) -> bool| -> HashSet<TargetId> {
        evaluated
            .iter()
            .filter(|entry| {
                down_rule(&input.observations[entry.rule_index].rule)
                    && entry.state.phase == Phase::Firing
            })
            .filter_map(|entry| entry.target_id)
            .collect()
    };
    let mut unreachable = firing_on(Rule::is_host_down);
    unreachable.extend(input.targets.iter().filter(|t| t.unreachable).map(|t| t.id));
    let mut down = firing_on(Rule::means_target_down);
    down.extend(unreachable.iter().copied());
    down.extend(input.targets.iter().filter(|t| t.service_down).map(|t| t.id));
    let outages = suppress::Outages { unreachable, down };

    for entry in &mut evaluated {
        let rule = &input.observations[entry.rule_index].rule;
        if let Some(suppression) =
            suppress::suppression_for(&topology, entry.target_id, rule.is_host_down(), &outages)
        {
            entry.state.suppressed = true;
            entry.state.suppressed_by = entry.target_id.map(|target| suppression.culprit(target));
        }
    }

    // Corrélation d'événements, après la topologie : une alerte qu'un parent
    // en panne explique déjà garde cette explication-là.
    correlate_symptoms(&input, &index, &mut evaluated);

    let mut alerts = Vec::with_capacity(evaluated.len());

    for mut entry in evaluated {
        let rule = &input.observations[entry.rule_index].rule;

        if crate::alerting::silence::first_match(
            &input.silences,
            now,
            entry.target_id,
            &entry.labels,
        )
        .is_some()
        {
            entry.state.silenced = true;

            // Résolution tue par le réglage : on la date comme prise en charge
            // pour que `group::decide` ne la rejoue pas à la fin du silence. La
            // transition reste dans l'historique, avec sa raison.
            if input.resolutions_during_silence == ResolutionsDuringSilence::Suppress
                && entry.state.phase == Phase::Resolved
                && entry.state.notify_count > 0
                && let Some(resolved_at) = entry.state.resolved_at
                && entry.state.last_notified_at.is_none_or(|last| last < resolved_at)
            {
                entry.state.last_notified_at = Some(resolved_at);
            }
        }

        // Sévérité choisie à la main pour cette occurrence : elle prime sur celle
        // de la règle, paliers de prévision compris.
        let severity = entry
            .state
            .severity_override
            .unwrap_or_else(|| alert_severity(rule, entry.value.or(entry.state.value)));
        if let Some(transition) = &entry.transition {
            history.push(HistoryEntry {
                fingerprint: entry.fingerprint.clone(),
                rule_uid: rule.uid.clone(),
                target_id: entry.target_id,
                transition: transition.clone(),
                severity,
                value: entry.value,
                reason: history_reason(&entry.state, entry.dismissed_by.as_deref(), now),
                at: now,
            });
        }

        alerts.push(AlertOutcome {
            fingerprint: entry.fingerprint,
            rule_uid: rule.uid.clone(),
            rule_name: rule.name.clone(),
            target_id: entry.target_id,
            target_name: entry.target_name,
            series_key: entry.series_key,
            labels: entry.labels,
            state: entry.state,
            severity,
            value: entry.value,
            score: entry.score,
            unit: rule.unit.clone(),
            operator: rule.operator.as_str().to_string(),
            threshold: entry.threshold,
            channels: rule.channels.clone(),
            repeat_interval: rule.repeat_interval,
            escalate_after: rule.escalate_after,
            unacked_after: input.unacked_after,
            just_transitioned: entry.transition.is_some(),
            recurred: entry.recurred,
            detail: entry.detail,
        });
    }

    let mut groups = group::group(&alerts, now);
    // Le filtre d'un canal raisonne sur la fiche de l'équipement (son
    // collecteur, ses étiquettes), pas sur les étiquettes de la série : ce sont
    // celles-là que l'utilisateur a saisies, et elles restent justes même quand
    // la série n'en porte aucune.
    for group in &mut groups {
        if let Some(node) = group.target_id.and_then(|id| index.by_id.get(&id)) {
            group.target_kind = node.kind.clone();
            group.target_tags = node.tags.clone();
        }
    }
    CycleOutcome { alerts, groups, history, carried_over }
}

/// Rattache les symptômes d'un incident corrélé à leur cause : ils passent en
/// `suppressed`, `suppressed_by` désignant l'équipement de la cause et
/// `correlated_to` son empreinte (voir [`correlate`]). Un symptôme encore
/// sans cause que sa règle demande de retenir ([`correlate::holds`]) passe en
/// `suppressed` lui aussi, sans `suppressed_by` ni `correlated_to`, la règle
/// dans `correlation_id` : il attend sa cause avant de notifier.
fn correlate_symptoms(input: &CycleInput, index: &TargetIndex, evaluated: &mut [Evaluated]) {
    if input.correlations.rules.iter().all(|rule| !rule.enabled) {
        return;
    }
    let (links, holds) = {
        let candidates: Vec<correlate::Candidate<'_>> = evaluated
            .iter()
            .map(|entry| correlate::Candidate {
                fingerprint: &entry.fingerprint,
                rule_uid: &input.observations[entry.rule_index].rule.uid,
                target: entry.target_id.and_then(|id| index.by_id.get(&id)),
                onset: matches!(entry.state.phase, Phase::Pending | Phase::Firing)
                    .then(|| entry.state.condition_since.or(entry.state.firing_since))
                    .flatten(),
                unannounced_since: unannounced_since(&entry.state),
                suppressed: entry.state.suppressed,
                learning: entry.state.learning,
            })
            .collect();
        let links = correlate::correlate(&input.correlations, &candidates);
        let holds = correlate::holds(&input.correlations, &candidates, &links, input.now);
        (links, holds)
    };
    for (entry, hold) in evaluated.iter_mut().zip(&holds) {
        let Some(hold) = hold else { continue };
        entry.state.suppressed = true;
        entry.state.suppressed_by = None;
        entry.state.correlated_to = None;
        entry.state.correlation_id = Some(hold.rule_id);
    }
    // Ce que chaque symptôme retient de sa cause, lu avant toute écriture.
    let causes: Vec<Option<(String, Option<TargetId>, i64)>> = links
        .iter()
        .map(|link| {
            link.map(|link| {
                let cause = &evaluated[link.cause];
                (cause.fingerprint.clone(), cause.target_id, link.rule_id)
            })
        })
        .collect();
    for (entry, cause) in evaluated.iter_mut().zip(causes) {
        let Some((fingerprint, target, rule_id)) = cause else { continue };
        entry.state.suppressed = true;
        entry.state.suppressed_by = target.or(entry.target_id);
        entry.state.correlated_to = Some(fingerprint);
        entry.state.correlation_id = Some(rule_id);
    }
}

/// Début du déclenchement d'une alerte déclenchée qui n'a encore rien annoncé :
/// seule celle-là peut être retenue en attendant sa cause.
fn unannounced_since(state: &AlertState) -> Option<DateTime<Utc>> {
    let fresh = state.phase == Phase::Firing && state.notify_count == 0;
    if fresh { state.firing_since } else { None }
}

/// Seuils effectifs d'une règle pour une série : surcharge par équipement,
/// puis, pour « Monitor unreachable », le plancher qui suit la période
/// d'interrogation de la cible ([`model::host_down_threshold`]). Sans lui, une
/// cible sondée toutes les heures passait pour injoignable trois minutes après
/// chaque sonde réussie.
fn effective_for(overrides: &OverrideIndex, rule: &Rule, target: Option<&TargetNode>) -> Effective {
    let mut effective = overrides.effective(rule, target.map(|t| t.id));
    if rule.is_host_down()
        && let Some(target) = target
    {
        effective.threshold = model::host_down_threshold(effective.threshold, target.interval_secs);
    }
    effective
}

/// Auteur de l'écartement d'une occurrence encore en cours, vide s'il est inconnu.
fn dismissal_author(state: &AlertState) -> Option<String> {
    state.is_dismissed().then(|| state.dismissed_by.clone().unwrap_or_default())
}

/// Explique en une phrase pourquoi cette transition n'a pas notifié, le cas échéant.
///
/// `dismissed_by` vient de l'état d'avant le cycle : c'est lui qui dit qu'une
/// résolution s'est faite en silence parce que l'occurrence avait été écartée.
fn history_reason(state: &AlertState, dismissed_by: Option<&str>, now: DateTime<Utc>) -> String {
    if state.phase == Phase::Resolved && state.is_closed() {
        return crate::alerting::machine::closed_reason(state.closed_by.as_deref().unwrap_or(""));
    }
    if let Some(who) = dismissed_by {
        return match who {
            "" => "dismissed".to_string(),
            who => format!("dismissed by {who}"),
        };
    }
    if state.learning {
        "learning: would have fired".to_string()
    } else if let Some(cause) = state.correlated_to.as_deref().filter(|_| state.suppressed) {
        format!("correlated: symptom of {cause}")
    } else if state.suppressed && state.correlation_id.is_some() {
        "correlated: held while waiting for its cause".to_string()
    } else if state.suppressed {
        match state.suppressed_by {
            Some(culprit) => format!("suppressed: device {culprit} down"),
            None => "suppressed by dependency".to_string(),
        }
    } else if state.silenced {
        "maintenance window".to_string()
    } else if state.is_acked(now) {
        match &state.acked_by {
            Some(who) => format!("acknowledged by {who}"),
            None => "acknowledged".to_string(),
        }
    } else {
        String::new()
    }
}

/// Sévérité d'une alerte : celle de la règle, relevée par les paliers de jours
/// restants pour une prévision (voir [`crate::alerting::forecast::tier`]), et
/// critique (« Warning » à l'écran) pour une consommation rapide de budget
/// d'erreur (valeur 2, voir [`crate::slo::Burn::level`]).
fn alert_severity(rule: &Rule, value: Option<f64>) -> crate::alerting::model::Severity {
    match rule.kind {
        model::RuleKind::Forecast => {
            crate::alerting::forecast::tier(rule.severity, value, &rule.params)
        }
        model::RuleKind::SloBurn if value.is_some_and(|v| v >= 2.0) => {
            rule.severity.max(crate::alerting::model::Severity::Critical)
        }
        _ => rule.severity,
    }
}

/// Évalue un point selon le type de la règle.
///
/// Renvoie `(condition_remplie, score_d_anomalie, en_apprentissage)`.
#[allow(clippy::too_many_arguments)]
fn evaluate_point(
    rule: &Rule,
    effective: &Effective,
    active: bool,
    series_key: &str,
    point: &SeriesPoint,
    annotation: Option<&Annotation>,
    now: DateTime<Utc>,
    baselines: &mut BaselineStore,
) -> (bool, Option<f64>, bool) {
    use crate::alerting::model::RuleKind;

    match rule.kind {
        // Une règle prédictive n'est qu'un seuil sur une requête `predict_linear` :
        // c'est VictoriaMetrics qui extrapole, pas nous. Une règle de prévision
        // est un seuil sur un nombre de jours déjà calculé (`derived`).
        RuleKind::Threshold
        | RuleKind::Predict
        | RuleKind::LogPattern
        | RuleKind::Forecast
        | RuleKind::SloBurn => {
            (evaluation::threshold_holds(rule, effective, point.value, active), None, false)
        }
        // Dérive : un seuil sur le rapport à la normale, qui ne s'ouvre que si
        // l'écart est aussi statistiquement net (voir `Annotation::armed`).
        RuleKind::Drift => {
            let holds = evaluation::threshold_holds(rule, effective, point.value, active);
            let armed = annotation.is_some_and(|annotation| annotation.armed);
            (holds && (active || armed), annotation.and_then(|annotation| annotation.score), false)
        }
        RuleKind::Anomaly => {
            let bucket_index = baseline::bucket_of(now);
            let series = baselines
                .series
                .entry(series_key.to_string())
                .or_insert_with(|| SeriesBaseline::new(now));
            let is_first_sight = series.updates == 0;
            let series_snapshot = series.clone();

            let bucket =
                baselines.buckets.entry((series_key.to_string(), bucket_index)).or_default();
            // On score avant d'intégrer le point : sinon la valeur anormale
            // participerait à la baseline qui doit la juger, et se noierait elle-même.
            let verdict =
                baseline::evaluate(&series_snapshot, bucket, point.value, now, &rule.params);
            bucket.observe(point.value, &rule.params);

            baselines.dirty_buckets.insert((series_key.to_string(), bucket_index));
            if let Some(series) = baselines.series.get_mut(series_key) {
                series.updates = series.updates.saturating_add(1);
            }
            // La ligne de série n'est réécrite qu'à la première observation : son
            // `first_seen` ne bouge plus ensuite, et le compteur de mises à jour ne
            // vaut pas une écriture SQLite à chaque cycle.
            if is_first_sight {
                baselines.dirty_series.insert(series_key.to_string());
            }

            (verdict.exceeds, verdict.score, verdict.learning)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::alerting::group::NotifyReason;
    use crate::alerting::machine::EffectivePhase;
    use crate::alerting::model::{AnomalyParams, Operator, RuleKind, Severity, TargetSelector};
    use crate::alerting::silence::Schedule;

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000 + seconds, 0).expect("valid timestamp")
    }

    fn rule(uid: &str, kind: RuleKind, threshold: f64, for_secs: u64) -> Rule {
        Rule {
            id: 1,
            uid: uid.to_string(),
            name: format!("rule {uid}"),
            description: String::new(),
            kind,
            query: "q".to_string(),
            operator: Operator::Gt,
            threshold,
            clear_threshold: None,
            for_duration: Duration::from_secs(for_secs),
            severity: Severity::Warning,
            selector: TargetSelector::All,
            channels: Vec::new(),
            params: AnomalyParams::default(),
            unit: String::new(),
            repeat_interval: None,
            escalate_after: None,
            enabled: true,
            builtin: false,
        }
    }

    fn point(target: TargetId, value: f64) -> SeriesPoint {
        SeriesPoint {
            labels: [
                ("__name__".to_string(), "dumbmonit_x".to_string()),
                ("target".to_string(), target.to_string()),
                ("host".to_string(), format!("device-{target}")),
            ]
            .into_iter()
            .collect(),
            value,
            ts_ms: 0,
        }
    }

    fn node(id: TargetId, parent: Option<TargetId>) -> TargetNode {
        TargetNode {
            id,
            name: format!("device-{id}"),
            address: format!("10.0.0.{id}"),
            kind: "snmp".to_string(),
            parent_id: parent,
            via_agent: None,
            interval_secs: 0,
            tags: BTreeMap::new(),
            enabled: true,
            unreachable: false,
            service_down: false,
            misconfigured: false,
        }
    }

    /// Convertit les alertes d'un cycle en état stocké, pour enchaîner les cycles.
    fn to_stored(outcome: &CycleOutcome) -> Vec<StoredAlert> {
        outcome
            .alerts
            .iter()
            .map(|alert| StoredAlert {
                fingerprint: alert.fingerprint.clone(),
                rule_uid: alert.rule_uid.clone(),
                target_id: alert.target_id,
                series_key: alert.series_key.clone(),
                labels: alert.labels.clone(),
                state: alert.state.clone(),
            })
            .collect()
    }

    /// Marque comme notifiées les alertes que le cycle a effectivement groupées,
    /// exactement comme le fait le moteur après un envoi réussi.
    fn mark_notified(stored: &mut [StoredAlert], outcome: &CycleOutcome, now: DateTime<Utc>) {
        let notified: HashSet<&str> = outcome
            .groups
            .iter()
            .flat_map(|group| group.items.iter().map(|item| item.fingerprint.as_str()))
            .collect();
        for alert in stored.iter_mut() {
            if notified.contains(alert.fingerprint.as_str()) {
                alert.state.last_notified_at = Some(now);
                alert.state.notify_count += 1;
            }
        }
    }

    fn input(
        now: DateTime<Utc>,
        observations: Vec<RuleObservations>,
        targets: Vec<TargetNode>,
        previous: Vec<StoredAlert>,
    ) -> CycleInput {
        CycleInput {
            now,
            observations,
            targets,
            previous,
            silences: Vec::new(),
            unacked_after: None,
            resolutions_during_silence: ResolutionsDuringSilence::default(),
            overrides: Vec::new(),
            occurrences: HashMap::new(),
            annotations: HashMap::new(),
            correlations: Correlations::default(),
        }
    }

    #[test]
    fn une_prevision_monte_de_palier_et_reparle() {
        // « Plein dans moins de 30 jours », information au-dessus de 14 jours.
        let mut full = rule("capacity_forecast", RuleKind::Forecast, 30.0, 0);
        full.operator = Operator::Lt;
        full.severity = Severity::Info;
        let mut baselines = BaselineStore::default();
        let mut stored: Vec<StoredAlert> = Vec::new();
        let mut run = |now: i64, days: f64, stored: &mut Vec<StoredAlert>| {
            let outcome = plan_cycle(
                input(
                    at(now),
                    vec![RuleObservations {
                        rule: full.clone(),
                        series: Some(vec![point(1, days)]),
                    }],
                    vec![node(1, None)],
                    stored.clone(),
                ),
                &mut baselines,
            );
            *stored = to_stored(&outcome);
            mark_notified(stored, &outcome, at(now));
            outcome
        };

        let first = run(0, 25.0, &mut stored);
        assert_eq!(first.groups[0].items[0].reason, NotifyReason::Firing);
        assert_eq!(first.alerts[0].severity, Severity::Info);
        assert!(run(60, 24.0, &mut stored).groups.is_empty(), "same tier: quiet");

        // Sous quatorze jours : avertissement, annoncé sous la même identité.
        let warning = run(120, 13.5, &mut stored);
        assert_eq!(warning.alerts[0].severity, Severity::Warning);
        assert_eq!(warning.groups[0].items[0].reason, NotifyReason::Recurrence);
        assert!(warning.history.is_empty(), "no resolve, no new firing");

        // Sous sept jours : critique.
        let critical = run(180, 6.0, &mut stored);
        assert_eq!(critical.alerts[0].severity, Severity::Critical);
        assert_eq!(critical.groups[0].items[0].reason, NotifyReason::Recurrence);
        assert!(run(240, 5.9, &mut stored).groups.is_empty());
    }

    #[test]
    fn une_derive_ne_s_ouvre_que_si_elle_est_armee() {
        let mut drift = rule("latency_drift", RuleKind::Drift, 2.0, 0);
        drift.operator = Operator::Ge;
        let fingerprint =
            model::fingerprint(&drift.uid, &model::identity_key(&point(1, 0.0).labels));
        let annotated = |armed: bool| {
            HashMap::from([(
                fingerprint.clone(),
                Annotation { score: Some(if armed { 9.0 } else { 1.0 }), detail: None, armed },
            )])
        };
        let mut baselines = BaselineStore::default();
        let mut stored: Vec<StoredAlert> = Vec::new();
        let mut run = |now: i64, ratio: f64, armed: bool, stored: &mut Vec<StoredAlert>| {
            let mut cycle_input = input(
                at(now),
                vec![RuleObservations { rule: drift.clone(), series: Some(vec![point(1, ratio)]) }],
                vec![node(1, None)],
                stored.clone(),
            );
            cycle_input.annotations = annotated(armed);
            let outcome = plan_cycle(cycle_input, &mut baselines);
            *stored = to_stored(&outcome);
            mark_notified(stored, &outcome, at(now));
            outcome
        };

        // Trois fois la normale, mais dans le bruit habituel : rien.
        let noisy = run(0, 3.0, false, &mut stored);
        assert!(noisy.groups.is_empty());
        assert_eq!(noisy.alerts[0].state.phase, Phase::Ok);

        // Écart net : l'alerte part, avec son score.
        let fired = run(60, 3.0, true, &mut stored);
        assert_eq!(fired.groups[0].items[0].reason, NotifyReason::Firing);
        assert_eq!(fired.alerts[0].score, Some(9.0));

        // Ouverte, elle tient sur le seuil seul, même si le score retombe.
        let held = run(120, 2.5, false, &mut stored);
        assert_eq!(held.alerts[0].state.phase, Phase::Firing);

        // Revenue sous le seuil : résolue.
        let resolved = run(180, 1.1, false, &mut stored);
        assert_eq!(resolved.groups[0].items[0].reason, NotifyReason::Resolved);
    }

    #[test]
    fn chaque_fait_nouveau_reparle_sous_la_meme_alerte() {
        let web = rule("webchange_detected", RuleKind::Threshold, 0.0, 30);
        let mut baselines = BaselineStore::default();
        let occurrence = |at_s: i64, value: f64, detail: &str| {
            HashMap::from([(
                ("webchange_detected".to_string(), 1),
                Occurrence { at: at(at_s), value, detail: Some(detail.to_string()) },
            )])
        };
        let mut stored: Vec<StoredAlert> = Vec::new();
        let mut run = |now: i64, value: f64, occurrences, stored: &mut Vec<StoredAlert>| {
            let mut cycle_input = input(
                at(now),
                vec![RuleObservations { rule: web.clone(), series: Some(vec![point(1, value)]) }],
                vec![node(1, None)],
                stored.clone(),
            );
            cycle_input.occurrences = occurrences;
            let outcome = plan_cycle(cycle_input, &mut baselines);
            *stored = to_stored(&outcome);
            mark_notified(stored, &outcome, at(now));
            outcome
        };

        // Première vérification : déclenchement, avec les pages.
        assert!(run(0, 2.0, occurrence(-10, 2.0, "/a"), &mut stored).groups.is_empty());
        let fired = run(30, 2.0, occurrence(-10, 2.0, "/a"), &mut stored);
        let item = &fired.groups[0].items[0];
        assert_eq!(item.reason, NotifyReason::Firing);
        assert_eq!(item.detail.as_deref(), Some("/a"));
        let fingerprint = item.fingerprint.clone();
        assert!(run(60, 2.0, occurrence(-10, 2.0, "/a"), &mut stored).groups.is_empty());

        // Vérification suivante, encore des changements : la base le sait avant
        // la mesure, le fait attend qu'elle suive pour ne pas citer l'ancienne
        // valeur.
        assert!(run(3600, 2.0, occurrence(3590, 3.0, "/b"), &mut stored).groups.is_empty());
        let again = run(3630, 3.0, occurrence(3590, 3.0, "/b"), &mut stored);
        let item = &again.groups[0].items[0];
        assert_eq!(item.reason, NotifyReason::Recurrence);
        assert_eq!(item.detail.as_deref(), Some("/b"));
        assert_eq!(item.fingerprint, fingerprint, "same alert: silences and acks still apply");
        assert_eq!(again.alerts[0].state.firing_since, Some(at(3630)));
        assert!(again.history.is_empty(), "no resolve, no new firing in between");
        assert!(run(3660, 3.0, occurrence(3590, 3.0, "/b"), &mut stored).groups.is_empty());

        // Acquittée : le fait suivant est consommé sans bruit.
        stored[0].state.acked_until = Some(at(100_000));
        let acked = run(7230, 3.0, occurrence(7200, 3.0, "/b"), &mut stored);
        assert!(acked.groups.is_empty());
        assert_eq!(acked.alerts[0].state.firing_since, Some(at(7230)));
        stored[0].state.acked_until = None;
        assert!(run(7260, 3.0, occurrence(7200, 3.0, "/b"), &mut stored).groups.is_empty());

        // Une vérification sans changement : une seule résolution, sans détail.
        let resolved = run(10_830, 0.0, HashMap::new(), &mut stored);
        let item = &resolved.groups[0].items[0];
        assert_eq!(item.reason, NotifyReason::Resolved);
        assert_eq!(item.detail, None);
    }

    #[test]
    fn un_depassement_maintenu_finit_par_notifier_une_fois() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 300);
        let mut baselines = BaselineStore::default();

        let cycle1 = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(cycle1.alerts[0].effective_phase(), EffectivePhase::Pending);
        assert!(cycle1.groups.is_empty(), "`for` has not elapsed");

        let mut stored = to_stored(&cycle1);
        let cycle2 = plan_cycle(
            input(
                at(300),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored.clone(),
            ),
            &mut baselines,
        );
        assert_eq!(cycle2.groups.len(), 1);
        assert_eq!(cycle2.groups[0].items[0].reason, NotifyReason::Firing);
        assert_eq!(cycle2.groups[0].target_name, "device-1");

        // Cycle suivant, toujours en dépassement : sans rappel configuré, silence.
        stored = to_stored(&cycle2);
        mark_notified(&mut stored, &cycle2, at(300));
        let cycle3 = plan_cycle(
            input(
                at(360),
                vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored,
            ),
            &mut baselines,
        );
        assert!(cycle3.groups.is_empty(), "a known alert does not repeat");
    }

    #[test]
    fn une_alerte_acquittee_ne_rappelle_plus_mais_sa_resolution_est_annoncee() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.repeat_interval = Some(Duration::from_secs(600));
        let mut baselines = BaselineStore::default();

        // Déclenchement et première annonce.
        let cycle1 = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(cycle1.groups[0].items[0].reason, NotifyReason::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // L'utilisateur acquitte pour quatre heures, comme le ferait l'API.
        stored[0].state.acked_until = Some(at(14_400));
        stored[0].state.acked_by = Some("admin".to_string());

        // Rappel dû : rien ne part, la ligne garde son acquittement.
        let cycle2 = plan_cycle(
            input(
                at(600),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored.clone(),
            ),
            &mut baselines,
        );
        assert!(cycle2.groups.is_empty(), "acked: no reminder");
        assert_eq!(cycle2.alerts[0].state.acked_until, Some(at(14_400)));
        assert!(cycle2.alerts[0].state.is_acked(at(600)));

        // Acquittement échu, toujours en dépassement : le rappel repart.
        let stored = to_stored(&cycle2);
        let cycle3 = plan_cycle(
            input(
                at(14_400),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored.clone(),
            ),
            &mut baselines,
        );
        assert_eq!(cycle3.groups.len(), 1, "expired: reminders come back");
        assert_eq!(cycle3.groups[0].items[0].reason, NotifyReason::Reminder);

        // Résolution pendant un acquittement : annoncée, et l'acquittement effacé.
        let cycle4 = plan_cycle(
            input(
                at(1200),
                vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 50.0)]) }],
                vec![node(1, None)],
                stored,
            ),
            &mut baselines,
        );
        assert_eq!(cycle4.groups.len(), 1, "the resolution is always announced");
        assert_eq!(cycle4.groups[0].items[0].reason, NotifyReason::Resolved);
        assert_eq!(cycle4.alerts[0].state.phase, Phase::Resolved);
        assert_eq!(cycle4.alerts[0].state.acked_until, None, "ack cleared on resolution");
        assert_eq!(cycle4.alerts[0].state.acked_by, None);
    }

    #[test]
    fn une_alerte_ecartee_se_tait_jusqu_a_sa_resolution_et_la_suivante_alerte() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.repeat_interval = Some(Duration::from_secs(600));
        cpu.escalate_after = Some(Duration::from_secs(1800));
        let mut baselines = BaselineStore::default();
        let cycle = |now: i64, value: f64, stored: Vec<StoredAlert>, b: &mut BaselineStore| {
            plan_cycle(
                input(
                    at(now),
                    vec![RuleObservations {
                        rule: cpu.clone(),
                        series: Some(vec![point(1, value)]),
                    }],
                    vec![node(1, None)],
                    stored,
                ),
                b,
            )
        };

        // Déclenchement et première annonce.
        let cycle1 = cycle(0, 95.0, Vec::new(), &mut baselines);
        assert_eq!(cycle1.groups[0].items[0].reason, NotifyReason::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // « J'ai compris », comme le ferait l'API.
        stored[0].state.dismissed_at = Some(at(30));
        stored[0].state.dismissed_by = Some("admin".to_string());

        // Des jours plus tard, rappels et escalade dus : rien ne part.
        for now in [600, 1800, 7200, 3 * 86_400] {
            let outcome = cycle(now, 95.0, stored.clone(), &mut baselines);
            assert!(outcome.groups.is_empty(), "dismissed: nothing at {now}");
            assert!(outcome.alerts[0].state.is_dismissed());
            stored = to_stored(&outcome);
        }

        // La condition retombe : résolution muette, consignée avec son auteur.
        let resolved = cycle(3 * 86_400 + 60, 50.0, stored, &mut baselines);
        assert_eq!(resolved.alerts[0].state.phase, Phase::Resolved);
        assert!(resolved.groups.is_empty(), "no resolution message for a dismissed alert");
        assert_eq!(resolved.history.len(), 1);
        assert_eq!(resolved.history[0].transition.to, Phase::Resolved);
        assert_eq!(resolved.history[0].reason, "dismissed by admin");
        assert_eq!(resolved.alerts[0].state.dismissed_at, None);

        // Cycle suivant au repos : toujours rien à rejouer.
        let stored = to_stored(&resolved);
        let calm = cycle(3 * 86_400 + 120, 50.0, stored, &mut baselines);
        assert!(calm.groups.is_empty());

        // Elle revient : nouvelle occurrence, annoncée normalement.
        let stored = to_stored(&calm);
        let back = cycle(3 * 86_400 + 180, 95.0, stored, &mut baselines);
        assert_eq!(back.groups.len(), 1, "a new occurrence alerts again");
        assert_eq!(back.groups[0].items[0].reason, NotifyReason::Firing);
        assert!(!back.alerts[0].state.is_dismissed());
    }

    #[test]
    fn une_alerte_fermee_a_la_main_ne_revient_qu_apres_le_retour_au_calme() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.repeat_interval = Some(Duration::from_secs(600));
        let mut baselines = BaselineStore::default();
        let cycle = |now: i64, value: f64, stored: Vec<StoredAlert>, b: &mut BaselineStore| {
            plan_cycle(
                input(
                    at(now),
                    vec![RuleObservations {
                        rule: cpu.clone(),
                        series: Some(vec![point(1, value)]),
                    }],
                    vec![node(1, None)],
                    stored,
                ),
                b,
            )
        };
        let cycle1 = cycle(0, 95.0, Vec::new(), &mut baselines);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // Fermée à la main, comme le ferait l'API.
        stored[0].state.resolve_closed(at(30));
        stored[0].state.closed_at = Some(at(30));
        stored[0].state.closed_by = Some("admin".to_string());

        // La condition tient : ni rappel, ni résolution, ni redéclenchement.
        for now in [600, 7200, 86_400] {
            let outcome = cycle(now, 95.0, stored.clone(), &mut baselines);
            assert!(outcome.groups.is_empty(), "closed: nothing at {now}");
            assert!(outcome.history.is_empty());
            assert_eq!(outcome.alerts[0].state.phase, Phase::Resolved);
            stored = to_stored(&outcome);
        }

        // Retour au calme, puis la condition revient : une alerte neuve.
        let calm = cycle(86_460, 50.0, stored, &mut baselines);
        assert!(calm.groups.is_empty());
        assert!(!calm.alerts[0].state.is_closed());
        let back = cycle(86_520, 95.0, to_stored(&calm), &mut baselines);
        assert_eq!(back.groups.len(), 1);
        assert_eq!(back.groups[0].items[0].reason, NotifyReason::Firing);
    }

    #[test]
    fn une_severite_choisie_a_la_main_prime_sur_celle_de_la_regle() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let observe = |now: i64, stored: Vec<StoredAlert>| {
            input(
                at(now),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored,
            )
        };
        let cycle1 = plan_cycle(observe(0, Vec::new()), &mut baselines);
        assert_eq!(cycle1.alerts[0].severity, cpu.severity);
        let mut stored = to_stored(&cycle1);
        stored[0].state.severity_override = Some(Severity::Critical);
        let cycle2 = plan_cycle(observe(60, stored), &mut baselines);
        assert_eq!(cycle2.alerts[0].severity, Severity::Critical);
    }

    #[test]
    fn une_alerte_ecartee_puis_retablie_reparle() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.repeat_interval = Some(Duration::from_secs(600));
        let mut baselines = BaselineStore::default();
        let cycle1 = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));
        stored[0].state.dismissed_at = Some(at(30));
        stored[0].state.dismissed_by = Some("admin".to_string());
        // Annulé (« Undo ») : la ligne est rétablie, les rappels reprennent.
        stored[0].state.dismissed_at = None;
        stored[0].state.dismissed_by = None;
        let cycle2 = plan_cycle(
            input(
                at(600),
                vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                stored,
            ),
            &mut baselines,
        );
        assert_eq!(cycle2.groups.len(), 1);
        assert_eq!(cycle2.groups[0].items[0].reason, NotifyReason::Reminder);
    }

    #[test]
    fn la_disparition_d_une_serie_resout_l_alerte() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let cycle1 = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        let cycle2 = plan_cycle(
            input(
                at(60),
                vec![RuleObservations { rule: cpu, series: Some(Vec::new()) }],
                vec![node(1, None)],
                stored,
            ),
            &mut baselines,
        );
        assert_eq!(cycle2.alerts[0].state.phase, Phase::Resolved);
        assert_eq!(cycle2.groups[0].items[0].reason, NotifyReason::Resolved);
    }

    #[test]
    fn une_panne_de_victoriametrics_ne_resout_rien() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let cycle1 = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        let stored = to_stored(&cycle1);

        let cycle2 = plan_cycle(
            input(
                at(60),
                vec![RuleObservations { rule: cpu, series: None }],
                vec![node(1, None)],
                stored.clone(),
            ),
            &mut baselines,
        );
        assert!(cycle2.alerts.is_empty(), "no evaluation");
        assert!(cycle2.groups.is_empty(), "no misleading \"all clear\"");
        assert_eq!(cycle2.carried_over, vec![stored[0].fingerprint.clone()]);
    }

    #[test]
    fn une_erreur_de_configuration_ne_fait_pas_sonner_monitor_unreachable() {
        // relais-groupe sans relais disponible(1) : erreur de configuration,
        // plus aucune mesure. nas(2) : vraiment muet. Seul le second sonne.
        let mut misconfigured = node(1, None);
        misconfigured.misconfigured = true;
        let host_down = rule(model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations {
                    rule: host_down,
                    series: Some(vec![point(1, 600.0), point(2, 600.0)]),
                }],
                vec![misconfigured, node(2, None)],
                Vec::new(),
            ),
            &mut baselines,
        );

        assert!(
            outcome.alerts.iter().all(|a| a.target_id != Some(1)),
            "a configuration error is shown, never notified"
        );
        let nas = outcome.alerts.iter().find(|a| a.target_id == Some(2)).expect("nas");
        assert_eq!(nas.state.phase, Phase::Firing, "a real outage still fires");
        assert_eq!(outcome.groups.len(), 1);
        assert_eq!(outcome.groups[0].target_name, "device-2");
    }

    #[test]
    fn la_panne_d_un_grand_parent_supprime_toute_la_descendance() {
        // box(1) → switch(2) → nas(3)
        let targets = vec![node(1, None), node(2, Some(1)), node(3, Some(2))];
        let host_down = rule(model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![
                    RuleObservations {
                        rule: host_down,
                        // Les trois équipements sont muets, mais un seul est en cause.
                        series: Some(vec![point(1, 600.0), point(2, 600.0), point(3, 600.0)]),
                    },
                    RuleObservations { rule: cpu, series: Some(vec![point(3, 99.0)]) },
                ],
                targets,
                Vec::new(),
            ),
            &mut baselines,
        );

        assert_eq!(outcome.groups.len(), 1, "a single notification for the whole cascade");
        assert_eq!(outcome.groups[0].target_name, "device-1", "the root cause");

        let phases: BTreeMap<&str, EffectivePhase> =
            outcome.alerts.iter().map(|a| (a.fingerprint.as_str(), a.effective_phase())).collect();
        assert_eq!(phases.len(), 4);
        let suppressed = phases.values().filter(|p| **p == EffectivePhase::Suppressed).count();
        assert_eq!(suppressed, 3, "switch, nas, and the nas CPU");
    }

    #[test]
    fn un_relais_declare_injoignable_supprime_ses_equipements_avant_sa_propre_alerte() {
        // relais(9) ← nas(3), interrogé par le relais. Le relais est muet depuis
        // peu : son `up`, que le serveur écrit tant que son dernier lot n'a pas
        // trop vieilli, est encore frais et son `host_down` ne part pas ; mais le
        // serveur a déjà noté « injoignable » à sa dernière sonde. Le NAS, lui,
        // n'a plus de mesure depuis la dernière sonde relayée.
        let mut relay = node(9, None);
        relay.unreachable = true;
        let mut nas = node(3, None);
        nas.via_agent = Some(9);
        let host_down = rule(model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations {
                    rule: host_down,
                    series: Some(vec![point(9, 60.0), point(3, 600.0)]),
                }],
                vec![relay, nas],
                Vec::new(),
            ),
            &mut baselines,
        );

        let nas = outcome.alerts.iter().find(|a| a.target_id == Some(3)).expect("nas");
        assert_eq!(nas.state.phase, Phase::Firing);
        assert_eq!(nas.effective_phase(), EffectivePhase::Suppressed);
        assert_eq!(nas.state.suppressed_by, Some(9), "the relay explains the outage");
        assert!(outcome.groups.is_empty(), "nothing is notified for the device");

        // Le relais reste libre de porter sa propre alerte : le verdict enregistré
        // ne l'étouffe pas lui-même.
        let relay = outcome.alerts.iter().find(|a| a.target_id == Some(9)).expect("relay");
        assert_eq!(relay.state.phase, Phase::Ok);
        assert!(!relay.state.suppressed);
    }

    /// Switch(1) surveillé par ping, cent équipements derrière lui, eux aussi
    /// surveillés par ping. `service_down` vaut 1 quand la sonde échoue.
    fn switch_et_cent_enfants() -> Vec<TargetNode> {
        let mut targets = vec![node(1, None)];
        targets.extend((100..200).map(|id| node(id, Some(1))));
        targets
    }

    fn service_down_obs(failing: &[TargetId], healthy: &[TargetId]) -> RuleObservations {
        let mut series: Vec<SeriesPoint> = failing.iter().map(|&id| point(id, 1.0)).collect();
        series.extend(healthy.iter().map(|&id| point(id, 0.0)));
        RuleObservations {
            rule: rule(model::RULE_SERVICE_DOWN, RuleKind::Threshold, 0.0, 0),
            series: Some(series),
        }
    }

    #[test]
    fn un_switch_dont_le_ping_tombe_masque_ses_cent_enfants() {
        let children: Vec<TargetId> = (100..200).collect();
        let mut failing = vec![1];
        failing.extend(&children);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(at(0), vec![service_down_obs(&failing, &[])], switch_et_cent_enfants(), vec![]),
            &mut baselines,
        );

        let phase =
            |p: EffectivePhase| outcome.alerts.iter().filter(|a| a.effective_phase() == p).count();
        assert_eq!(phase(EffectivePhase::Firing), 1, "only the switch fires");
        assert_eq!(phase(EffectivePhase::Suppressed), 100, "every child is hidden");
        let switch = outcome.alerts.iter().find(|a| a.target_id == Some(1)).expect("switch");
        assert!(!switch.state.suppressed, "the parent keeps its own alert");
        assert!(
            outcome
                .alerts
                .iter()
                .filter(|a| a.target_id != Some(1))
                .all(|a| a.state.suppressed_by == Some(1)),
            "the switch is named as the cause"
        );
        assert_eq!(outcome.groups.len(), 1, "a single notification");
        assert_eq!(outcome.groups[0].target_name, "device-1");
    }

    #[test]
    fn un_simple_avertissement_du_parent_ne_masque_pas_ses_enfants() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let disk = rule("disk_almost_full", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![
                    // Le switch souffre mais répond : processeur et disque au plafond,
                    // sa sonde de disponibilité réussit.
                    RuleObservations { rule: cpu, series: Some(vec![point(1, 99.0)]) },
                    RuleObservations { rule: disk, series: Some(vec![point(1, 95.0)]) },
                    service_down_obs(&[100, 101], &[1]),
                ],
                switch_et_cent_enfants(),
                Vec::new(),
            ),
            &mut baselines,
        );

        assert!(outcome.alerts.iter().all(|a| !a.state.suppressed), "nothing is hidden");
        let notified: HashSet<&str> =
            outcome.groups.iter().map(|g| g.target_name.as_str()).collect();
        assert_eq!(notified, HashSet::from(["device-1", "device-100", "device-101"]));
    }

    #[test]
    fn au_retour_du_parent_les_enfants_encore_en_panne_sont_notifies() {
        let mut baselines = BaselineStore::default();
        let targets = vec![node(1, None), node(2, Some(1)), node(3, Some(1))];

        let cycle1 = plan_cycle(
            input(at(0), vec![service_down_obs(&[1, 2, 3], &[])], targets.clone(), Vec::new()),
            &mut baselines,
        );
        assert_eq!(cycle1.groups.len(), 1, "only the parent");
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // Le switch revient ; le nas(2) est toujours muet, le serveur(3) aussi
        // revenu.
        let cycle2 = plan_cycle(
            input(at(60), vec![service_down_obs(&[2], &[1, 3])], targets, stored),
            &mut baselines,
        );
        let by_target = |id: TargetId| {
            cycle2.alerts.iter().find(|a| a.target_id == Some(id)).expect("alert").clone()
        };
        assert_eq!(by_target(1).state.phase, Phase::Resolved);
        let nas = by_target(2);
        assert_eq!(nas.effective_phase(), EffectivePhase::Firing, "no longer hidden");
        assert_eq!(nas.state.suppressed_by, None);
        // Le serveur, jamais annoncé, se résout sans bruit.
        assert_eq!(by_target(3).state.phase, Phase::Resolved);

        let mut notified: Vec<(&str, NotifyReason)> = cycle2
            .groups
            .iter()
            .flat_map(|g| g.items.iter().map(move |i| (g.target_name.as_str(), i.reason)))
            .collect();
        notified.sort_by_key(|(name, _)| *name);
        assert_eq!(
            notified,
            vec![("device-1", NotifyReason::Resolved), ("device-2", NotifyReason::Firing)],
            "the parent's recovery, and the child that is still down"
        );
    }

    #[test]
    fn la_panne_de_service_d_un_grand_parent_masque_toute_la_descendance() {
        // box(1) → switch(2) → nas(3), et nas(4) directement sous un switch(5)
        // sain, lui-même sous la box.
        let targets = vec![
            node(1, None),
            node(2, Some(1)),
            node(3, Some(2)),
            node(5, Some(1)),
            node(4, Some(5)),
        ];
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(at(0), vec![service_down_obs(&[1, 2, 3, 4], &[5])], targets, Vec::new()),
            &mut baselines,
        );

        let culprit = |id: TargetId| {
            let alert = outcome.alerts.iter().find(|a| a.target_id == Some(id)).expect("alert");
            alert.state.suppressed.then_some(alert.state.suppressed_by).flatten()
        };
        assert_eq!(culprit(1), None, "the root cause is told");
        assert_eq!(culprit(2), Some(1));
        assert_eq!(culprit(3), Some(2), "the nearest ancestor that is down");
        assert_eq!(culprit(4), Some(1), "a healthy middle link does not break the chain");
        assert_eq!(outcome.groups.len(), 1);
        assert_eq!(outcome.groups[0].target_name, "device-1");
    }

    #[test]
    fn un_parent_dont_la_sonde_echoue_masque_ses_enfants_avant_sa_propre_alerte() {
        // Le switch(1) vient d'échouer : `last_error` dit « Service down », mais
        // sa règle attend encore sa confirmation. L'enfant, lui, part tout de suite.
        let mut switch = node(1, None);
        switch.service_down = true;
        let mut slow = service_down_obs(&[1], &[]);
        slow.rule.for_duration = Duration::from_secs(180);
        let child = RuleObservations {
            rule: rule("child_down", RuleKind::Threshold, 0.0, 0),
            series: Some(vec![point(2, 1.0)]),
        };
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(at(0), vec![slow, child], vec![switch, node(2, Some(1))], Vec::new()),
            &mut baselines,
        );

        let switch = outcome.alerts.iter().find(|a| a.target_id == Some(1)).expect("switch");
        assert_eq!(switch.state.phase, Phase::Pending);
        assert!(!switch.state.suppressed, "its own verdict does not hide the switch");
        let child = outcome.alerts.iter().find(|a| a.target_id == Some(2)).expect("child");
        assert_eq!(child.effective_phase(), EffectivePhase::Suppressed);
        assert_eq!(child.state.suppressed_by, Some(1));
        assert!(outcome.groups.is_empty());
    }

    #[test]
    fn le_delai_d_escalade_de_la_politique_atteint_le_groupe() {
        // Règle sans rappel : sans escalade, l'alerte ne parlerait qu'une fois.
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let mut first = input(
            at(0),
            vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
            vec![node(1, None)],
            Vec::new(),
        );
        first.unacked_after = Some(std::time::Duration::from_secs(900));
        let outcome = plan_cycle(first, &mut baselines);
        assert_eq!(outcome.groups[0].items[0].reason, NotifyReason::Firing);
        // Le groupe porte aussi la fiche de l'équipement, dont vit le filtre de
        // routage d'un canal.
        assert_eq!(outcome.groups[0].target_kind, "snmp");
        let mut stored = to_stored(&outcome);
        mark_notified(&mut stored, &outcome, at(0));

        // Un quart d'heure plus tard, toujours personne : le relais est dû.
        let mut later = input(
            at(900),
            vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
            vec![node(1, None)],
            stored.clone(),
        );
        later.unacked_after = Some(std::time::Duration::from_secs(900));
        let outcome = plan_cycle(later, &mut baselines);
        assert_eq!(outcome.groups[0].items[0].reason, NotifyReason::Unacked);

        // La même minute, mais acquittée : rien ne part.
        stored[0].state.acked_until = Some(at(14_400));
        let mut acked = input(
            at(900),
            vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 95.0)]) }],
            vec![node(1, None)],
            stored,
        );
        acked.unacked_after = Some(std::time::Duration::from_secs(900));
        let outcome = plan_cycle(acked, &mut baselines);
        assert!(outcome.groups.is_empty(), "somebody is on it");
    }

    #[test]
    fn un_cycle_de_parente_n_empeche_pas_le_cycle_d_aboutir() {
        // 1 → 2 → 1 : la base l'autorise, le moteur ne doit pas s'y perdre.
        let targets = vec![node(1, Some(2)), node(2, Some(1))];
        let host_down = rule(model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations {
                    rule: host_down,
                    series: Some(vec![point(1, 600.0), point(2, 600.0)]),
                }],
                targets,
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(outcome.alerts.len(), 2);
        // Chacun est le parent de l'autre et tous deux sont tombés : ils se
        // suppriment mutuellement, mais le cycle se termine — c'est l'essentiel.
        assert!(outcome.alerts.iter().all(|a| a.state.suppressed));
    }

    #[test]
    fn une_fenetre_de_maintenance_fait_taire_sans_arreter_le_suivi() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let silence = Silence {
            id: 1,
            name: "maintenance".to_string(),
            comment: String::new(),
            target_id: Some(1),
            matchers: BTreeMap::new(),
            schedule: Schedule::Once { starts_at: at(-60), ends_at: at(600) },
            enabled: true,
        };
        let mut baselines = BaselineStore::default();

        let mut cycle_input = input(
            at(0),
            vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 95.0)]) }],
            vec![node(1, None)],
            Vec::new(),
        );
        cycle_input.silences = vec![silence];
        let pendant = plan_cycle(cycle_input, &mut baselines);

        assert!(pendant.groups.is_empty(), "silent during maintenance");
        assert_eq!(pendant.alerts[0].state.phase, Phase::Firing, "but tracking continues");
        assert!(pendant.alerts[0].state.silenced);

        // Fin de maintenance : l'alerte est notifiée une fois, sans repartir de zéro.
        let apres = plan_cycle(
            input(
                at(700),
                vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 95.0)]) }],
                vec![node(1, None)],
                to_stored(&pendant),
            ),
            &mut baselines,
        );
        assert_eq!(apres.groups.len(), 1);
        assert_eq!(apres.alerts[0].state.firing_since, Some(at(0)), "the age is kept");
    }

    /// Annonce une alerte à t=0, puis la fait se résoudre à t=60, avec ou sans
    /// silence couvrant ce moment-là. Renvoie le cycle de résolution et celui qui
    /// suit la fin du silence.
    fn resolution_scenario(
        mode: ResolutionsDuringSilence,
        silenced_at_resolution: bool,
    ) -> (CycleOutcome, CycleOutcome) {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let silence = Silence {
            id: 1,
            name: "maintenance".to_string(),
            comment: String::new(),
            target_id: Some(1),
            matchers: BTreeMap::new(),
            schedule: Schedule::Once { starts_at: at(30), ends_at: at(300) },
            enabled: true,
        };
        let mut baselines = BaselineStore::default();
        let observe = |value: f64| {
            vec![RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, value)]) }]
        };

        let mut cycle1 = input(at(0), observe(95.0), vec![node(1, None)], Vec::new());
        cycle1.resolutions_during_silence = mode;
        let announced = plan_cycle(cycle1, &mut baselines);
        assert_eq!(announced.groups.len(), 1, "the problem is announced");
        let mut stored = to_stored(&announced);
        mark_notified(&mut stored, &announced, at(0));

        let mut cycle2 = input(at(60), observe(10.0), vec![node(1, None)], stored);
        cycle2.resolutions_during_silence = mode;
        if silenced_at_resolution {
            cycle2.silences = vec![silence.clone()];
        }
        let resolved = plan_cycle(cycle2, &mut baselines);
        assert_eq!(resolved.alerts[0].state.silenced, silenced_at_resolution);
        assert_eq!(resolved.history.len(), 1, "the transition is always recorded");

        let mut stored = to_stored(&resolved);
        mark_notified(&mut stored, &resolved, at(60));
        let mut cycle3 = input(at(400), observe(10.0), vec![node(1, None)], stored);
        cycle3.resolutions_during_silence = mode;
        let after = plan_cycle(cycle3, &mut baselines);
        (resolved, after)
    }

    #[test]
    fn une_resolution_sous_silence_est_tue_par_defaut_et_jamais_rejouee() {
        let (resolved, after) = resolution_scenario(ResolutionsDuringSilence::Suppress, true);
        assert!(resolved.groups.is_empty(), "no recovery message during the silence");
        assert_eq!(resolved.history[0].transition.to, Phase::Resolved);
        assert_eq!(resolved.history[0].reason, "maintenance window", "history says why");
        assert!(after.groups.is_empty(), "and none once the silence is over");
    }

    #[test]
    fn une_resolution_sous_silence_part_si_le_reglage_le_demande() {
        let (resolved, _) = resolution_scenario(ResolutionsDuringSilence::Send, true);
        assert_eq!(resolved.groups.len(), 1);
        assert_eq!(resolved.groups[0].items[0].reason, NotifyReason::Resolved);
    }

    #[test]
    fn une_resolution_hors_silence_part_dans_les_deux_modes() {
        for mode in [ResolutionsDuringSilence::Suppress, ResolutionsDuringSilence::Send] {
            let (resolved, _) = resolution_scenario(mode, false);
            assert_eq!(resolved.groups.len(), 1, "{mode:?}");
            assert_eq!(resolved.groups[0].items[0].reason, NotifyReason::Resolved);
        }
    }

    /// Un silence posé avec les étiquettes exactes d'une série (le « snooze »
    /// d'une seule alerte, côté interface) ne doit taire que celle-ci : une autre
    /// règle sur le même équipement continue de parler.
    #[test]
    fn un_silence_a_etiquettes_precises_ne_fait_taire_qu_une_seule_alerte() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let disk = rule("disk_almost_full", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        // Deux séries distinctes du même équipement : seule celle du CPU doit
        // correspondre au silence, par son nom de métrique propre.
        let cpu_point = SeriesPoint {
            labels: [
                ("__name__".to_string(), "dumbmonit_cpu_usage_percent".to_string()),
                ("target".to_string(), "1".to_string()),
                ("host".to_string(), "device-1".to_string()),
            ]
            .into_iter()
            .collect(),
            value: 95.0,
            ts_ms: 0,
        };
        let disk_point = SeriesPoint {
            labels: [
                ("__name__".to_string(), "dumbmonit_disk_used_percent".to_string()),
                ("target".to_string(), "1".to_string()),
                ("host".to_string(), "device-1".to_string()),
            ]
            .into_iter()
            .collect(),
            value: 95.0,
            ts_ms: 0,
        };
        let silence = Silence {
            id: 1,
            name: "Snooze · cpu_high · device-1".to_string(),
            comment: String::new(),
            target_id: Some(1),
            matchers: cpu_point.labels.clone(),
            schedule: Schedule::Once { starts_at: at(-60), ends_at: at(3600) },
            enabled: true,
        };

        let mut cycle_input = input(
            at(0),
            vec![
                RuleObservations { rule: cpu, series: Some(vec![cpu_point]) },
                RuleObservations { rule: disk, series: Some(vec![disk_point]) },
            ],
            vec![node(1, None)],
            Vec::new(),
        );
        cycle_input.silences = vec![silence];
        let outcome = plan_cycle(cycle_input, &mut baselines);

        let cpu_alert = outcome.alerts.iter().find(|a| a.rule_uid == "cpu_high").unwrap();
        let disk_alert = outcome.alerts.iter().find(|a| a.rule_uid == "disk_almost_full").unwrap();
        assert!(cpu_alert.state.silenced, "the snoozed alert is quiet");
        assert!(!disk_alert.state.silenced, "a sibling rule on the same device still speaks");
        assert_eq!(outcome.groups.len(), 1, "only the disk alert is announced");
        assert_eq!(outcome.groups[0].items[0].fingerprint, disk_alert.fingerprint);
    }

    #[test]
    fn une_anomalie_notifie_une_fois_l_apprentissage_termine() {
        let mut anomaly = rule("cpu_anomaly", RuleKind::Anomaly, 0.0, 0);
        // Un seul échantillon suffit à nourrir le seau : le test porte sur la sortie
        // d'apprentissage, pas sur la maturité des seaux.
        anomaly.params.min_samples = 1;
        let mut baselines = BaselineStore::default();
        let start = at(0);

        let premier = plan_cycle(
            input(
                start,
                vec![RuleObservations {
                    rule: anomaly.clone(),
                    series: Some(vec![point(1, 50.0)]),
                }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert!(premier.alerts[0].state.learning);

        // Quatorze jours plus tard, exactement deux semaines : même seau saisonnier,
        // et l'apprentissage vient de s'achever.
        let now = start + chrono::TimeDelta::days(14);
        let outcome = plan_cycle(
            input(
                now,
                vec![RuleObservations { rule: anomaly, series: Some(vec![point(1, 5_000.0)]) }],
                vec![node(1, None)],
                to_stored(&premier),
            ),
            &mut baselines,
        );
        assert!(!outcome.alerts[0].state.learning, "learning finished");
        assert_eq!(outcome.alerts[0].state.phase, Phase::Firing);
        assert_eq!(outcome.groups.len(), 1, "detection finally speaks up");
        assert!(outcome.alerts[0].score.is_some_and(|s| s > 3.5));
    }

    #[test]
    fn une_anomalie_en_apprentissage_progresse_mais_ne_notifie_pas() {
        let mut anomaly = rule("cpu_anomaly", RuleKind::Anomaly, 0.0, 0);
        anomaly.params.min_samples = 1;
        let mut baselines = BaselineStore::default();
        let start = at(0);

        let premier = plan_cycle(
            input(
                start,
                vec![RuleObservations {
                    rule: anomaly.clone(),
                    series: Some(vec![point(1, 50.0)]),
                }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );

        // Sept jours plus tard : même seau, mais l'apprentissage court toujours.
        let outcome = plan_cycle(
            input(
                start + chrono::TimeDelta::days(7),
                vec![RuleObservations { rule: anomaly, series: Some(vec![point(1, 5_000.0)]) }],
                vec![node(1, None)],
                to_stored(&premier),
            ),
            &mut baselines,
        );
        assert!(outcome.alerts[0].state.learning);
        assert_eq!(
            outcome.alerts[0].state.phase,
            Phase::Firing,
            "the machine advances so the UI shows what would have fired"
        );
        assert!(outcome.groups.is_empty(), "but nothing is notified while learning");
        assert!(outcome.alerts[0].score.is_some_and(|s| s > 3.5));
    }

    #[test]
    fn une_serie_hors_selecteur_est_ignoree() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.selector = TargetSelector::Ids { ids: vec![2] };
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu, series: Some(vec![point(1, 99.0)]) }],
                vec![node(1, None), node(2, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert!(outcome.alerts.is_empty());
    }

    #[test]
    fn une_serie_sans_cible_connue_reste_evaluee_et_notifiee() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let mut orpheline = point(9, 99.0);
        orpheline.labels.remove("target");
        orpheline.labels.insert("host".to_string(), "unknown".to_string());

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu, series: Some(vec![orpheline]) }],
                Vec::new(),
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(outcome.alerts.len(), 1);
        assert_eq!(outcome.alerts[0].target_id, None);
        assert_eq!(outcome.groups[0].target_name, "unknown");
    }

    #[test]
    fn la_serie_d_un_equipement_supprime_est_ignoree_et_son_alerte_s_eteint_sans_bruit() {
        let down = rule(crate::alerting::model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();
        let obs = || RuleObservations { rule: down.clone(), series: Some(vec![point(1, 600.0)]) };

        let cycle1 =
            plan_cycle(input(at(0), vec![obs()], vec![node(1, None)], Vec::new()), &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);
        assert_eq!(cycle1.groups.len(), 1);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // La cible est supprimée ; sa série, orpheline, traîne encore sept jours
        // dans VictoriaMetrics.
        let cycle2 = plan_cycle(input(at(30), vec![obs()], Vec::new(), stored), &mut baselines);
        assert!(cycle2.alerts.is_empty(), "nothing evaluated, nothing kept: {:?}", cycle2.alerts);
        assert!(cycle2.groups.is_empty(), "no notification, not even a \"resolved\"");
        assert!(cycle2.carried_over.is_empty());
        assert_eq!(cycle2.history.len(), 1, "the timeline keeps a trace");
        assert_eq!(
            cycle2.history[0].transition,
            Transition { from: Phase::Firing, to: Phase::Resolved }
        );
        assert_eq!(cycle2.history[0].reason, FORGOTTEN_TARGET_REASON);
        assert_eq!(cycle2.history[0].target_id, Some(1));

        // Cycle suivant : la série orpheline ne recrée rien.
        let cycle3 = plan_cycle(input(at(60), vec![obs()], Vec::new(), Vec::new()), &mut baselines);
        assert!(cycle3.alerts.is_empty());
        assert!(cycle3.history.is_empty());
    }

    #[test]
    fn un_equipement_desactive_ne_porte_plus_d_alerte() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let obs = || RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 99.0)]) };

        let cycle1 =
            plan_cycle(input(at(0), vec![obs()], vec![node(1, None)], Vec::new()), &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        let mut paused = node(1, None);
        paused.enabled = false;
        let cycle2 = plan_cycle(input(at(30), vec![obs()], vec![paused], stored), &mut baselines);
        assert!(cycle2.alerts.is_empty());
        assert!(cycle2.groups.is_empty(), "silence: the user paused the device on purpose");
        assert_eq!(cycle2.history[0].reason, FORGOTTEN_TARGET_REASON);
    }

    #[test]
    fn un_renommage_ne_cree_pas_une_seconde_alerte() {
        let down = rule(crate::alerting::model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();

        // Avant le renommage : tout va bien.
        let calm = RuleObservations { rule: down.clone(), series: Some(vec![point(1, 30.0)]) };
        let cycle1 =
            plan_cycle(input(at(0), vec![calm], vec![node(1, None)], Vec::new()), &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Ok);

        // Après : l'ancienne série (ancien `host`) se tait et vieillit, la nouvelle
        // est fraîche. Les deux se réduisent à la même empreinte ; seule celle qui
        // porte le nom courant compte.
        let mut renamed = node(1, None);
        renamed.name = "device-1-renamed".to_string();
        let mut fresh = point(1, 20.0);
        fresh.labels.insert("host".to_string(), "device-1-renamed".to_string());
        let stale = point(1, 900.0);
        for series in [vec![stale.clone(), fresh.clone()], vec![fresh.clone(), stale.clone()]] {
            let obs = RuleObservations { rule: down.clone(), series: Some(series) };
            let cycle = plan_cycle(
                input(at(30), vec![obs], vec![renamed.clone()], to_stored(&cycle1)),
                &mut baselines,
            );
            assert_eq!(cycle.alerts.len(), 1, "one identity per device and rule");
            assert_eq!(cycle.alerts[0].state.phase, Phase::Ok, "the stale series is ignored");
            assert_eq!(cycle.alerts[0].fingerprint, cycle1.alerts[0].fingerprint);
            assert!(cycle.groups.is_empty());
        }
    }

    /// Démo 0.22.0 : un nom de domaine consulté toutes les heures sonnait
    /// « Monitor unreachable » dix minutes après sa première sonde, réussie.
    /// L'âge du dernier échantillon se compare à trois périodes de la cible.
    #[test]
    fn une_cible_lente_n_est_pas_injoignable_entre_deux_sondes() {
        let down = rule(crate::alerting::model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();
        let mut hourly = node(1, None);
        hourly.interval_secs = 3600;
        let mut minutely = node(2, None);
        minutely.interval_secs = 60;
        let targets = vec![hourly, minutely];

        let obs = RuleObservations {
            rule: down.clone(),
            series: Some(vec![point(1, 658.0), point(2, 658.0)]),
        };
        let first = input(at(0), vec![obs], targets.clone(), Vec::new());
        let cycle = plan_cycle(first, &mut baselines);
        let phase = |cycle: &CycleOutcome, id: TargetId| {
            cycle.alerts.iter().find(|a| a.target_id == Some(id)).map(|a| a.state.phase)
        };
        assert_ne!(phase(&cycle, 1), Some(Phase::Firing), "an hour between probes is normal");
        assert_eq!(phase(&cycle, 2), Some(Phase::Firing), "the default period is unchanged");

        // Trois heures sans mesure : la cible lente est bien tombée.
        let obs = RuleObservations { rule: down, series: Some(vec![point(1, 10_900.0)]) };
        let cycle = plan_cycle(input(at(30), vec![obs], targets, Vec::new()), &mut baselines);
        let alert = cycle.alerts.iter().find(|a| a.target_id == Some(1)).expect("alert");
        assert_eq!(alert.state.phase, Phase::Firing);
        assert_eq!(alert.threshold, 10_800.0, "the message cites the limit actually applied");
    }

    /// Cas du labo : une option (`port`) cesse d'être exportée en `tag_port`.
    /// L'ancienne série de `dumbmonit_up` n'est plus écrite mais reste dans la
    /// fenêtre de sept jours, son âge croît ; elle se confond avec la nouvelle
    /// sous la même empreinte. Quel que soit l'ordre de la réponse, c'est la plus
    /// fraîche qui compte : pas d'alerte fantôme, et celle qui sonnait se résout.
    #[test]
    fn une_variante_figee_de_up_ne_fait_pas_sonner_host_down() {
        let down = rule(crate::alerting::model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();
        let mut target = node(1, None);
        target.tags.insert("port".to_string(), "8443".to_string());

        let mut stale = point(1, 4000.0);
        stale.labels.insert("tag_port".to_string(), "8443".to_string());
        let fresh = point(1, 20.0);

        // L'alerte fantôme était déjà partie, rattachée à l'ancienne variante.
        let phantom = RuleObservations { rule: down.clone(), series: Some(vec![stale.clone()]) };
        let first = input(at(0), vec![phantom], vec![target.clone()], Vec::new());
        let cycle1 = plan_cycle(first, &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        for series in [vec![stale.clone(), fresh.clone()], vec![fresh.clone(), stale.clone()]] {
            let obs = RuleObservations { rule: down.clone(), series: Some(series) };
            let next = input(at(30), vec![obs], vec![target.clone()], stored.clone());
            let cycle = plan_cycle(next, &mut baselines);
            assert_eq!(cycle.alerts.len(), 1, "one identity per device and rule");
            assert_eq!(cycle.alerts[0].fingerprint, cycle1.alerts[0].fingerprint);
            assert_eq!(cycle.alerts[0].state.phase, Phase::Resolved, "the device is up");
            assert_eq!(cycle.alerts[0].value, Some(20.0));
            assert!(!cycle.alerts[0].labels.contains_key("tag_port"), "labels of the live series");
        }

        // Sans alerte préalable, la variante figée ne déclenche rien.
        let obs = RuleObservations { rule: down, series: Some(vec![stale, fresh]) };
        let cycle = plan_cycle(input(at(30), vec![obs], vec![target], Vec::new()), &mut baselines);
        assert_eq!(cycle.alerts[0].state.phase, Phase::Ok);
        assert!(cycle.groups.is_empty());
    }

    /// Une série dont un `tag_*` contredit la fiche actuelle (tag retiré ou
    /// changé) est une variante d'avant la retouche : pour toute règle, la série
    /// conforme l'emporte et l'alerte figée se résout.
    #[test]
    fn une_serie_aux_tags_perimes_cede_la_place_a_la_serie_courante() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let mut target = node(1, None);
        target.tags.insert("salle".to_string(), "cave".to_string());

        let mut stale = point(1, 99.0);
        stale.labels.insert("tag_salle".to_string(), "grenier".to_string());
        let mut live = point(1, 20.0);
        live.labels.insert("tag_salle".to_string(), "cave".to_string());

        let before = RuleObservations { rule: cpu.clone(), series: Some(vec![stale.clone()]) };
        let first = input(at(0), vec![before], vec![target.clone()], Vec::new());
        let cycle1 = plan_cycle(first, &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        for series in [vec![stale.clone(), live.clone()], vec![live.clone(), stale.clone()]] {
            let obs = RuleObservations { rule: cpu.clone(), series: Some(series) };
            let next = input(at(30), vec![obs], vec![target.clone()], stored.clone());
            let cycle = plan_cycle(next, &mut baselines);
            assert_eq!(cycle.alerts.len(), 1);
            assert_eq!(cycle.alerts[0].state.phase, Phase::Resolved);
            assert_eq!(cycle.alerts[0].labels.get("tag_salle").map(String::as_str), Some("cave"));
        }
    }

    /// Une étiquette renommée par un collecteur (`host` → `proxy_host` pour
    /// npm) change l'identité de la série : l'alerte stockée sous l'ancien jeu
    /// d'étiquettes ne revoit plus sa série et doit se résoudre, au lieu de
    /// rester `firing` à côté de la nouvelle.
    #[test]
    fn une_alerte_sous_un_jeu_d_etiquettes_perime_se_resout() {
        let offline = rule("npm_host_offline", RuleKind::Threshold, 0.0, 0);
        let mut baselines = BaselineStore::default();

        let mut old = point(1, 1.0);
        old.labels.insert("exported_host".to_string(), "app.test".to_string());
        let before = RuleObservations { rule: offline.clone(), series: Some(vec![old]) };
        let first = input(at(0), vec![before], vec![node(1, None)], Vec::new());
        let cycle1 = plan_cycle(first, &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));

        // Le proxy est revenu ; la série porte désormais `proxy_host`.
        let mut new = point(1, 0.0);
        new.labels.insert("proxy_host".to_string(), "app.test".to_string());
        let after = RuleObservations { rule: offline, series: Some(vec![new]) };
        let next = input(at(30), vec![after], vec![node(1, None)], stored);
        let cycle2 = plan_cycle(next, &mut baselines);
        let old_alert = cycle2
            .alerts
            .iter()
            .find(|a| a.fingerprint == cycle1.alerts[0].fingerprint)
            .expect("the old instance is still reported once");
        assert_eq!(old_alert.state.phase, Phase::Resolved);
        assert!(
            cycle2.alerts.iter().all(|a| a.state.phase != Phase::Firing),
            "nothing stays firing once the proxy is back"
        );
        assert_eq!(cycle2.groups.len(), 1, "the resolution is announced");
    }

    #[test]
    fn une_alerte_stockee_sous_l_ancienne_empreinte_est_reprise_sans_renotifier() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let obs = || RuleObservations { rule: cpu.clone(), series: Some(vec![point(1, 99.0)]) };

        let cycle1 =
            plan_cycle(input(at(0), vec![obs()], vec![node(1, None)], Vec::new()), &mut baselines);
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));
        // L'état date d'une version qui hachait la clé de série complète.
        stored[0].fingerprint =
            model::fingerprint("cpu_high", &model::series_key(&stored[0].labels));
        assert_ne!(stored[0].fingerprint, cycle1.alerts[0].fingerprint);

        let cycle2 =
            plan_cycle(input(at(30), vec![obs()], vec![node(1, None)], stored), &mut baselines);
        assert_eq!(cycle2.alerts.len(), 1, "the old row is neither resolved nor kept");
        assert_eq!(cycle2.alerts[0].fingerprint, cycle1.alerts[0].fingerprint);
        assert_eq!(cycle2.alerts[0].state.phase, Phase::Firing);
        assert_eq!(cycle2.alerts[0].state.notify_count, 1, "the state carries over");
        assert!(cycle2.groups.is_empty(), "already notified: nothing to send");
        assert!(cycle2.history.is_empty());
    }

    #[test]
    fn les_alertes_d_un_meme_hote_sont_regroupees_en_un_message() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let disque = rule("disk_almost_full", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![
                    RuleObservations { rule: cpu, series: Some(vec![point(1, 99.0)]) },
                    RuleObservations { rule: disque, series: Some(vec![point(1, 95.0)]) },
                ],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(outcome.groups.len(), 1);
        assert_eq!(outcome.groups[0].items.len(), 2);
    }

    #[test]
    fn une_serie_resolue_par_une_etiquette_instance_avec_port() {
        let cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let mut p = point(1, 99.0);
        p.labels.remove("target");
        p.labels.remove("host");
        p.labels.insert("instance".to_string(), "10.0.0.1:161".to_string());

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations { rule: cpu, series: Some(vec![p]) }],
                vec![node(1, None)],
                Vec::new(),
            ),
            &mut baselines,
        );
        assert_eq!(outcome.alerts[0].target_id, Some(1));
    }

    #[test]
    fn l_historique_conserve_la_raison_du_mutisme() {
        let targets = vec![node(1, None), node(2, Some(1))];
        let host_down = rule(model::RULE_HOST_DOWN, RuleKind::Threshold, 180.0, 0);
        let mut baselines = BaselineStore::default();

        let outcome = plan_cycle(
            input(
                at(0),
                vec![RuleObservations {
                    rule: host_down,
                    series: Some(vec![point(1, 600.0), point(2, 600.0)]),
                }],
                targets,
                Vec::new(),
            ),
            &mut baselines,
        );
        let supprimee = outcome
            .history
            .iter()
            .find(|entry| entry.target_id == Some(2))
            .expect("logged transition");
        assert_eq!(supprimee.reason, "suppressed: device 1 down");
    }

    #[test]
    fn l_hysteresis_garde_l_alerte_entre_le_seuil_et_le_seuil_de_retour() {
        let mut cpu = rule("cpu_high", RuleKind::Threshold, 90.0, 0);
        cpu.clear_threshold = Some(80.0);
        let mut baselines = BaselineStore::default();

        let obs = |value: f64| RuleObservations {
            rule: cpu.clone(),
            series: Some(vec![point(1, value)]),
        };

        let cycle1 = plan_cycle(
            input(at(0), vec![obs(95.0)], vec![node(1, None)], Vec::new()),
            &mut baselines,
        );
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);

        // 85 % : sous le seuil de déclenchement, au-dessus du seuil de retour →
        // l'alerte tient, aucune résolution.
        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));
        let cycle2 =
            plan_cycle(input(at(30), vec![obs(85.0)], vec![node(1, None)], stored), &mut baselines);
        assert_eq!(cycle2.alerts[0].state.phase, Phase::Firing, "hovering: still firing");
        assert!(cycle2.groups.is_empty());

        // 79 % : sous le seuil de retour → résolution.
        let stored = to_stored(&cycle2);
        let cycle3 =
            plan_cycle(input(at(60), vec![obs(79.0)], vec![node(1, None)], stored), &mut baselines);
        assert_eq!(cycle3.alerts[0].state.phase, Phase::Resolved);
        assert_eq!(cycle3.groups[0].items[0].reason, NotifyReason::Resolved);

        // 85 % après résolution : la condition n'est pas active, pas de redéclenchement.
        let stored = to_stored(&cycle3);
        let cycle4 =
            plan_cycle(input(at(90), vec![obs(85.0)], vec![node(1, None)], stored), &mut baselines);
        assert_eq!(cycle4.alerts[0].state.phase, Phase::Ok);
    }

    #[test]
    fn une_surcharge_par_equipement_change_le_seuil_cite_dans_le_message() {
        let disk = rule("disk", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let mut cycle_input = input(
            at(0),
            vec![RuleObservations {
                rule: disk.clone(),
                series: Some(vec![point(1, 93.0), point(2, 93.0)]),
            }],
            vec![node(1, None), node(2, None)],
            Vec::new(),
        );
        cycle_input.overrides = vec![RuleOverride {
            rule_uid: "disk".to_string(),
            target_id: 2,
            threshold: Some(97.0),
            clear_threshold: None,
            enabled: None,
        }];
        let outcome = plan_cycle(cycle_input, &mut baselines);

        let device1 = outcome.alerts.iter().find(|a| a.target_id == Some(1)).unwrap();
        let device2 = outcome.alerts.iter().find(|a| a.target_id == Some(2)).unwrap();
        assert_eq!(device1.state.phase, Phase::Firing);
        assert_eq!(device1.threshold, 90.0);
        assert_eq!(device2.state.phase, Phase::Ok, "97 % override: 93 % is fine");
        assert_eq!(device2.threshold, 97.0, "the override is what the message cites");
    }

    #[test]
    fn une_surcharge_desactivee_resout_l_alerte_en_cours() {
        let disk = rule("disk", RuleKind::Threshold, 90.0, 0);
        let mut baselines = BaselineStore::default();
        let obs = || RuleObservations { rule: disk.clone(), series: Some(vec![point(1, 95.0)]) };

        let cycle1 =
            plan_cycle(input(at(0), vec![obs()], vec![node(1, None)], Vec::new()), &mut baselines);
        assert_eq!(cycle1.alerts[0].state.phase, Phase::Firing);

        let mut stored = to_stored(&cycle1);
        mark_notified(&mut stored, &cycle1, at(0));
        let mut cycle_input = input(at(30), vec![obs()], vec![node(1, None)], stored);
        cycle_input.overrides = vec![RuleOverride {
            rule_uid: "disk".to_string(),
            target_id: 1,
            threshold: None,
            clear_threshold: None,
            enabled: Some(false),
        }];
        let cycle2 = plan_cycle(cycle_input, &mut baselines);
        assert_eq!(cycle2.alerts[0].state.phase, Phase::Resolved, "the series is ignored");
    }

    /// Onduleur sur batterie (cause) et sonde HTTP en échec (symptôme) sur le
    /// même équipement, à cinq minutes près.
    fn ups_and_http() -> (Rule, Rule, Correlations) {
        let ups = rule("ups_on_battery", RuleKind::Threshold, 0.5, 0);
        let http = rule("http_down", RuleKind::Threshold, 0.5, 0);
        let by_rule = |uid: &str| crate::alerting::matcher::ChannelMatcher {
            include: vec![crate::alerting::matcher::Condition::Rule { value: uid.to_string() }],
            exclude: Vec::new(),
        };
        let correlations = Correlations {
            rules: vec![correlate::CorrelationRule {
                id: 4,
                name: "Power cut".to_string(),
                enabled: true,
                cause: by_rule("ups_on_battery"),
                symptom: by_rule("http_down"),
                scope: correlate::CorrelationScope::Device,
                window_secs: 300,
                hold_secs: 0,
            }],
            clients: HashMap::new(),
        };
        (ups, http, correlations)
    }

    #[test]
    fn un_symptome_correle_se_tait_derriere_sa_cause_puis_parle_quand_elle_se_resout() {
        let (ups, http, correlations) = ups_and_http();
        let mut baselines = BaselineStore::default();
        let mut stored: Vec<StoredAlert> = Vec::new();
        let mut run = |now: i64, ups_on: bool, http_on: bool, stored: &mut Vec<StoredAlert>| {
            let series = |on: bool| Some(if on { vec![point(1, 1.0)] } else { Vec::new() });
            let mut cycle = input(
                at(now),
                vec![
                    RuleObservations { rule: ups.clone(), series: series(ups_on) },
                    RuleObservations { rule: http.clone(), series: series(http_on) },
                ],
                vec![node(1, None)],
                stored.clone(),
            );
            cycle.correlations = correlations.clone();
            let outcome = plan_cycle(cycle, &mut baselines);
            *stored = to_stored(&outcome);
            mark_notified(stored, &outcome, at(now));
            outcome
        };
        let alert = |outcome: &CycleOutcome, uid: &str| {
            outcome.alerts.iter().find(|a| a.rule_uid == uid).cloned().expect("alert")
        };

        // L'onduleur bascule : il parle.
        let first = run(0, true, false, &mut stored);
        assert_eq!(first.groups.len(), 1);
        let cause = alert(&first, "ups_on_battery").fingerprint;

        // La sonde HTTP tombe deux minutes après : un seul incident.
        let second = run(120, true, true, &mut stored);
        let symptom = alert(&second, "http_down");
        assert_eq!(symptom.state.phase, Phase::Firing, "the engine still tracks it");
        assert_eq!(symptom.effective_phase(), EffectivePhase::Suppressed);
        assert_eq!(symptom.state.suppressed_by, Some(1));
        assert_eq!(symptom.state.correlated_to.as_deref(), Some(cause.as_str()));
        assert_eq!(symptom.state.correlation_id, Some(4));
        assert!(second.groups.is_empty(), "the symptom is not announced");
        let entry = second.history.iter().find(|h| h.rule_uid == "http_down").expect("entry");
        assert!(entry.reason.starts_with("correlated: symptom of"), "{}", entry.reason);
        // La cause, elle, n'est le symptôme de personne.
        let root = alert(&second, "ups_on_battery");
        assert!(!root.state.suppressed && root.state.correlated_to.is_none());

        // Même jeu d'alertes, même incident : rien ne bouge au cycle suivant.
        let third = run(180, true, true, &mut stored);
        assert_eq!(alert(&third, "http_down").state.correlated_to.as_deref(), Some(cause.as_str()));
        assert!(third.groups.is_empty());

        // Le courant revient mais le site reste muet : ce n'était pas qu'un
        // symptôme, il est annoncé comme une alerte neuve.
        let fourth = run(240, false, true, &mut stored);
        let released = alert(&fourth, "http_down");
        assert!(!released.state.suppressed && released.state.correlated_to.is_none());
        let reasons: Vec<(String, NotifyReason)> = fourth
            .groups
            .iter()
            .flat_map(|g| g.items.iter().map(|i| (i.rule_uid.clone(), i.reason)))
            .collect();
        assert!(reasons.contains(&("http_down".to_string(), NotifyReason::Firing)), "{reasons:?}");
        assert!(reasons.contains(&("ups_on_battery".to_string(), NotifyReason::Resolved)));
    }

    #[test]
    fn un_symptome_hors_fenetre_ou_sans_regle_notifie_normalement() {
        let (ups, http, correlations) = ups_and_http();
        let observe = |rule: &Rule| RuleObservations {
            rule: rule.clone(),
            series: Some(vec![point(1, 1.0)]),
        };
        let started = |uid: &str, since: i64| StoredAlert {
            fingerprint: format!("{uid}@1"),
            rule_uid: uid.to_string(),
            target_id: Some(1),
            series_key: model::series_key(&point(1, 1.0).labels),
            labels: point(1, 1.0).labels,
            state: AlertState {
                phase: Phase::Firing,
                condition_since: Some(at(since)),
                firing_since: Some(at(since)),
                last_notified_at: Some(at(since)),
                notify_count: 1,
                ..AlertState::default()
            },
        };

        // L'onduleur est sur batterie depuis une heure : la panne HTTP qui
        // arrive maintenant n'a rien à voir.
        let mut late = input(
            at(3_600),
            vec![observe(&ups), observe(&http)],
            vec![node(1, None)],
            vec![started("ups_on_battery", 0)],
        );
        late.correlations = correlations;
        let outcome = plan_cycle(late, &mut BaselineStore::default());
        let symptom = outcome.alerts.iter().find(|a| a.rule_uid == "http_down").expect("alert");
        assert!(!symptom.state.suppressed);
        assert_eq!(outcome.groups.len(), 1);

        // Sans règle de corrélation, rien ne change par rapport à avant.
        let plain =
            input(at(60), vec![observe(&ups), observe(&http)], vec![node(1, None)], Vec::new());
        let outcome = plan_cycle(plain, &mut BaselineStore::default());
        assert!(outcome.alerts.iter().all(|a| !a.state.suppressed));
        assert_eq!(outcome.groups[0].items.len(), 2);
    }

    /// Les deux alertes de [`ups_and_http`] sur `targets` au fil des cycles,
    /// avec une retenue de `hold_secs` sur les symptômes.
    struct HeldRun {
        ups: Rule,
        http: Rule,
        correlations: Correlations,
        baselines: BaselineStore,
        stored: Vec<StoredAlert>,
    }

    impl HeldRun {
        fn new(hold_secs: u32) -> Self {
            let (ups, http, mut correlations) = ups_and_http();
            correlations.rules[0].hold_secs = hold_secs;
            Self {
                ups,
                http,
                correlations,
                baselines: BaselineStore::default(),
                stored: Vec::new(),
            }
        }

        fn run(&mut self, now: i64, ups_on: bool, http_on: bool) -> CycleOutcome {
            let series = |on: bool| Some(if on { vec![point(1, 1.0)] } else { Vec::new() });
            let mut cycle = input(
                at(now),
                vec![
                    RuleObservations { rule: self.ups.clone(), series: series(ups_on) },
                    RuleObservations { rule: self.http.clone(), series: series(http_on) },
                ],
                vec![node(1, None)],
                self.stored.clone(),
            );
            cycle.correlations = self.correlations.clone();
            let outcome = plan_cycle(cycle, &mut self.baselines);
            self.stored = to_stored(&outcome);
            mark_notified(&mut self.stored, &outcome, at(now));
            outcome
        }
    }

    fn announced(outcome: &CycleOutcome) -> Vec<(String, NotifyReason)> {
        outcome
            .groups
            .iter()
            .flat_map(|g| g.items.iter().map(|i| (i.rule_uid.clone(), i.reason)))
            .collect()
    }

    fn alert_of(outcome: &CycleOutcome, uid: &str) -> AlertOutcome {
        outcome.alerts.iter().find(|a| a.rule_uid == uid).cloned().expect("alert")
    }

    #[test]
    fn un_symptome_retenu_se_tait_si_sa_cause_arrive_pendant_la_retenue() {
        let mut run = HeldRun::new(180);

        // La sonde HTTP tombe la première : retenue, rien n'est annoncé.
        let first = run.run(0, false, true);
        let held = alert_of(&first, "http_down");
        assert_eq!(held.state.phase, Phase::Firing, "the engine still tracks it");
        assert_eq!(held.effective_phase(), EffectivePhase::Suppressed);
        assert_eq!(held.state.correlation_id, Some(4));
        assert_eq!((held.state.correlated_to.as_deref(), held.state.suppressed_by), (None, None));
        assert!(first.groups.is_empty(), "held: not announced yet");
        let entry = first.history.iter().find(|h| h.rule_uid == "http_down").expect("entry");
        assert!(entry.reason.contains("waiting for its cause"), "{}", entry.reason);

        // L'onduleur bascule une minute plus tard : il parle seul, et la
        // sonde devient son symptôme.
        let second = run.run(60, true, true);
        assert_eq!(announced(&second), vec![("ups_on_battery".to_string(), NotifyReason::Firing)]);
        let cause = alert_of(&second, "ups_on_battery").fingerprint;
        let symptom = alert_of(&second, "http_down");
        assert_eq!(symptom.state.correlated_to.as_deref(), Some(cause.as_str()));

        // La retenue est écoulée depuis longtemps : le symptôme reste muet tant
        // que sa cause dure.
        for now in [240, 600, 900] {
            let later = run.run(now, true, true);
            assert!(later.groups.is_empty(), "t={now}: {:?}", announced(&later));
            assert!(alert_of(&later, "http_down").state.correlated_to.is_some());
        }
    }

    #[test]
    fn un_symptome_retenu_sans_cause_notifie_a_la_fin_de_la_retenue() {
        let mut run = HeldRun::new(180);
        assert!(run.run(0, false, true).groups.is_empty());
        let waiting = run.run(120, false, true);
        assert!(waiting.groups.is_empty());
        assert!(alert_of(&waiting, "http_down").state.suppressed);

        // Trois minutes sans cause : c'est une panne à part entière.
        let late = run.run(180, false, true);
        let symptom = alert_of(&late, "http_down");
        assert!(!symptom.state.suppressed && symptom.state.correlation_id.is_none());
        assert_eq!(announced(&late), vec![("http_down".to_string(), NotifyReason::Firing)]);
        assert!(late.history.is_empty(), "no transition, just the late announcement");

        // Annoncée, elle n'est plus jamais retenue : une cause tardive la
        // rattache comme avant, sans la faire annoncer deux fois.
        let after = run.run(240, true, true);
        assert_eq!(announced(&after), vec![("ups_on_battery".to_string(), NotifyReason::Firing)]);
        assert!(run.run(300, true, true).groups.is_empty());
    }

    #[test]
    fn la_retenue_ne_retarde_jamais_une_alerte_hors_de_la_regle() {
        // Sans retenue (0, par défaut) : le symptôme parle aussitôt.
        let mut plain = HeldRun::new(0);
        let first = plain.run(0, false, true);
        assert_eq!(announced(&first), vec![("http_down".to_string(), NotifyReason::Firing)]);

        // Avec retenue, la cause n'est jamais retenue, et une alerte qu'aucune
        // règle ne désigne comme symptôme non plus.
        let mut held = HeldRun::new(300);
        let first = held.run(0, true, false);
        assert_eq!(announced(&first), vec![("ups_on_battery".to_string(), NotifyReason::Firing)]);

        let disk = rule("disk_full", RuleKind::Threshold, 0.5, 0);
        let mut cycle = input(
            at(0),
            vec![RuleObservations { rule: disk, series: Some(vec![point(1, 1.0)]) }],
            vec![node(1, None)],
            Vec::new(),
        );
        cycle.correlations = held.correlations.clone();
        let outcome = plan_cycle(cycle, &mut BaselineStore::default());
        assert!(outcome.alerts.iter().all(|a| !a.state.suppressed));
        assert_eq!(announced(&outcome), vec![("disk_full".to_string(), NotifyReason::Firing)]);

        // Une règle désactivée ne retient rien.
        let mut off = HeldRun::new(300);
        off.correlations.rules[0].enabled = false;
        let first = off.run(0, false, true);
        assert_eq!(announced(&first), vec![("http_down".to_string(), NotifyReason::Firing)]);
    }
}
