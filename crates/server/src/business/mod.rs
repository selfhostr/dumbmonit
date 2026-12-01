//! Services métier : l'état d'un service rendu aux utilisateurs (« Mail »,
//! « Facturation ») déduit de celui des moniteurs qui le portent.
//!
//! Un service métier a N **composants** : des moniteurs, ou d'autres services
//! métier (l'arbre est sans cycle et limité à [`MAX_DEPTH`] niveaux). Sa
//! **règle d'agrégation** dit comment l'état des composants devient le sien :
//!
//! * `all` : tous les composants doivent répondre ; un seul en panne met le
//!   service en panne, un avertissement n'y change rien ;
//! * `at_least` : au moins `min_ok` composants sains (une grappe, deux nœuds
//!   sur trois) ; sous le seuil le service est en panne, au-dessus mais avec
//!   des composants en défaut il est dégradé (la redondance est entamée) ;
//! * `worst` : le pire état des composants, avertissements compris.
//!
//! Chaque service est aussi une cible (`targets`, type [`KIND`]). Le
//! planificateur la « sonde » par [`engine::probe`] : l'état est recalculé,
//! écrit comme n'importe quelle sonde de disponibilité (`probe_success`, 1 pour
//! un service sain ou dégradé, 0 pour un service en panne) et son historique
//! gardé en base. C'est ce qui rend les SLO, les rapports SLA et les pages de
//! statut utilisables sans rien changer : le type est rangé parmi les sondes
//! (`web::status_pages::PROBE_KINDS`).
//!
//! L'alerte propre au service est la règle livrée `service_down`, qui lit cette
//! même série ; la couper pour le service (`alert = false`) pose la surcharge
//! `enabled: false` de la règle sur sa cible.
//!
//! Le calcul de ce fichier est pur : [`store`] lit la base, [`engine`] relie
//! les deux.

pub mod engine;
pub mod store;

use std::collections::{HashMap, HashSet};

use dumbmonit_proto::{MetricKind, Sample};
use serde::{Deserialize, Serialize};

use crate::db::targets::{SERVICE_DOWN_PREFIX, error_means_down, error_means_service_down};

/// Type de cible d'un service métier, tel qu'enregistré dans `targets.kind`.
pub const KIND: &str = "business";
/// Nombre maximal de services métier d'une instance.
pub const MAX_SERVICES: i64 = 200;
/// Nombre maximal de composants directs d'un service.
pub const MAX_COMPONENTS: usize = 100;
/// Profondeur maximale de l'arbre (services dans des services).
pub const MAX_DEPTH: usize = 8;
/// Longueurs maximales du nom, du dossier et de la description.
pub const MAX_NAME_LEN: usize = 80;
pub const MAX_GROUP_LEN: usize = 80;
pub const MAX_DESCRIPTION_LEN: usize = 500;
/// Période de calcul de l'état, en secondes.
pub const INTERVAL_SECS: u64 = 30;
/// Changements d'état gardés par service.
pub const HISTORY_KEPT: i64 = 200;
/// Étiquette `probe` des séries d'un service métier.
pub const PROBE_LABEL: &str = "business";

// --------------------------------------------------------------------------
// Vocabulaire
// --------------------------------------------------------------------------

/// Règle d'agrégation des composants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregation {
    #[default]
    All,
    AtLeast,
    Worst,
}

impl Aggregation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::AtLeast => "at_least",
            Self::Worst => "worst",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "all" => Some(Self::All),
            "at_least" => Some(Self::AtLeast),
            "worst" => Some(Self::Worst),
            _ => None,
        }
    }
}

/// État d'un composant ou d'un service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ok,
    /// Dégradé : répond, mais une alerte est en cours ou la redondance est entamée.
    Warning,
    Down,
    /// Pas assez d'information : jamais sondé, erreur de configuration, aucun
    /// composant évaluable.
    Unknown,
    /// Surveillance en pause : le composant sort du calcul.
    Paused,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Down => "down",
            Self::Unknown => "unknown",
            Self::Paused => "paused",
        }
    }

    /// Un état inconnu de cette version redevient `unknown`.
    pub fn parse(raw: &str) -> Self {
        match raw {
            "ok" => Self::Ok,
            "warning" => Self::Warning,
            "down" => Self::Down,
            "paused" => Self::Paused,
            _ => Self::Unknown,
        }
    }

    /// Entre dans le calcul de l'état du parent.
    fn counts(self) -> bool {
        matches!(self, Self::Ok | Self::Warning | Self::Down)
    }
}

// --------------------------------------------------------------------------
// Saisie
// --------------------------------------------------------------------------

/// Un service métier soumis, avant validation.
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceInput {
    pub name: String,
    pub description: String,
    /// Dossier de la cible, affiché sur `/targets` ; vide : aucun.
    pub group: String,
    pub aggregation: Aggregation,
    /// Composants sains exigés par `at_least` ; ignoré sinon (ramené à 1).
    pub min_ok: u32,
    /// Alerte « Service down » quand le service tombe.
    pub alert: bool,
    /// Cibles qui composent le service, dans l'ordre d'affichage.
    pub components: Vec<i64>,
}

impl ServiceInput {
    /// Normalise et vérifie ; le message d'erreur est destiné à l'interface.
    pub fn validate(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty()
            || self.name.chars().count() > MAX_NAME_LEN
            || self.name.chars().any(char::is_control)
        {
            return Err(format!(
                "The name must be 1 to {MAX_NAME_LEN} characters, without control characters."
            ));
        }
        self.description = self.description.trim().to_string();
        if self.description.chars().count() > MAX_DESCRIPTION_LEN {
            return Err(format!("The description is limited to {MAX_DESCRIPTION_LEN} characters."));
        }
        self.group = self.group.trim().to_string();
        if self.group.chars().count() > MAX_GROUP_LEN || self.group.chars().any(char::is_control) {
            return Err(format!(
                "The folder must be at most {MAX_GROUP_LEN} characters, without control \
                 characters."
            ));
        }
        let mut seen = HashSet::new();
        self.components.retain(|id| seen.insert(*id));
        if self.components.is_empty() {
            return Err("A business service needs at least one component.".to_string());
        }
        if self.components.len() > MAX_COMPONENTS {
            return Err(format!("A business service has at most {MAX_COMPONENTS} components."));
        }
        match self.aggregation {
            Aggregation::AtLeast => {
                if self.min_ok == 0 || self.min_ok as usize > self.components.len() {
                    return Err(format!(
                        "\"At least\" needs a number between 1 and the {} components.",
                        self.components.len()
                    ));
                }
            }
            _ => self.min_ok = 1,
        }
        Ok(self)
    }
}

// --------------------------------------------------------------------------
// Données du calcul
// --------------------------------------------------------------------------

/// Ce qu'il faut savoir d'une cible pour juger de son état.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetInfo {
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    /// Sondée au moins une fois.
    pub probed: bool,
    /// Dernier verdict de sonde négatif (`targets.last_error`).
    pub error: Option<String>,
}

/// Un service métier tel que le calcul le voit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDef {
    pub aggregation: Aggregation,
    pub min_ok: u32,
    pub components: Vec<i64>,
}

/// Une alerte en cours sur une cible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertInfo {
    pub name: String,
    /// Dit « cette cible est indisponible » (`host_down`, `service_down`) plutôt
    /// qu'un simple avertissement.
    pub down: bool,
}

/// Tout ce que le calcul lit, en un seul instantané : un service et ses
/// composants se jugent sur le même état de la base.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub targets: HashMap<i64, TargetInfo>,
    /// Services métier, par identifiant de leur cible.
    pub services: HashMap<i64, ServiceDef>,
    pub alerts: HashMap<i64, Vec<AlertInfo>>,
}

/// Un nœud de l'arbre d'état : un moniteur (feuille) ou un service.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    pub target_id: i64,
    pub name: String,
    pub kind: String,
    pub state: State,
    /// Pourquoi le nœud n'est pas sain ; `None` quand tout va bien.
    pub reason: Option<String>,
    /// Règle et seuil, pour un service ; `None` pour un moniteur.
    pub aggregation: Option<Aggregation>,
    pub min_ok: Option<u32>,
    pub children: Vec<Node>,
}

impl Node {
    fn plain(target_id: i64, info: Option<&TargetInfo>, state: State, reason: &str) -> Self {
        Self {
            target_id,
            name: info.map_or_else(|| format!("#{target_id}"), |i| i.name.clone()),
            kind: info.map(|i| i.kind.clone()).unwrap_or_default(),
            state,
            reason: Some(reason.to_string()),
            aggregation: None,
            min_ok: None,
            children: Vec::new(),
        }
    }

    /// Composants directs évalués, et parmi eux ceux qui sont sains.
    pub fn health(&self) -> (usize, usize) {
        let counted = self.children.iter().filter(|c| c.state.counts());
        let total = counted.clone().count();
        let healthy = counted.filter(|c| c.state != State::Down).count();
        (total, healthy)
    }
}

// --------------------------------------------------------------------------
// Calcul
// --------------------------------------------------------------------------

/// Arbre d'état du service dont la cible est `root`.
pub fn evaluate(snapshot: &Snapshot, root: i64) -> Node {
    node(snapshot, root, &mut Vec::new())
}

fn node(snapshot: &Snapshot, id: i64, path: &mut Vec<i64>) -> Node {
    let Some(info) = snapshot.targets.get(&id) else {
        return Node::plain(id, None, State::Unknown, "This monitor no longer exists.");
    };
    let Some(def) = snapshot.services.get(&id) else {
        let alerts = snapshot.alerts.get(&id).map_or(&[][..], Vec::as_slice);
        let (state, reason) = leaf(info, alerts);
        return Node {
            target_id: id,
            name: info.name.clone(),
            kind: info.kind.clone(),
            state,
            reason,
            aggregation: None,
            min_ok: None,
            children: Vec::new(),
        };
    };
    if !info.enabled {
        return Node::plain(id, Some(info), State::Paused, "Monitoring is paused.");
    }
    if path.contains(&id) || path.len() >= MAX_DEPTH {
        return Node::plain(
            id,
            Some(info),
            State::Unknown,
            "The service tree is too deep or loops back on itself.",
        );
    }
    path.push(id);
    let children: Vec<Node> = def.components.iter().map(|c| node(snapshot, *c, path)).collect();
    path.pop();
    let (state, reason) = aggregate(def.aggregation, def.min_ok, &children);
    Node {
        target_id: id,
        name: info.name.clone(),
        kind: info.kind.clone(),
        state,
        reason,
        aggregation: Some(def.aggregation),
        min_ok: Some(def.min_ok),
        children,
    }
}

/// État d'un moniteur ordinaire.
fn leaf(info: &TargetInfo, alerts: &[AlertInfo]) -> (State, Option<String>) {
    if !info.enabled {
        return (State::Paused, Some("Monitoring is paused.".to_string()));
    }
    if let Some(error) = &info.error
        && (error_means_down(error) || error_means_service_down(error))
    {
        return (State::Down, Some(error.clone()));
    }
    if let Some(alert) = alerts.iter().find(|a| a.down) {
        return (State::Down, Some(format!("Alert: {}.", alert.name)));
    }
    if let Some(error) = &info.error {
        // Erreur de configuration : on ne sait pas, on ne prétend pas que c'est une panne.
        return (State::Unknown, Some(error.clone()));
    }
    if !info.probed {
        return (State::Unknown, Some("Not checked yet.".to_string()));
    }
    if let Some(alert) = alerts.first() {
        return (State::Warning, Some(format!("Alert: {}.", alert.name)));
    }
    (State::Ok, None)
}

/// Noms des premiers composants dans l'état `wanted`, pour une phrase de cause.
fn names(children: &[&Node], wanted: State) -> String {
    let all: Vec<&str> =
        children.iter().filter(|c| c.state == wanted).map(|c| c.name.as_str()).collect();
    let mut out = all.iter().take(3).copied().collect::<Vec<_>>().join(", ");
    if all.len() > 3 {
        out.push_str(", …");
    }
    out
}

fn aggregate(aggregation: Aggregation, min_ok: u32, children: &[Node]) -> (State, Option<String>) {
    let counted: Vec<&Node> = children.iter().filter(|c| c.state.counts()).collect();
    if counted.is_empty() {
        let reason = if children.is_empty() {
            "The service has no component."
        } else {
            "No component can be evaluated yet."
        };
        return (State::Unknown, Some(reason.to_string()));
    }
    let total = counted.len();
    let down = counted.iter().filter(|c| c.state == State::Down).count();
    let warning = counted.iter().filter(|c| c.state == State::Warning).count();
    let healthy = total - down;
    let down_text = |down: usize| {
        format!("{down} of {total} components down: {}.", names(&counted, State::Down))
    };
    match aggregation {
        Aggregation::All => {
            if down == 0 {
                (State::Ok, None)
            } else {
                (State::Down, Some(down_text(down)))
            }
        }
        Aggregation::Worst => {
            if down > 0 {
                (State::Down, Some(down_text(down)))
            } else if warning > 0 {
                (
                    State::Warning,
                    Some(format!(
                        "{warning} of {total} components degraded: {}.",
                        names(&counted, State::Warning)
                    )),
                )
            } else {
                (State::Ok, None)
            }
        }
        Aggregation::AtLeast => {
            let need = min_ok as usize;
            if healthy < need {
                (
                    State::Down,
                    Some(format!(
                        "Only {healthy} of {total} components are healthy, at least {need} \
                         required. Down: {}.",
                        names(&counted, State::Down)
                    )),
                )
            } else if down > 0 {
                (
                    State::Warning,
                    Some(format!(
                        "{down} of {total} components down, the minimum of {need} still holds: \
                         {}.",
                        names(&counted, State::Down)
                    )),
                )
            } else if warning > 0 {
                (
                    State::Warning,
                    Some(format!(
                        "{warning} of {total} components degraded: {}.",
                        names(&counted, State::Warning)
                    )),
                )
            } else {
                (State::Ok, None)
            }
        }
    }
}

// --------------------------------------------------------------------------
// Arbre sans cycle
// --------------------------------------------------------------------------

/// Vrai si faire de `components` les composants du service `service` créerait
/// une boucle : un des composants (ou l'un de ses descendants) est `service`.
pub fn creates_cycle(
    service: i64,
    components: &[i64],
    services: &HashMap<i64, ServiceDef>,
) -> bool {
    let mut seen = HashSet::new();
    let mut stack: Vec<i64> = components.to_vec();
    while let Some(id) = stack.pop() {
        if id == service {
            return true;
        }
        if !seen.insert(id) {
            continue;
        }
        if let Some(def) = services.get(&id) {
            stack.extend(def.components.iter().copied());
        }
    }
    false
}

/// Niveaux de services sous `id` (0 pour un moniteur), `budget` coupant la
/// descente d'une base déjà abîmée.
fn height(id: i64, services: &HashMap<i64, ServiceDef>, budget: usize) -> usize {
    let Some(def) = services.get(&id) else { return 0 };
    if budget == 0 {
        return usize::MAX / 2;
    }
    1 + def.components.iter().map(|c| height(*c, services, budget - 1)).max().unwrap_or(0)
}

/// Vrai si un service posé sur `components` tiendrait dans [`MAX_DEPTH`] niveaux.
pub fn fits_depth(components: &[i64], services: &HashMap<i64, ServiceDef>) -> bool {
    let below = components.iter().map(|c| height(*c, services, MAX_DEPTH)).max().unwrap_or(0);
    1 + below <= MAX_DEPTH
}

// --------------------------------------------------------------------------
// Ce que le service écrit
// --------------------------------------------------------------------------

/// Les séries d'un service métier pour l'instant `ts_ms`, sans les étiquettes
/// d'identité (posées par l'appelant) ni `up`.
///
/// `probe_success` n'est écrite que pour un état tranché : un service « inconnu »
/// ou en pause ne compte ni comme disponible ni comme en panne dans un SLO.
pub fn samples(node: &Node, ts_ms: i64) -> Vec<Sample> {
    let (total, healthy) = node.health();
    let mut out = Vec::new();
    let mut push = |name: &str, value: f64| {
        out.push(
            Sample::new(name, value, MetricKind::Gauge, ts_ms).with_label("probe", PROBE_LABEL),
        );
    };
    push("business_components_total", total as f64);
    push("business_components_healthy", healthy as f64);
    match node.state {
        State::Ok => {
            push("business_state", 0.0);
            push("probe_success", 1.0);
        }
        State::Warning => {
            push("business_state", 1.0);
            push("probe_success", 1.0);
        }
        State::Down => {
            push("business_state", 2.0);
            push("probe_success", 0.0);
        }
        State::Unknown | State::Paused => {}
    }
    if node.state == State::Down {
        out.push(
            Sample::new("probe_failure_info", 1.0, MetricKind::Gauge, ts_ms)
                .with_label("probe", PROBE_LABEL)
                .with_label("reason", "components"),
        );
    }
    out
}

/// Verdict à garder dans `targets.last_error` : celui d'une panne de service
/// (l'interface et les pages de statut y lisent « en panne »), vide sinon.
pub fn verdict(node: &Node) -> Option<String> {
    if node.state != State::Down {
        return None;
    }
    let cause = node.reason.as_deref().unwrap_or("components are down");
    Some(format!("{SERVICE_DOWN_PREFIX}: {cause}"))
}

#[cfg(test)]
mod tests;
