//! Répartition des moniteurs d'un groupe de relais (à la manière des groupes
//! de proxys de Zabbix).
//!
//! Un moniteur confié à un groupe plutôt qu'à un relais est sondé par l'un
//! des relais vivants du groupe, choisi ici à chaque rechargement du
//! planificateur :
//!
//! - **Répartition** : un moniteur sans relais (nouveau, ou dont le relais est
//!   tombé ou sorti du groupe) va au relais vivant le moins chargé — les
//!   relais stables d'abord, puis la charge (moniteurs qu'il sonde déjà, en
//!   direct ou pour le groupe), puis le plus petit identifiant.
//! - **Bascule** : un relais n'est déclaré tombé qu'après `failover_delay_secs`
//!   de silence (une minute au moins). Une attente longue revient toutes les
//!   25 s : un aller-retour lent ou une coupure de quelques secondes ne
//!   déplace rien.
//! - **Retour** : un relais revenu ne reçoit de moniteurs par rééquilibrage
//!   qu'après avoir tenu le même délai sans interruption, et au plus
//!   [`REBALANCE_STEP`] moniteurs par groupe et par passage. On ne déplace
//!   que tant que l'écart de charge entre le plus et le moins chargé dépasse un.
//! - **Tout le groupe tombe** : rien ne bouge. Les moniteurs restent affectés à
//!   leur relais (tombé) ; la suppression par dépendance les rattache à lui,
//!   comme pour un relais choisi à la main : une alerte par relais, pas une
//!   par équipement.
//!
//! Le calcul ([`balance`], [`Liveness::observe`]) est pur et déterministe :
//! mêmes entrées, mêmes affectations. Seul [`sync`] lit et écrit la base.
//!
//! Sécurité : un relais ne reçoit que les moniteurs de **son** groupe. Les
//! candidats sont les membres valables du groupe (machine à agent en
//! connexion directe — jamais un relais derrière un relais —, même client que
//! le groupe), et la lecture des affectations revérifie tout cela
//! ([`crate::db::relay_groups`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use dumbmonit_proto::TargetId;
use tokio::time::Instant;
use tracing::{debug, info};

use crate::db::{self, Db};

/// Moniteurs déplacés au plus par groupe et par passage (quinze secondes)
/// pour rééquilibrer : un relais qui revient reprend sa part en douceur.
pub const REBALANCE_STEP: usize = 5;

/// Ce que l'équilibreur sait d'un membre du groupe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberState {
    /// Silencieux depuis plus que le délai de bascule, ou pas en mode relais.
    Down,
    /// Vivant ; `stable` une fois le délai de bascule tenu sans interruption.
    Up { stable: bool },
}

impl MemberState {
    pub fn is_up(self) -> bool {
        matches!(self, Self::Up { .. })
    }

    pub fn is_stable(self) -> bool {
        matches!(self, Self::Up { stable: true })
    }
}

/// Un membre du groupe et son état.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub id: TargetId,
    pub state: MemberState,
}

/// Suivi de la présence des relais, d'un passage à l'autre.
#[derive(Debug)]
pub struct Liveness {
    /// Démarrage du suivi : un relais qu'on n'a pas encore entendu depuis
    /// est réputé vivant jusqu'au délai de bascule (le serveur vient de
    /// redémarrer, ses relais n'ont pas encore eu le temps de revenir).
    started: Instant,
    /// Depuis quand chaque relais vivant l'est sans interruption.
    up_since: HashMap<TargetId, Instant>,
}

impl Liveness {
    pub fn new(started: Instant) -> Self {
        Self { started, up_since: HashMap::new() }
    }

    /// État d'un relais à l'instant `now`. `last_contact` : sa dernière
    /// demande de sondes ; `relay_mode` : il a déclaré `relay: true`.
    pub fn observe(
        &mut self,
        agent: TargetId,
        relay_mode: bool,
        last_contact: Option<Instant>,
        now: Instant,
        delay: Duration,
    ) -> MemberState {
        if !relay_mode {
            self.up_since.remove(&agent);
            return MemberState::Down;
        }
        let last = last_contact.unwrap_or(self.started);
        if now.saturating_duration_since(last) > delay {
            self.up_since.remove(&agent);
            return MemberState::Down;
        }
        let since = *self.up_since.entry(agent).or_insert(now);
        MemberState::Up { stable: now.saturating_duration_since(since) >= delay }
    }

    /// Oublie les relais qui ne sont plus membres d'aucun groupe.
    pub fn retain(&mut self, members: &HashSet<TargetId>) {
        self.up_since.retain(|agent, _| members.contains(agent));
    }
}

/// Nouvelles affectations `(moniteur, relais)` d'un groupe, par moniteur
/// croissant. Rien ne change quand aucun membre n'est vivant.
///
/// - `members` : membres valables du groupe et leur état ;
/// - `targets` : moniteurs actifs du groupe et leur relais enregistré ;
/// - `base_load` : moniteurs que chaque relais sonde déjà en direct ;
/// - `max_moves` : plafond des déplacements de rééquilibrage.
pub fn balance(
    members: &[Member],
    targets: &[(TargetId, Option<TargetId>)],
    base_load: &HashMap<TargetId, usize>,
    max_moves: usize,
) -> Vec<(TargetId, TargetId)> {
    let states: BTreeMap<TargetId, MemberState> =
        members.iter().map(|member| (member.id, member.state)).collect();
    // Charge des seuls membres vivants : un relais tombé n'est candidat à rien.
    let mut load: BTreeMap<TargetId, usize> = states
        .iter()
        .filter(|(_, state)| state.is_up())
        .map(|(id, _)| (*id, base_load.get(id).copied().unwrap_or(0)))
        .collect();
    if load.is_empty() {
        return Vec::new();
    }
    let original: BTreeMap<TargetId, Option<TargetId>> = targets.iter().copied().collect();
    let mut current = original.clone();
    for agent in current.values().flatten() {
        if let Some(count) = load.get_mut(agent) {
            *count += 1;
        }
    }

    // 1. Moniteurs sans relais vivant : au moins chargé, les stables d'abord.
    let orphans: Vec<TargetId> = current
        .iter()
        .filter(|(_, agent)| !agent.is_some_and(|agent| load.contains_key(&agent)))
        .map(|(target, _)| *target)
        .collect();
    for target in orphans {
        let best = load
            .iter()
            .min_by_key(|(id, count)| (!states[*id].is_stable(), **count, **id))
            .map(|(id, _)| *id)
            .expect("au moins un membre vivant");
        *load.get_mut(&best).expect("membre vivant") += 1;
        current.insert(target, Some(best));
    }

    // 2. Rééquilibrage modéré, entre relais stables seulement.
    let stable: Vec<TargetId> =
        load.keys().copied().filter(|id| states[id].is_stable()).collect();
    let mut moves = 0;
    while moves < max_moves && stable.len() >= 2 {
        let Some(dest) = stable.iter().copied().min_by_key(|id| (load[id], *id)) else { break };
        let source = stable
            .iter()
            .copied()
            .filter(|id| current.values().any(|agent| *agent == Some(*id)))
            .max_by_key(|id| (load[id], Reverse(*id)));
        let Some(source) = source else { break };
        if load[&source] <= load[&dest] + 1 {
            break;
        }
        // Le moniteur le plus récent du plus chargé : les plus anciens gardent
        // leur relais, et le choix ne dépend que des identifiants.
        let Some(target) = current
            .iter()
            .filter(|(_, agent)| **agent == Some(source))
            .map(|(target, _)| *target)
            .max()
        else {
            break;
        };
        current.insert(target, Some(dest));
        *load.get_mut(&source).expect("source") -= 1;
        *load.get_mut(&dest).expect("destination") += 1;
        moves += 1;
    }

    current
        .into_iter()
        .filter_map(|(target, agent)| {
            let agent = agent?;
            (original.get(&target).copied().flatten() != Some(agent)).then_some((target, agent))
        })
        .collect()
}

/// Un moniteur qui change de relais dans son groupe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub target_id: TargetId,
    pub group_id: i64,
    pub from: Option<TargetId>,
    pub to: TargetId,
}

/// Un passage de l'équilibreur : relit groupes, membres et moniteurs, calcule
/// les affectations et enregistre celles qui changent.
///
/// - `relay_mode` : agents qui ont déclaré `relay: true` ;
/// - `contacts` : dernière demande de sondes de chaque relais
///   ([`crate::collectors::relay::RelayHub::contacts`]).
pub async fn sync(
    pool: &Db,
    liveness: &mut Liveness,
    relay_mode: &HashSet<TargetId>,
    contacts: &HashMap<TargetId, Instant>,
    now: Instant,
) -> anyhow::Result<Vec<Change>> {
    let groups = db::relay_groups::list(pool).await?;
    if groups.is_empty() {
        liveness.retain(&HashSet::new());
        return Ok(Vec::new());
    }
    let eligible = db::relay_groups::eligible_members(pool).await?;
    let targets = db::relay_groups::targets(pool).await?;
    let base = db::relay_groups::direct_loads(pool).await?;

    let mut seen = HashSet::new();
    let mut changes = Vec::new();
    for group in &groups {
        let delay = Duration::from_secs(
            group.failover_delay_secs.max(db::relay_groups::MIN_FAILOVER_SECS),
        );
        let members: Vec<Member> = eligible
            .get(&group.id)
            .into_iter()
            .flatten()
            .map(|id| {
                seen.insert(*id);
                let relay = relay_mode.contains(id);
                let state = liveness.observe(*id, relay, contacts.get(id).copied(), now, delay);
                Member { id: *id, state }
            })
            .collect();
        let current: Vec<(TargetId, Option<TargetId>)> = targets
            .iter()
            .filter(|target| target.group_id == group.id && target.enabled)
            .map(|target| (target.target_id, target.agent_id))
            .collect();
        let moved = balance(&members, &current, &base, REBALANCE_STEP);
        if moved.is_empty() {
            continue;
        }
        let up: HashSet<TargetId> =
            members.iter().filter(|m| m.state.is_up()).map(|m| m.id).collect();
        let mut failovers = 0;
        let mut rebalanced = 0;
        for (target, to) in moved {
            let from = current.iter().find(|(id, _)| *id == target).and_then(|(_, a)| *a);
            match from {
                Some(from) if up.contains(&from) => rebalanced += 1,
                Some(_) => failovers += 1,
                None => {}
            }
            changes.push(Change { target_id: target, group_id: group.id, from, to });
        }
        if failovers > 0 {
            info!(group = %group.name, monitors = failovers, "relay group failover");
        }
        if rebalanced > 0 {
            info!(group = %group.name, monitors = rebalanced, "relay group rebalanced");
        }
        debug!(group = %group.name, changes = changes.len(), "relay group assignments");
    }
    liveness.retain(&seen);
    let pairs: Vec<(TargetId, TargetId)> = changes.iter().map(|c| (c.target_id, c.to)).collect();
    db::relay_groups::save_assignments(pool, &pairs).await?;
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Duration = Duration::from_secs(120);

    fn up(id: TargetId) -> Member {
        Member { id, state: MemberState::Up { stable: true } }
    }

    fn fresh(id: TargetId) -> Member {
        Member { id, state: MemberState::Up { stable: false } }
    }

    fn down(id: TargetId) -> Member {
        Member { id, state: MemberState::Down }
    }

    /// Affectations finales, une fois les changements appliqués.
    fn apply(
        targets: &[(TargetId, Option<TargetId>)],
        changes: &[(TargetId, TargetId)],
    ) -> BTreeMap<TargetId, Option<TargetId>> {
        let mut map: BTreeMap<_, _> = targets.iter().copied().collect();
        for (target, agent) in changes {
            map.insert(*target, Some(*agent));
        }
        map
    }

    fn count(map: &BTreeMap<TargetId, Option<TargetId>>, agent: TargetId) -> usize {
        map.values().filter(|a| **a == Some(agent)).count()
    }

    #[test]
    fn new_monitors_are_spread_over_the_least_loaded_relays() {
        let targets: Vec<_> = (1..=6).map(|id| (id, None)).collect();
        let changes = balance(&[up(10), up(20)], &targets, &HashMap::new(), REBALANCE_STEP);
        // Alternance déterministe : à charge égale, le plus petit identifiant.
        assert_eq!(changes, vec![(1, 10), (2, 20), (3, 10), (4, 20), (5, 10), (6, 20)]);
        // Mêmes entrées, même résultat.
        assert_eq!(changes, balance(&[up(20), up(10)], &targets, &HashMap::new(), REBALANCE_STEP));
    }

    #[test]
    fn the_direct_load_of_a_relay_counts() {
        let targets: Vec<_> = (1..=4).map(|id| (id, None)).collect();
        // Le relais 10 sonde déjà trois équipements en direct.
        let base = HashMap::from([(10, 3)]);
        let changes = balance(&[up(10), up(20)], &targets, &base, REBALANCE_STEP);
        let map = apply(&targets, &changes);
        assert_eq!(count(&map, 20), 3);
        assert_eq!(count(&map, 10), 1);
    }

    #[test]
    fn a_relay_down_hands_its_monitors_to_the_live_ones() {
        let targets = vec![(1, Some(10)), (2, Some(10)), (3, Some(20)), (4, Some(30))];
        let changes =
            balance(&[down(10), up(20), up(30)], &targets, &HashMap::new(), REBALANCE_STEP);
        assert_eq!(changes, vec![(1, 20), (2, 30)]);
    }

    #[test]
    fn a_stable_relay_is_preferred_to_one_just_back() {
        let targets = vec![(1, Some(10)), (2, Some(10))];
        // 30 vient de revenir : moins chargé, mais pas encore stable.
        let base = HashMap::from([(20, 5)]);
        let changes = balance(&[down(10), up(20), fresh(30)], &targets, &base, REBALANCE_STEP);
        assert_eq!(changes, vec![(1, 20), (2, 20)]);
        // Sans relais stable, un relais revenu fait l'affaire.
        let changes = balance(&[down(10), fresh(30)], &targets, &HashMap::new(), REBALANCE_STEP);
        assert_eq!(changes, vec![(1, 30), (2, 30)]);
    }

    #[test]
    fn nothing_moves_when_the_whole_group_is_down() {
        let targets = vec![(1, Some(10)), (2, Some(20)), (3, None)];
        assert!(balance(&[down(10), down(20)], &targets, &HashMap::new(), 5).is_empty());
        assert!(balance(&[], &targets, &HashMap::new(), 5).is_empty());
    }

    #[test]
    fn a_relay_that_left_the_group_loses_its_monitors() {
        // 99 n'est plus membre : ses moniteurs sont repris.
        let targets = vec![(1, Some(99)), (2, Some(10))];
        let changes = balance(&[up(10), up(20)], &targets, &HashMap::new(), REBALANCE_STEP);
        assert_eq!(changes, vec![(1, 20)]);
    }

    #[test]
    fn rebalancing_on_return_is_gradual_and_settles() {
        // Tout est sur 10 après une panne de 20 ; 20 est revenu et stable.
        let mut targets: Vec<_> = (1..=20).map(|id| (id, Some(10))).collect();
        let first = balance(&[up(10), up(20)], &targets, &HashMap::new(), REBALANCE_STEP);
        assert_eq!(first.len(), REBALANCE_STEP, "au plus {REBALANCE_STEP} par passage");
        // Les plus récents partent d'abord.
        assert_eq!(first, vec![(16, 20), (17, 20), (18, 20), (19, 20), (20, 20)]);
        let mut passes = 1;
        let mut changes = first;
        while !changes.is_empty() {
            targets = apply(&targets, &changes).into_iter().collect();
            changes = balance(&[up(10), up(20)], &targets, &HashMap::new(), REBALANCE_STEP);
            passes += 1;
            assert!(passes < 10, "le rééquilibrage converge");
        }
        let map: BTreeMap<_, _> = targets.iter().copied().collect();
        assert_eq!((count(&map, 10), count(&map, 20)), (10, 10));
        // Équilibré à un près : rien ne bouge plus.
        let mut odd: Vec<_> = (1..=3).map(|id| (id, Some(10))).collect();
        odd.push((4, Some(20)));
        odd.push((5, Some(10)));
        let once = balance(&[up(10), up(20)], &odd, &HashMap::new(), REBALANCE_STEP);
        assert_eq!(once, vec![(5, 20)]);
        let after: Vec<_> = apply(&odd, &once).into_iter().collect();
        assert!(balance(&[up(10), up(20)], &after, &HashMap::new(), REBALANCE_STEP).is_empty());
    }

    #[test]
    fn a_relay_just_back_gets_nothing_by_rebalancing() {
        let targets: Vec<_> = (1..=6).map(|id| (id, Some(10))).collect();
        assert!(balance(&[up(10), fresh(20)], &targets, &HashMap::new(), 5).is_empty());
    }

    #[test]
    fn liveness_waits_for_the_delay_both_ways() {
        let start = Instant::now();
        let mut liveness = Liveness::new(start);
        // Pas encore entendu depuis le démarrage : vivant, pas stable.
        assert_eq!(
            liveness.observe(1, true, None, start, DELAY),
            MemberState::Up { stable: false }
        );
        // Toujours rien au-delà du délai : tombé.
        let later = start + DELAY + Duration::from_secs(1);
        assert_eq!(liveness.observe(1, true, None, later, DELAY), MemberState::Down);

        // Un relais qui demande ses sondes régulièrement.
        let mut t = start;
        assert_eq!(liveness.observe(2, true, Some(t), t, DELAY), MemberState::Up { stable: false });
        // Une absence plus courte que le délai ne compte pas comme une panne.
        t += Duration::from_secs(100);
        assert_eq!(
            liveness.observe(2, true, Some(start), t, DELAY),
            MemberState::Up { stable: false }
        );
        t += Duration::from_secs(25);
        assert_eq!(liveness.observe(2, true, Some(t), t, DELAY), MemberState::Up { stable: true });
        // Silence au-delà du délai : tombé ; de retour : vivant, pas stable…
        let silent = t + DELAY + Duration::from_secs(1);
        assert_eq!(liveness.observe(2, true, Some(t), silent, DELAY), MemberState::Down);
        let back = silent + Duration::from_secs(5);
        assert_eq!(
            liveness.observe(2, true, Some(back), back, DELAY),
            MemberState::Up { stable: false }
        );
        // … jusqu'à avoir tenu le délai sans interruption.
        let held = back + DELAY;
        assert_eq!(
            liveness.observe(2, true, Some(held), held, DELAY),
            MemberState::Up { stable: true }
        );

        // Un agent sorti du mode relais ne reçoit rien.
        assert_eq!(liveness.observe(2, false, Some(held), held, DELAY), MemberState::Down);
    }

    /// Un passage : 10 répond toujours, 20 s'est manifesté pour la dernière
    /// fois à `last20`.
    fn step(
        liveness: &mut Liveness,
        targets: &mut Vec<(TargetId, Option<TargetId>)>,
        now: Instant,
        last20: Instant,
    ) -> Vec<(TargetId, TargetId)> {
        let members = [
            Member { id: 10, state: liveness.observe(10, true, Some(now), now, DELAY) },
            Member { id: 20, state: liveness.observe(20, true, Some(last20), now, DELAY) },
        ];
        let changes = balance(&members, &targets[..], &HashMap::new(), REBALANCE_STEP);
        *targets = apply(&targets[..], &changes).into_iter().collect();
        changes
    }

    #[test]
    fn failover_then_return_end_to_end() {
        // Deux relais, six moniteurs ; 20 tombe puis revient.
        let start = Instant::now();
        let mut liveness = Liveness::new(start);
        let mut targets: Vec<_> = (1..=6).map(|id| (id, None)).collect();
        step(&mut liveness, &mut targets, start, start);
        let map: BTreeMap<_, _> = targets.iter().copied().collect();
        assert_eq!((count(&map, 10), count(&map, 20)), (3, 3));

        // 20 se tait ; avant le délai, rien ne bouge.
        let quiet = start + Duration::from_secs(60);
        assert!(step(&mut liveness, &mut targets, quiet, start).is_empty());
        // Passé le délai, ses trois moniteurs vont à 10.
        let gone = start + DELAY + Duration::from_secs(1);
        assert_eq!(step(&mut liveness, &mut targets, gone, start).len(), 3);
        let map: BTreeMap<_, _> = targets.iter().copied().collect();
        assert_eq!(count(&map, 10), 6);

        // 20 revient : rien tant qu'il n'a pas tenu le délai…
        let back = gone + Duration::from_secs(30);
        assert!(step(&mut liveness, &mut targets, back, back).is_empty());
        // … puis il reprend sa part.
        let held = back + DELAY;
        assert!(!step(&mut liveness, &mut targets, held, held).is_empty());
        let map: BTreeMap<_, _> = targets.iter().copied().collect();
        assert_eq!((count(&map, 10), count(&map, 20)), (3, 3));
    }
}
