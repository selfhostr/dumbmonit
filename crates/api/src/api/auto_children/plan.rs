//! Ce qu'une synchronisation ferait, sans rien écrire : l'aperçu montre ce
//! plan tel quel, et la synchronisation l'exécute ([`super::apply`]).
//!
//! Pour chaque enfant retenu par les règles, dans l'ordre (nœuds d'abord, pour
//! que leurs invités sachent sous qui se ranger) :
//!
//! 1. **clé d'origine connue** : l'enfant a déjà son moniteur. Son parent suit
//!    le nœud qui l'héberge (une migration ne change que cela), son nom et son
//!    adresse suivent l'hyperviseur tant que personne ne les a changés à la
//!    main ; un parent changé à la main n'est plus touché ;
//! 2. sinon, **rapprochement** avec les moniteurs existants, du plus sûr au
//!    plus large : adresse matérielle (étiquette `mac` du moniteur), adresse IP
//!    (rapportée par l'hyperviseur, ou trouvée par la MAC dans l'inventaire du
//!    réseau), agent installé dans la machine (son nom d'hôte), puis nom de
//!    machine. Le moniteur trouvé est **lié** (il reçoit le bon parent), jamais
//!    doublé. Plusieurs machines possibles : rien n'est fait ;
//! 3. sinon, **création** d'un moniteur ping, s'il y a une adresse à sonder.
//!
//! Un enfant connu qui n'est plus vu (ou plus retenu par les règles) est
//! d'abord **marqué** — un moniteur créé ici est mis en pause — puis, après le
//! délai réglé, **retiré** : supprimé s'il a été créé ici, seulement délié s'il
//! existait avant. Jamais rien de tout cela quand le parent n'a rien publié :
//! un hyperviseur injoignable ne fait disparaître personne.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use chrono::{DateTime, TimeDelta, Utc};
use dumbmonit_proto::TargetId;
use serde::Serialize;

use super::discover::{Item, ItemKind};
use crate::api::topology::{MACHINE_KINDS, host_key};
use crate::db::auto_children::{Link, Rules};

/// Un moniteur existant, tel que le rapprochement le lit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Existing {
    pub id: TargetId,
    pub name: String,
    pub address: String,
    pub kind: String,
    pub parent_id: Option<TargetId>,
    pub via_agent: Option<TargetId>,
    pub group_name: String,
    pub client: i64,
    /// Géré ailleurs (étiquettes Docker, fichier de configuration) : ni lié
    /// ni modifié ici.
    pub managed: bool,
    pub enabled: bool,
    /// Nom d'hôte que déclare l'agent de la machine.
    pub hostname: Option<String>,
    /// Étiquette `mac` du moniteur, normalisée.
    pub mac: Option<String>,
}

/// Ce que le plan d'un parent consulte.
pub struct Context<'a> {
    pub root: &'a Existing,
    pub rules: &'a Rules,
    pub targets: &'a [Existing],
    pub links: &'a [Link],
    /// Adresses IP connues de chaque adresse matérielle (inventaire du réseau).
    pub neighbours: &'a HashMap<String, Vec<IpAddr>>,
    /// Parents dont la synchronisation est active : un enfant trouvé par l'un
    /// d'eux reste rattaché à celui-là.
    pub active_roots: &'a HashSet<TargetId>,
    /// Faux : le parent n'a rien publié, aucun enfant n'est tenu pour disparu.
    pub observed: bool,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Un moniteur ping sera créé.
    Create,
    /// Un moniteur existant sera lié et rangé sous le bon parent.
    Link,
    /// Déjà lié, rien à changer.
    Keep,
    /// Déjà lié ; parent, nom ou adresse à mettre à jour, ou retour d'un disparu.
    Update,
    /// Rien ne sera fait (voir la raison).
    Skip,
    /// Plus vu : marqué, en pause s'il a été créé ici, retiré après le délai.
    Missing,
    /// Disparu depuis plus que le délai : le moniteur créé ici est supprimé.
    Remove,
    /// Disparu depuis plus que le délai : le moniteur existant est délié.
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Son moniteur a été supprimé à la main : il n'est pas recréé.
    Dismissed,
    /// Arrêté, et les règles ne retiennent que les invités en marche.
    Stopped,
    /// Ni adresse rapportée, ni moniteur existant à lier.
    NoAddress,
    /// Plusieurs moniteurs pourraient être cette machine.
    Ambiguous,
    /// Le moniteur trouvé représente déjà un autre enfant.
    LinkedElsewhere,
    /// Le parent lui-même est cette machine.
    RepresentedByParent,
    /// Le moniteur trouvé est un ancêtre du parent : le lier ferait une boucle.
    WouldLoop,
    /// L'hyperviseur ne le rapporte plus.
    Gone,
    /// Toujours là, mais les règles ne le retiennent plus.
    Excluded,
}

/// Comment un moniteur existant a été reconnu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    Origin,
    Mac,
    Ip,
    Agent,
    Name,
}

/// Une ligne du plan.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub key: String,
    pub kind: ItemKind,
    pub name: String,
    /// Nœud qui héberge l'invité.
    pub node: Option<String>,
    pub action: Action,
    pub reason: Option<Reason>,
    /// Moniteur concerné (lié, à lier, à mettre à jour, à retirer).
    pub target_id: Option<TargetId>,
    pub target_name: Option<String>,
    pub matched_by: Option<MatchedBy>,
    /// Adresse du moniteur à créer, ou nouvelle adresse d'un moniteur créé ici.
    pub address: Option<String>,
    /// Parent voulu : un moniteur existant…
    pub parent_id: Option<TargetId>,
    /// …ou le nœud créé dans la même passe, par sa clé d'origine.
    pub parent_key: Option<String>,
    pub parent_name: Option<String>,
    /// Pour un disparu : date (UTC, sans suffixe) de son retrait.
    pub remove_after: Option<String>,
    /// Pour une mise à jour : `parent`, `name`, `address`, `restore`.
    pub changes: Vec<&'static str>,
    #[serde(skip)]
    pub link_id: Option<i64>,
    /// Le moniteur existait avant d'être lié : jamais supprimé, seulement délié.
    pub adopted: bool,
    /// Le parent d'origine change (l'ancien est supprimé ou désactivé).
    #[serde(skip)]
    pub take_over: bool,
}

impl Step {
    fn new(key: &str, kind: ItemKind, name: &str, node: Option<String>, action: Action) -> Self {
        Self {
            key: key.to_string(),
            kind,
            name: name.to_string(),
            node,
            action,
            reason: None,
            target_id: None,
            target_name: None,
            matched_by: None,
            address: None,
            parent_id: None,
            parent_key: None,
            parent_name: None,
            remove_after: None,
            changes: Vec::new(),
            link_id: None,
            adopted: false,
            take_over: false,
        }
    }

    fn of(item: &Item, action: Action) -> Self {
        Self::new(&item.key, item.kind, &item.name, item.node.clone(), action)
    }

    fn skip(item: &Item, reason: Reason) -> Self {
        Self { reason: Some(reason), ..Self::of(item, Action::Skip) }
    }
}

/// Où ranger un enfant.
#[derive(Debug, Clone, PartialEq)]
enum Parent {
    Target(TargetId),
    /// Le nœud créé dans la même passe.
    Pending(String),
}

/// Ce que le rapprochement a trouvé.
#[derive(Debug, PartialEq)]
enum Found {
    Nothing,
    One(TargetId, MatchedBy),
    /// Le parent lui-même.
    Root,
    Ambiguous,
}

/// Vrai quand l'enfant passe les règles (hors état de marche, qui ne compte
/// que pour un enfant nouveau).
pub fn accepts(rules: &Rules, item: &Item) -> bool {
    let kind = match item.kind {
        ItemKind::Node => rules.nodes,
        ItemKind::Vm => rules.vms,
        ItemKind::Container => rules.containers,
    };
    let name = item.name.to_lowercase();
    let matches = |pattern: &String| glob(&pattern.to_lowercase(), &name);
    let included = rules.include.is_empty() || rules.include.iter().any(matches);
    let excluded = rules.exclude.iter().any(matches);
    let tagged = item.kind == ItemKind::Node
        || rules.tags.is_empty()
        || rules.tags.iter().any(|tag| item.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)));
    kind && included && !excluded && tagged
}

/// Motif `*` (n'importe quoi) et `?` (un caractère), le reste à la lettre.
pub fn glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Adresse matérielle en minuscules, octets séparés par `:` ; `None` pour une
/// valeur qui n'en est pas une.
pub fn normalize_mac(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.trim().split([':', '-']).collect();
    let hex = |part: &&str| part.len() == 2 && part.chars().all(|c| c.is_ascii_hexdigit());
    if parts.len() != 6 || !parts.iter().all(hex) {
        return None;
    }
    let mac = parts.join(":").to_ascii_lowercase();
    (mac != "00:00:00:00:00:00").then_some(mac)
}

/// Rang d'un moniteur pour représenter une machine : l'agent d'abord, puis
/// le ping, puis les autres sondes de machine, puis les services.
fn rank(kind: &str) -> u8 {
    match kind {
        "agent" => 0,
        "ping" => 1,
        k if MACHINE_KINDS.contains(&k) => 2,
        _ => 3,
    }
}

fn is_machine(kind: &str) -> bool {
    rank(kind) < 3
}

/// L'adresse d'un moniteur à créer : une IPv4 privée d'abord, puis toute
/// IPv4, puis IPv6 ; à défaut, celle que l'inventaire du réseau connaît pour
/// sa MAC ; pour un nœud, son nom d'hôte (complété du domaine du parent).
pub fn choose_address(item: &Item, ctx: &Context<'_>) -> Option<String> {
    let mut ips = item.ips.clone();
    if ips.is_empty() {
        for mac in &item.macs {
            for ip in ctx.neighbours.get(mac).into_iter().flatten() {
                if !ips.contains(ip) {
                    ips.push(*ip);
                }
            }
        }
    }
    let score = |ip: &IpAddr| match ip {
        IpAddr::V4(v4) if v4.is_private() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(_) => 2,
    };
    if let Some(ip) = ips.iter().min_by_key(|ip| score(*ip)) {
        return Some(ip.to_string());
    }
    if item.kind == ItemKind::Node { node_host(&item.name, &ctx.root.address) } else { None }
}

/// Le nom sous lequel joindre un nœud : son nom s'il est déjà complet (ou une
/// adresse IP), sinon son nom suivi du domaine de l'adresse du parent.
pub fn node_host(name: &str, root_address: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    if name.parse::<IpAddr>().is_ok() {
        return Some(name);
    }
    let valid = |text: &str| {
        !text.is_empty()
            && text.len() <= 253
            && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    };
    if !valid(name.as_str()) {
        return None;
    }
    if name.contains('.') {
        return Some(name);
    }
    let domain = host_of(root_address)
        .filter(|host| host.parse::<IpAddr>().is_err())
        .and_then(|host| host.split_once('.').map(|(_, domain)| domain.to_string()))
        .filter(|domain| valid(domain.as_str()));
    Some(match domain {
        Some(domain) => format!("{name}.{domain}"),
        None => name,
    })
}

/// L'hôte d'une adresse de moniteur (`https://pve1.lan:8006/` → `pve1.lan`).
fn host_of(address: &str) -> Option<String> {
    let mut s = address.trim().to_lowercase();
    if let Some((_, rest)) = s.split_once("://") {
        s = rest.to_string();
    }
    let s = s.split(['/', '?', '#']).next().unwrap_or_default();
    let s = s.rsplit_once('@').map(|(_, host)| host).unwrap_or(s);
    if s.starts_with('[') {
        return s.trim_start_matches('[').split(']').next().map(str::to_string);
    }
    let host = match s.matches(':').count() {
        1 => s.split(':').next().unwrap_or_default(),
        _ => s,
    };
    (!host.is_empty()).then(|| host.to_string())
}

/// Le parent et ses ancêtres, pour ne jamais fermer une boucle.
fn ancestors(root: TargetId, by_id: &HashMap<TargetId, &Existing>) -> HashSet<TargetId> {
    let mut seen = HashSet::new();
    let mut at = Some(root);
    while let Some(id) = at {
        if !seen.insert(id) {
            break;
        }
        at = by_id.get(&id).and_then(|t| t.parent_id);
    }
    seen
}

/// Vrai quand ranger `child` sous `parent` fermerait une boucle.
fn would_loop(child: TargetId, parent: TargetId, by_id: &HashMap<TargetId, &Existing>) -> bool {
    ancestors(parent, by_id).contains(&child)
}

/// Le plan d'un parent.
pub fn plan(items: &[Item], ctx: &Context<'_>) -> Vec<Step> {
    let by_id: HashMap<TargetId, &Existing> = ctx.targets.iter().map(|t| (t.id, t)).collect();
    let by_key: HashMap<&str, &Link> =
        ctx.links.iter().map(|l| (l.origin_key.as_str(), l)).collect();
    let by_target: HashMap<TargetId, &Link> =
        ctx.links.iter().filter_map(|l| Some((l.target_id?, l))).collect();
    let root_line = ancestors(ctx.root.id, &by_id);
    let name_of = |id: TargetId| by_id.get(&id).map(|t| t.name.clone());

    let accepted: HashSet<&str> =
        items.iter().filter(|i| accepts(ctx.rules, i)).map(|i| i.key.as_str()).collect();
    let mut ordered: Vec<&Item> =
        items.iter().filter(|i| accepted.contains(i.key.as_str())).collect();
    ordered.sort_by_key(|i| (i.kind != ItemKind::Node, i.name.to_lowercase(), i.key.clone()));

    let mut steps: Vec<Step> = Vec::new();
    let mut claimed: HashSet<TargetId> = HashSet::new();
    let mut node_parents: HashMap<String, Parent> = HashMap::new();
    for item in ordered {
        let parent = match (&item.kind, &item.node_key) {
            (ItemKind::Node, _) | (_, None) => Parent::Target(ctx.root.id),
            (_, Some(node)) => {
                node_parents.get(node).cloned().unwrap_or(Parent::Target(ctx.root.id))
            }
        };
        let mut step = match by_key.get(item.key.as_str()) {
            Some(link) => known(item, link, &parent, ctx, &by_id),
            None => {
                let facts = Facts { by_id: &by_id, by_target: &by_target, accepted: &accepted };
                fresh(item, &parent, ctx, &facts, &root_line, &claimed)
            }
        };
        if matches!(step.action, Action::Create | Action::Link | Action::Keep | Action::Update) {
            match &parent {
                Parent::Target(id) => {
                    step.parent_id = Some(*id);
                    step.parent_name = name_of(*id);
                }
                Parent::Pending(key) => {
                    step.parent_key = Some(key.clone());
                    step.parent_name = node_parents_name(&steps, key);
                }
            }
        }
        if item.kind == ItemKind::Node {
            let parent = match (step.action, step.target_id) {
                (Action::Create, _) => Some(Parent::Pending(item.key.clone())),
                (Action::Skip, _) if step.reason == Some(Reason::LinkedElsewhere) => {
                    step.target_id.map(Parent::Target)
                }
                (Action::Link | Action::Keep | Action::Update, Some(id)) => {
                    Some(Parent::Target(id))
                }
                _ => None,
            };
            if let Some(parent) = parent {
                node_parents.insert(item.key.clone(), parent);
            }
        }
        if let Some(id) = step.target_id {
            claimed.insert(id);
            step.target_name = name_of(id);
        }
        steps.push(step);
    }

    if ctx.observed {
        // Une ligne reprise par un nouvel enfant (machine recréée) n'est plus
        // à retirer.
        let reclaimed: HashSet<i64> =
            steps.iter().filter(|s| s.action == Action::Link).filter_map(|s| s.link_id).collect();
        let mine = ctx.links.iter().filter(|l| l.source_id == Some(ctx.root.id));
        let gone = mine.filter(|l| !accepted.contains(l.origin_key.as_str()));
        for link in gone.filter(|l| !reclaimed.contains(&l.id)) {
            let seen = items.iter().any(|i| i.key == link.origin_key);
            let mut step = missing(link, seen, ctx);
            step.target_name = link.target_id.and_then(name_of);
            steps.push(step);
        }
    }
    steps
}

/// Le nom du nœud créé dans la même passe.
fn node_parents_name(steps: &[Step], key: &str) -> Option<String> {
    steps.iter().find(|s| s.key == key).map(|s| s.name.clone())
}

/// Un enfant dont la clé d'origine est connue.
fn known(
    item: &Item,
    link: &Link,
    parent: &Parent,
    ctx: &Context<'_>,
    by_id: &HashMap<TargetId, &Existing>,
) -> Step {
    let Some(target) = link.target_id.and_then(|id| by_id.get(&id)) else {
        return Step { link_id: Some(link.id), ..Step::skip(item, Reason::Dismissed) };
    };
    let mut step = Step {
        target_id: Some(target.id),
        matched_by: Some(MatchedBy::Origin),
        link_id: Some(link.id),
        adopted: link.adopted,
        ..Step::of(item, Action::Keep)
    };
    // Un enfant qu'un autre parent actif a trouvé (deux moniteurs d'un même
    // cluster) reste à celui-là : les deux ne se le disputent pas.
    step.take_over = link.source_id != Some(ctx.root.id)
        && link.source_id.is_none_or(|source| !ctx.active_roots.contains(&source));
    if link.source_id != Some(ctx.root.id) && !step.take_over {
        return step;
    }
    // Un parent changé à la main depuis la dernière synchronisation n'est
    // plus touché. Sans parent noté (lot restauré), le parent actuel compte.
    let manual = link.parent_set.is_some_and(|set| target.parent_id != Some(set));
    if !manual {
        let moves = match parent {
            Parent::Target(id) => {
                target.parent_id != Some(*id)
                    && *id != target.id
                    && !would_loop(target.id, *id, by_id)
            }
            Parent::Pending(_) => true,
        };
        if moves {
            step.changes.push("parent");
        }
    }
    // Nom et adresse d'un moniteur créé ici suivent l'hyperviseur, tant que
    // personne ne les a changés.
    if !link.adopted {
        if target.name == link.external_name && item.name != link.external_name {
            step.changes.push("name");
        }
        let address = choose_address(item, ctx);
        if let Some(address) = address
            && target.kind == "ping"
            && !link.address.is_empty()
            && target.address == link.address
            && address != link.address
        {
            step.address = Some(address);
            step.changes.push("address");
        }
    }
    if link.missing_since.is_some() {
        step.changes.push("restore");
    }
    if !step.changes.is_empty() {
        step.action = Action::Update;
    }
    step
}

/// Ce que le plan sait déjà, pour un enfant jamais vu.
struct Facts<'a> {
    by_id: &'a HashMap<TargetId, &'a Existing>,
    by_target: &'a HashMap<TargetId, &'a Link>,
    /// Clés retenues dans cette passe.
    accepted: &'a HashSet<&'a str>,
}

/// Un enfant jamais vu : le lier à un moniteur existant, ou en créer un.
fn fresh(
    item: &Item,
    parent: &Parent,
    ctx: &Context<'_>,
    facts: &Facts<'_>,
    root_line: &HashSet<TargetId>,
    claimed: &HashSet<TargetId>,
) -> Step {
    if ctx.rules.running_only && item.kind != ItemKind::Node && !item.running {
        return Step::skip(item, Reason::Stopped);
    }
    match find(item, ctx) {
        Found::Root => {
            Step { target_id: Some(ctx.root.id), ..Step::skip(item, Reason::RepresentedByParent) }
        }
        Found::Ambiguous => Step::skip(item, Reason::Ambiguous),
        Found::One(id, by) => {
            let skip = |reason| Step { target_id: Some(id), ..Step::skip(item, reason) };
            let loops = match parent {
                Parent::Target(parent) => would_loop(id, *parent, facts.by_id),
                Parent::Pending(_) => false,
            };
            if root_line.contains(&id) || loops {
                return skip(Reason::WouldLoop);
            }
            if claimed.contains(&id) {
                return skip(Reason::Ambiguous);
            }
            let mut step = Step {
                target_id: Some(id),
                matched_by: Some(by),
                adopted: true,
                ..Step::of(item, Action::Link)
            };
            if let Some(other) = facts.by_target.get(&id) {
                // Le moniteur représente un enfant disparu, ou qui disparaît
                // dans cette passe (machine recréée sous un autre identifiant,
                // nœud entré dans un cluster) : il passe à celui-ci.
                let leaving = other.source_id == Some(ctx.root.id)
                    && !facts.accepted.contains(other.origin_key.as_str());
                if other.missing_since.is_none() && !leaving {
                    return skip(Reason::LinkedElsewhere);
                }
                step.link_id = Some(other.id);
                step.adopted = other.adopted;
            }
            step
        }
        Found::Nothing => match choose_address(item, ctx) {
            Some(address) => Step { address: Some(address), ..Step::of(item, Action::Create) },
            None => Step::skip(item, Reason::NoAddress),
        },
    }
}

/// Le moniteur existant qui est cette machine.
fn find(item: &Item, ctx: &Context<'_>) -> Found {
    let root = ctx.root;
    let eligible: Vec<&Existing> = ctx
        .targets
        .iter()
        .filter(|t| t.id == root.id || (!t.managed && t.client == root.client))
        .filter(|t| t.kind != crate::collectors::agent::modules::SERVICE_KIND)
        .collect();
    // Un seul candidat ; plusieurs : ambigu ; le parent parmi eux : c'est lui.
    let unique = |ids: Vec<TargetId>, by: MatchedBy| -> Option<Found> {
        if ids.contains(&root.id) {
            return Some(Found::Root);
        }
        match ids.as_slice() {
            [] => None,
            [one] => Some(Found::One(*one, by)),
            _ => Some(Found::Ambiguous),
        }
    };
    // Plusieurs moniteurs d'une même adresse : le mieux placé la représente.
    let best = |list: Vec<&Existing>, by: MatchedBy, tie_is_ambiguous: bool| -> Option<Found> {
        if list.iter().any(|t| t.id == root.id) {
            return Some(Found::Root);
        }
        let top = list.iter().map(|t| rank(&t.kind)).min()?;
        let mut first: Vec<TargetId> =
            list.iter().filter(|t| rank(&t.kind) == top).map(|t| t.id).collect();
        first.sort_unstable();
        first.dedup();
        match first.as_slice() {
            [_, _, ..] if tie_is_ambiguous => Some(Found::Ambiguous),
            [one, ..] => Some(Found::One(*one, by)),
            [] => None,
        }
    };

    // 1. Adresse matérielle.
    if !item.macs.is_empty() {
        let ids: Vec<TargetId> = eligible
            .iter()
            .filter(|t| t.mac.as_ref().is_some_and(|mac| item.macs.contains(mac)))
            .map(|t| t.id)
            .collect();
        if let Some(found) = unique(ids, MatchedBy::Mac) {
            return found;
        }
    }

    // 2. Adresse IP, rapportée ou trouvée par la MAC dans l'inventaire.
    let mut ips: Vec<String> = item.ips.iter().map(IpAddr::to_string).collect();
    for ip in item.macs.iter().filter_map(|mac| ctx.neighbours.get(mac)).flatten() {
        let ip = ip.to_string();
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    if !ips.is_empty() {
        let list: Vec<&Existing> = eligible
            .iter()
            .copied()
            .filter(|t| host_key(&t.address).is_some_and(|key| ips.contains(&key)))
            .collect();
        if let Some(found) = best(list, MatchedBy::Ip, false) {
            return found;
        }
    }

    let Some(name) = host_key(&item.name) else { return Found::Nothing };

    // 3. L'agent installé dans la machine, par le nom d'hôte qu'il déclare.
    let agents: Vec<TargetId> = eligible
        .iter()
        .filter(|t| t.kind == "agent")
        .filter(|t| t.hostname.as_deref().and_then(host_key).as_ref() == Some(&name))
        .map(|t| t.id)
        .collect();
    if let Some(found) = unique(agents, MatchedBy::Agent) {
        return found;
    }

    // 4. Un moniteur de machine (ping, SNMP, agent…) du même nom ou visant ce
    //    nom d'hôte. Un service (HTTP, TCP) ne se reconnaît que par l'adresse IP.
    let exact = item.name.trim().to_lowercase();
    let list: Vec<&Existing> = eligible
        .iter()
        .copied()
        .filter(|t| is_machine(&t.kind) || t.id == root.id)
        .filter(|t| {
            t.name.trim().to_lowercase() == exact
                || host_key(&t.name).as_ref() == Some(&name)
                || host_key(&t.address).as_ref() == Some(&name)
        })
        .collect();
    best(list, MatchedBy::Name, true).unwrap_or(Found::Nothing)
}

/// Un enfant connu qui n'est plus retenu.
fn missing(link: &Link, seen: bool, ctx: &Context<'_>) -> Step {
    let kind = ItemKind::parse(&link.item_kind);
    let grace = TimeDelta::days(i64::from(ctx.rules.grace_days));
    let since = link.missing_since.as_deref().and_then(crate::db::parse_timestamp);
    let due = since.map_or(ctx.now + grace, |since| since + grace);
    let mut step = Step::new(&link.origin_key, kind, &link.external_name, None, Action::Missing);
    step.link_id = Some(link.id);
    step.target_id = link.target_id;
    step.adopted = link.adopted;
    step.reason = Some(if seen { Reason::Excluded } else { Reason::Gone });
    step.remove_after = Some(crate::db::timestamp(due));
    if link.target_id.is_none() {
        step.reason = Some(Reason::Dismissed);
    }
    if since.is_some() && due <= ctx.now {
        step.action = match link.target_id {
            Some(_) if !link.adopted => Action::Remove,
            _ => Action::Release,
        };
    }
    step
}

#[cfg(test)]
mod tests;
