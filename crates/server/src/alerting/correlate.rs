//! Corrélation d'événements : plusieurs alertes, un seul incident.
//!
//! La suppression par dépendance ([`crate::alerting::suppress`]) sait qu'un
//! switch éteint explique ses enfants injoignables, parce que la filiation est
//! déclarée. Elle ne sait rien des causes qui ne passent pas par la
//! topologie : l'onduleur sur batterie qui précède de deux minutes la moitié
//! des alertes d'une baie, le stockage saturé qui fait tomber les sondes HTTP
//! des machines virtuelles qu'il porte, le service qui redémarre et fait
//! sonner trois vérifications du même hôte.
//!
//! Une règle de corrélation le dit en une phrase : « si une alerte
//! correspondant à A (la cause) et des alertes correspondant à B (les
//! symptômes) commencent à moins de N minutes d'écart sur le même équipement,
//! le même site ou la même valeur d'étiquette, c'est un seul incident ». La
//! cause notifie ; les symptômes passent en `suppressed`, avec `suppressed_by`
//! (l'équipement de la cause) et `correlated_to` (son empreinte), exactement
//! comme les descendants d'un équipement en panne.
//!
//! Tout est recalculé à chaque cycle à partir des débuts de condition, qui ne
//! bougent pas tant que l'alerte dure : le même jeu d'alertes donne toujours
//! le même incident. Quand la cause se résout, ses symptômes encore actifs
//! redeviennent des alertes ordinaires et notifient — un symptôme qui survit à
//! sa cause n'en était pas un.
//!
//! Garanties, dans cet ordre :
//!
//! - une alerte déjà supprimée par dépendance n'est jamais rattachée à une
//!   cause : la topologie a déjà désigné la sienne ;
//! - une cause n'est jamais elle-même un symptôme, et un symptôme n'est jamais
//!   une cause : pas de chaîne, pas de boucle, et chaque incident garde au
//!   moins une alerte qui parle ;
//! - quand une alerte pourrait être l'une ou l'autre (A et B se recoupent),
//!   la plus ancienne est la cause ;
//! - une alerte en apprentissage ne peut pas être une cause : elle ne
//!   notifiera pas, et ses symptômes ne seraient annoncés par personne ;
//! - en mode MSP, une cause et ses symptômes appartiennent au même client.
//!
//! # Retenir le symptôme
//!
//! Un symptôme arrive souvent avant sa cause : la sonde HTTP échoue en trente
//! secondes, « injoignable » attend trois minutes. Sans rien de plus, le
//! symptôme notifie aussitôt, puis se tait quand la cause apparaît : un
//! message de trop. Une règle peut donc **retenir** ses symptômes
//! `hold_secs` secondes (0 par défaut, dix minutes au plus) : déclenché sans
//! cause, un symptôme attend ([`holds`]) — `suppressed`, sans `correlated_to`,
//! la règle dans `correlation_id` — et se tait pour de bon si la cause arrive
//! dans ce délai ; sinon il notifie à la fin de la retenue, comme une alerte
//! ordinaire. La retenue ne vise que les alertes que désigne le filtre des
//! symptômes d'une règle active qui la demande : une alerte qu'aucune règle
//! de corrélation ne concerne n'est jamais retardée, ni celle qui pourrait
//! être elle-même la cause, ni celle qui a déjà été annoncée.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::alerting::matcher::{ChannelMatcher, MatchContext};
use crate::alerting::model::{TargetId, TargetNode};

/// Fenêtre minimale, en secondes : en dessous, deux cycles d'évaluation
/// suffisent à séparer une cause de son symptôme.
pub const MIN_WINDOW_SECS: u32 = 60;

/// Fenêtre maximale, en secondes (un jour). Au-delà, ce n'est plus une
/// corrélation, c'est une coïncidence.
pub const MAX_WINDOW_SECS: u32 = 86_400;

/// Retenue maximale d'un symptôme, en secondes (dix minutes) : au-delà, on
/// retarde une vraie panne plus qu'on n'épargne un message.
pub const MAX_HOLD_SECS: u32 = 600;

/// Étiquette qui désigne le site d'un équipement.
pub const SITE_TAG: &str = "site";

/// Ce que la cause et ses symptômes doivent avoir en commun.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CorrelationScope {
    /// Le même équipement.
    Device,
    /// Le même site : l'étiquette `site` (sans casse), ou, sans elle, le même
    /// agent relais qui interroge l'équipement.
    Site,
    /// La même valeur d'une étiquette donnée (`rack`, `role`…).
    Tag { key: String },
}

impl CorrelationScope {
    /// Clé de regroupement d'un équipement, `None` s'il n'en a pas : une
    /// alerte sans clé n'est corrélée à rien.
    fn key(&self, target: &TargetNode) -> Option<String> {
        match self {
            Self::Device => Some(format!("device:{}", target.id)),
            Self::Site => {
                let site = target.tags.get(SITE_TAG).map(|site| site.trim().to_lowercase());
                match site.filter(|site| !site.is_empty()) {
                    Some(site) => Some(format!("site:{site}")),
                    None => target.via_agent.map(|relay| format!("relay:{relay}")),
                }
            }
            Self::Tag { key } => target
                .tags
                .get(key.as_str())
                .filter(|value| !value.is_empty())
                .map(|value| format!("tag:{value}")),
        }
    }
}

/// Une règle de corrélation, telle qu'elle est enregistrée.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrelationRule {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    /// Ce qui désigne la cause : règle, collecteur, étiquettes de l'équipement.
    pub cause: ChannelMatcher,
    /// Ce qui désigne les symptômes, mêmes conditions.
    pub symptom: ChannelMatcher,
    pub scope: CorrelationScope,
    /// Écart maximal entre le début de la cause et celui d'un symptôme, dans
    /// un sens comme dans l'autre : un symptôme arrive souvent avant sa cause
    /// (une sonde HTTP échoue en trente secondes, « injoignable » en attend
    /// trois minutes).
    pub window_secs: u32,
    /// Retenue d'un symptôme déclenché sans cause, en secondes : il attend
    /// avant de notifier, et se tait si la cause arrive entre-temps. 0 : il
    /// notifie aussitôt (comportement par défaut).
    #[serde(default)]
    pub hold_secs: u32,
}

impl CorrelationRule {
    fn window(&self) -> TimeDelta {
        TimeDelta::seconds(i64::from(self.window_secs))
    }

    fn hold(&self) -> TimeDelta {
        TimeDelta::seconds(i64::from(self.hold_secs.min(MAX_HOLD_SECS)))
    }
}

/// Ce que le cycle remet à la corrélation.
#[derive(Debug, Clone, Default)]
pub struct Correlations {
    pub rules: Vec<CorrelationRule>,
    /// Mode MSP : client de chaque équipement. Vide hors mode MSP.
    pub clients: HashMap<TargetId, i64>,
}

/// Une alerte active vue par la corrélation.
#[derive(Debug, Clone)]
pub struct Candidate<'a> {
    pub fingerprint: &'a str,
    pub rule_uid: &'a str,
    /// `None` pour une série sans équipement : jamais corrélée.
    pub target: Option<&'a TargetNode>,
    /// Début de la condition. `None` : l'alerte n'est pas active (ni en
    /// attente ni déclenchée), elle ne participe pas.
    pub onset: Option<DateTime<Utc>>,
    /// Début du déclenchement d'une alerte déclenchée qui n'a encore rien
    /// annoncé : c'est de là que court la retenue ([`holds`]). `None` pour
    /// une alerte en attente ou déjà annoncée, qui n'est jamais retenue.
    pub unannounced_since: Option<DateTime<Utc>>,
    /// Déjà supprimée par dépendance.
    pub suppressed: bool,
    /// En apprentissage : ne notifiera pas.
    pub learning: bool,
}

impl Candidate<'_> {
    fn matches(&self, matcher: &ChannelMatcher) -> bool {
        // Un filtre vide ne désigne rien : « tout » serait une règle qui
        // avale silencieusement les alertes de l'instance entière.
        if matcher.include.is_empty() {
            return false;
        }
        let Some(target) = self.target else { return false };
        matcher.accepts(&MatchContext {
            rule_uid: self.rule_uid,
            kind: &target.kind,
            tags: &target.tags,
        })
    }

    /// Rang d'ancienneté : le début, puis l'empreinte pour départager.
    fn rank(&self) -> (DateTime<Utc>, &str) {
        (self.onset.unwrap_or(DateTime::<Utc>::MAX_UTC), self.fingerprint)
    }
}

/// Un symptôme rattaché à sa cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Position de la cause dans les candidats.
    pub cause: usize,
    /// Règle de corrélation qui a fait le lien.
    pub rule_id: i64,
}

/// Rattache les symptômes à leur cause.
///
/// Renvoie, pour chaque candidat et dans le même ordre, le lien vers sa
/// cause s'il en est un symptôme. Les règles s'appliquent par identifiant
/// croissant : quand deux règles pourraient rattacher la même alerte, la plus
/// ancienne gagne, et le résultat ne dépend jamais de l'ordre des candidats.
pub fn correlate(correlations: &Correlations, candidates: &[Candidate<'_>]) -> Vec<Option<Link>> {
    let mut links: Vec<Option<Link>> = vec![None; candidates.len()];
    let mut is_cause = vec![false; candidates.len()];

    let mut rules: Vec<&CorrelationRule> =
        correlations.rules.iter().filter(|rule| rule.enabled).collect();
    rules.sort_by_key(|rule| rule.id);

    // Les symptômes sont examinés du plus ancien au plus récent.
    let mut order: Vec<usize> =
        (0..candidates.len()).filter(|&i| candidates[i].onset.is_some()).collect();
    order.sort_by(|&a, &b| candidates[a].rank().cmp(&candidates[b].rank()));

    let client = |candidate: &Candidate<'_>| {
        candidate.target.and_then(|target| correlations.clients.get(&target.id).copied())
    };

    for rule in rules {
        let window = rule.window();
        // Clé de chaque candidat pour cette règle, calculée une fois.
        let keys: Vec<Option<String>> = candidates
            .iter()
            .map(|candidate| {
                candidate.onset?;
                rule.scope.key(candidate.target?)
            })
            .collect();

        for &symptom in &order {
            let s = &candidates[symptom];
            if links[symptom].is_some() || is_cause[symptom] || s.suppressed {
                continue;
            }
            let Some(key) = &keys[symptom] else { continue };
            if !s.matches(&rule.symptom) {
                continue;
            }
            let also_cause = s.matches(&rule.cause);
            let onset = s.onset.unwrap_or_default();

            let cause = order
                .iter()
                .copied()
                .filter(|&c| c != symptom && links[c].is_none())
                .filter(|&c| keys[c].as_ref() == Some(key))
                .filter(|&c| !candidates[c].learning)
                .filter(|&c| client(&candidates[c]) == client(s))
                .filter(|&c| {
                    let start = candidates[c].onset.unwrap_or_default();
                    (start - onset).abs() <= window
                })
                // Une alerte qui pourrait être cause elle-même ne s'efface
                // que devant une plus ancienne.
                .filter(|&c| !also_cause || candidates[c].rank() < s.rank())
                .find(|&c| candidates[c].matches(&rule.cause));

            if let Some(cause) = cause {
                links[symptom] = Some(Link { cause, rule_id: rule.id });
                is_cause[cause] = true;
            }
        }
    }
    links
}

/// Un symptôme retenu en attendant sa cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    /// Règle de corrélation qui le retient.
    pub rule_id: i64,
    /// Fin de la retenue : à partir de cet instant, sans cause, il notifie.
    pub until: DateTime<Utc>,
}

/// Les symptômes à retenir encore à `now`, dans l'ordre des candidats.
///
/// `links` est le résultat de [`correlate`] sur les mêmes candidats : un
/// symptôme déjà rattaché à sa cause n'a plus rien à attendre, et une cause
/// n'est jamais retenue. Pour le reste, une alerte est retenue par la
/// première règle (par identifiant croissant) qui la désigne comme symptôme,
/// demande une retenue, ne la désigne pas aussi comme cause possible et lui
/// trouve une clé de périmètre — tant que la retenue, comptée depuis le
/// déclenchement, n'est pas écoulée.
pub fn holds(
    correlations: &Correlations,
    candidates: &[Candidate<'_>],
    links: &[Option<Link>],
    now: DateTime<Utc>,
) -> Vec<Option<Hold>> {
    let mut rules: Vec<&CorrelationRule> =
        correlations.rules.iter().filter(|rule| rule.enabled && rule.hold_secs > 0).collect();
    if rules.is_empty() {
        return vec![None; candidates.len()];
    }
    rules.sort_by_key(|rule| rule.id);
    let causes: HashSet<usize> = links.iter().flatten().map(|link| link.cause).collect();

    candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            if links.get(index).copied().flatten().is_some()
                || causes.contains(&index)
                || candidate.suppressed
                || candidate.learning
                || candidate.onset.is_none()
            {
                return None;
            }
            let since = candidate.unannounced_since?;
            let target = candidate.target?;
            rules
                .iter()
                .find(|rule| {
                    candidate.matches(&rule.symptom)
                        && !candidate.matches(&rule.cause)
                        && rule.scope.key(target).is_some()
                })
                .map(|rule| Hold { rule_id: rule.id, until: since + rule.hold() })
                .filter(|hold| now < hold.until)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerting::matcher::Condition;

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000 + minutes * 60, 0).expect("valid timestamp")
    }

    fn node(id: TargetId, tags: &[(&str, &str)]) -> TargetNode {
        TargetNode {
            id,
            name: format!("device-{id}"),
            address: format!("10.0.0.{id}"),
            kind: "snmp".to_string(),
            parent_id: None,
            via_agent: None,
            interval_secs: 0,
            tags: tags.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            enabled: true,
            unreachable: false,
            service_down: false,
            misconfigured: false,
        }
    }

    fn rules(uids: &[&str]) -> ChannelMatcher {
        ChannelMatcher {
            include: uids.iter().map(|uid| Condition::Rule { value: (*uid).to_string() }).collect(),
            exclude: Vec::new(),
        }
    }

    fn rule(id: i64, cause: &[&str], symptom: &[&str], scope: CorrelationScope) -> CorrelationRule {
        CorrelationRule {
            id,
            name: format!("correlation {id}"),
            enabled: true,
            cause: rules(cause),
            symptom: rules(symptom),
            scope,
            window_secs: 300,
            hold_secs: 0,
        }
    }

    fn candidate<'a>(
        fingerprint: &'a str,
        rule_uid: &'a str,
        target: &'a TargetNode,
        onset: i64,
    ) -> Candidate<'a> {
        Candidate {
            fingerprint,
            rule_uid,
            target: Some(target),
            onset: Some(at(onset)),
            unannounced_since: None,
            suppressed: false,
            learning: false,
        }
    }

    fn with(rules: Vec<CorrelationRule>) -> Correlations {
        Correlations { rules, clients: HashMap::new() }
    }

    #[test]
    fn le_symptome_dans_la_fenetre_est_rattache_a_sa_cause() {
        let nas = node(1, &[]);
        let candidates = [
            candidate("ups@1", "ups_on_battery", &nas, 0),
            candidate("http@1", "http_down", &nas, 2),
            candidate("disk@1", "disk_full", &nas, 1),
        ];
        let links = correlate(
            &with(vec![rule(7, &["ups_on_battery"], &["http_down"], CorrelationScope::Device)]),
            &candidates,
        );
        assert_eq!(links, vec![None, Some(Link { cause: 0, rule_id: 7 }), None]);
    }

    #[test]
    fn hors_fenetre_rien_n_est_rattache() {
        let nas = node(1, &[]);
        let candidates = [
            candidate("ups@1", "ups_on_battery", &nas, 0),
            candidate("http@1", "http_down", &nas, 6),
        ];
        let links = correlate(
            &with(vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Device)]),
            &candidates,
        );
        assert_eq!(links, vec![None, None]);
    }

    #[test]
    fn un_symptome_arrive_avant_sa_cause_est_quand_meme_rattache() {
        // La sonde HTTP échoue en trente secondes ; « injoignable » attend
        // trois minutes. La fenêtre joue dans les deux sens.
        let web = node(1, &[]);
        let candidates =
            [candidate("http@1", "http_down", &web, 0), candidate("down@1", "host_down", &web, 3)];
        let links = correlate(
            &with(vec![rule(1, &["host_down"], &["http_down"], CorrelationScope::Device)]),
            &candidates,
        );
        assert_eq!(links, vec![Some(Link { cause: 1, rule_id: 1 }), None]);
    }

    #[test]
    fn le_perimetre_separe_les_equipements_les_sites_et_les_etiquettes() {
        let a = node(1, &[("site", "Cellar"), ("rack", "r1")]);
        let b = node(2, &[("site", "cellar "), ("rack", "r2")]);
        let c = node(3, &[("site", "attic"), ("rack", "r1")]);
        let candidates = [
            candidate("ups@1", "ups_on_battery", &a, 0),
            candidate("http@2", "http_down", &b, 1),
            candidate("http@3", "http_down", &c, 1),
        ];
        let run = |scope| {
            let correlation = rule(1, &["ups_on_battery"], &["http_down"], scope);
            correlate(&with(vec![correlation]), &candidates)
        };

        assert_eq!(run(CorrelationScope::Device), vec![None, None, None]);
        // Même site, la casse et les espaces n'y changent rien.
        assert_eq!(
            run(CorrelationScope::Site),
            vec![None, Some(Link { cause: 0, rule_id: 1 }), None]
        );
        assert_eq!(
            run(CorrelationScope::Tag { key: "rack".to_string() }),
            vec![None, None, Some(Link { cause: 0, rule_id: 1 })]
        );
    }

    #[test]
    fn sans_etiquette_de_site_le_relais_fait_le_site() {
        let mut a = node(1, &[]);
        a.via_agent = Some(9);
        let mut b = node(2, &[]);
        b.via_agent = Some(9);
        let lone = node(3, &[]);
        let candidates = [
            candidate("ups@1", "ups_on_battery", &a, 0),
            candidate("http@2", "http_down", &b, 1),
            candidate("http@3", "http_down", &lone, 1),
        ];
        let links = correlate(
            &with(vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Site)]),
            &candidates,
        );
        assert_eq!(links, vec![None, Some(Link { cause: 0, rule_id: 1 }), None]);
    }

    #[test]
    fn quand_a_et_b_se_recoupent_la_plus_ancienne_est_la_cause() {
        // « Toute alerte de la baie, à cinq minutes près, c'est un incident » :
        // la première arrivée parle pour les autres.
        let a = node(1, &[("rack", "r1")]);
        let b = node(2, &[("rack", "r1")]);
        let all = ChannelMatcher {
            include: vec![Condition::Tag { key: "rack".into(), value: "r1".into() }],
            exclude: Vec::new(),
        };
        let correlation = CorrelationRule {
            id: 1,
            name: "rack".into(),
            enabled: true,
            cause: all.clone(),
            symptom: all,
            scope: CorrelationScope::Tag { key: "rack".into() },
            window_secs: 300,
            hold_secs: 0,
        };
        // Données volontairement dans le désordre.
        let candidates = [
            candidate("cpu@2", "cpu_high", &b, 3),
            candidate("down@1", "host_down", &a, 0),
            candidate("disk@2", "disk_full", &b, 1),
        ];
        let links = correlate(&with(vec![correlation]), &candidates);
        assert_eq!(
            links,
            vec![Some(Link { cause: 1, rule_id: 1 }), None, Some(Link { cause: 1, rule_id: 1 })]
        );
    }

    #[test]
    fn deux_regles_croisees_ne_font_jamais_taire_tout_le_monde() {
        // A cause de B selon la règle 1, B cause de A selon la règle 2 : sans
        // garde, les deux se tairaient et personne ne serait prévenu.
        let nas = node(1, &[]);
        let candidates = [candidate("a@1", "rule_a", &nas, 0), candidate("b@1", "rule_b", &nas, 1)];
        let links = correlate(
            &with(vec![
                rule(2, &["rule_b"], &["rule_a"], CorrelationScope::Device),
                rule(1, &["rule_a"], &["rule_b"], CorrelationScope::Device),
            ]),
            &candidates,
        );
        // La règle 1 passe la première : B est le symptôme de A, et A, cause,
        // ne peut plus devenir symptôme.
        assert_eq!(links, vec![None, Some(Link { cause: 0, rule_id: 1 })]);
    }

    #[test]
    fn pas_de_chaine_un_symptome_n_est_la_cause_de_personne() {
        let nas = node(1, &[]);
        let candidates = [
            candidate("a@1", "rule_a", &nas, 0),
            candidate("b@1", "rule_b", &nas, 1),
            candidate("c@1", "rule_c", &nas, 2),
        ];
        let links = correlate(
            &with(vec![
                rule(1, &["rule_a"], &["rule_b"], CorrelationScope::Device),
                rule(2, &["rule_b"], &["rule_c"], CorrelationScope::Device),
            ]),
            &candidates,
        );
        assert_eq!(links, vec![None, Some(Link { cause: 0, rule_id: 1 }), None]);
    }

    #[test]
    fn la_suppression_par_dependance_et_l_apprentissage_priment() {
        let nas = node(1, &[]);
        let mut behind = candidate("http@1", "http_down", &nas, 1);
        behind.suppressed = true;
        let mut learning = candidate("ups@1", "ups_on_battery", &nas, 0);
        learning.learning = true;
        let correlation =
            with(vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Device)]);

        // Déjà supprimée par la topologie : elle garde cette explication-là.
        let ups = candidate("ups@1", "ups_on_battery", &nas, 0);
        assert_eq!(correlate(&correlation, &[ups, behind]), vec![None, None]);

        // Une cause qui ne notifiera pas ne fait taire personne.
        let http = candidate("http@1", "http_down", &nas, 1);
        assert_eq!(correlate(&correlation, &[learning, http]), vec![None, None]);
    }

    #[test]
    fn une_alerte_inactive_ou_sans_equipement_ne_participe_pas() {
        let nas = node(1, &[]);
        let mut resolved = candidate("ups@1", "ups_on_battery", &nas, 0);
        resolved.onset = None;
        let mut orphan = candidate("http@0", "http_down", &nas, 1);
        orphan.target = None;
        let http = candidate("http@1", "http_down", &nas, 1);
        let correlation =
            with(vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Device)]);
        assert_eq!(correlate(&correlation, &[resolved, orphan, http]), vec![None, None, None]);
    }

    #[test]
    fn une_regle_desactivee_ou_un_filtre_vide_ne_fait_rien() {
        let nas = node(1, &[]);
        let candidates = [
            candidate("ups@1", "ups_on_battery", &nas, 0),
            candidate("http@1", "http_down", &nas, 1),
        ];
        let mut off = rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Device);
        off.enabled = false;
        assert_eq!(correlate(&with(vec![off]), &candidates), vec![None, None]);

        let mut empty = rule(1, &["ups_on_battery"], &[], CorrelationScope::Device);
        empty.symptom = ChannelMatcher::default();
        assert_eq!(correlate(&with(vec![empty]), &candidates), vec![None, None]);
    }

    #[test]
    fn en_mode_msp_une_cause_ne_fait_pas_taire_un_autre_client() {
        let a = node(1, &[("site", "dc1")]);
        let b = node(2, &[("site", "dc1")]);
        let candidates =
            [candidate("ups@1", "ups_on_battery", &a, 0), candidate("http@2", "http_down", &b, 1)];
        let correlation = Correlations {
            rules: vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Site)],
            clients: HashMap::from([(1, 10), (2, 20)]),
        };
        assert_eq!(correlate(&correlation, &candidates), vec![None, None]);
    }

    #[test]
    fn la_cause_la_plus_ancienne_est_choisie_et_l_ordre_des_donnees_n_y_change_rien() {
        let nas = node(1, &[]);
        let forward = [
            candidate("ups-b@1", "ups_on_battery", &nas, 2),
            candidate("ups-a@1", "ups_on_battery", &nas, 1),
            candidate("http@1", "http_down", &nas, 3),
        ];
        let correlation =
            with(vec![rule(1, &["ups_on_battery"], &["http_down"], CorrelationScope::Device)]);
        assert_eq!(
            correlate(&correlation, &forward),
            vec![None, None, Some(Link { cause: 1, rule_id: 1 })]
        );
        let mut backward = forward.clone();
        backward.reverse();
        assert_eq!(
            correlate(&correlation, &backward),
            vec![Some(Link { cause: 1, rule_id: 1 }), None, None]
        );
    }

    #[test]
    fn la_regle_se_relit_telle_qu_elle_a_ete_ecrite() {
        let correlation = rule(
            3,
            &["ups_on_battery"],
            &["http_down"],
            CorrelationScope::Tag { key: "rack".into() },
        );
        let json = serde_json::to_string(&correlation).expect("serialisable");
        assert!(json.contains("\"kind\":\"tag\""), "{json}");
        let back: CorrelationRule = serde_json::from_str(&json).expect("readable");
        assert_eq!(back, correlation);
    }

    fn held_rule(hold_secs: u32) -> Correlations {
        let mut correlation = rule(1, &["host_down"], &["http_down"], CorrelationScope::Device);
        correlation.hold_secs = hold_secs;
        with(vec![correlation])
    }

    fn firing<'a>(
        fingerprint: &'a str,
        rule_uid: &'a str,
        target: &'a TargetNode,
        minutes: i64,
    ) -> Candidate<'a> {
        let mut alert = candidate(fingerprint, rule_uid, target, minutes);
        alert.unannounced_since = Some(at(minutes));
        alert
    }

    #[test]
    fn un_symptome_sans_cause_est_retenu_le_temps_demande() {
        let web = node(1, &[]);
        let candidates = [firing("http@1", "http_down", &web, 0)];
        let correlations = held_rule(120);
        let links = correlate(&correlations, &candidates);
        assert_eq!(links, vec![None]);
        assert_eq!(
            holds(&correlations, &candidates, &links, at(1)),
            vec![Some(Hold { rule_id: 1, until: at(2) })]
        );
        // La retenue écoulée, il parle.
        assert_eq!(holds(&correlations, &candidates, &links, at(2)), vec![None]);
        // Sans retenue (le défaut), rien n'attend.
        assert_eq!(holds(&held_rule(0), &candidates, &links, at(1)), vec![None]);
    }

    #[test]
    fn la_retenue_ne_vise_que_les_symptomes_pas_encore_annonces_et_sans_cause() {
        let web = node(1, &[]);
        let correlations = held_rule(300);
        let now = at(1);

        // Rattaché à sa cause : plus rien à attendre, et la cause n'attend pas.
        let candidates =
            [firing("http@1", "http_down", &web, 0), firing("down@1", "host_down", &web, 1)];
        let links = correlate(&correlations, &candidates);
        assert_eq!(links, vec![Some(Link { cause: 1, rule_id: 1 }), None]);
        assert_eq!(holds(&correlations, &candidates, &links, now), vec![None, None]);

        // Déjà annoncé, en attente (`for`), en apprentissage, supprimé par la
        // topologie, sans équipement, ou désigné par aucune règle : jamais retenu.
        let announced = candidate("http@1", "http_down", &web, 0);
        let mut learning = firing("http@1", "http_down", &web, 0);
        learning.learning = true;
        let mut behind = firing("http@1", "http_down", &web, 0);
        behind.suppressed = true;
        let mut orphan = firing("http@1", "http_down", &web, 0);
        orphan.target = None;
        let other = firing("disk@1", "disk_full", &web, 0);
        for alone in [announced, learning, behind, orphan, other] {
            let candidates = [alone];
            let links = correlate(&correlations, &candidates);
            assert_eq!(holds(&correlations, &candidates, &links, now), vec![None]);
        }

        // Une alerte que la règle pourrait aussi désigner comme cause n'attend
        // pas : elle serait la première à parler.
        let mut both = rule(1, &["http_down"], &["http_down"], CorrelationScope::Device);
        both.hold_secs = 300;
        let candidates = [firing("http@1", "http_down", &web, 0)];
        let both = with(vec![both]);
        let links = correlate(&both, &candidates);
        assert_eq!(holds(&both, &candidates, &links, now), vec![None]);
    }

    #[test]
    fn une_regle_desactivee_ou_sans_cle_de_perimetre_ne_retient_rien() {
        let web = node(1, &[]);
        let candidates = [firing("http@1", "http_down", &web, 0)];
        let mut off = rule(1, &["host_down"], &["http_down"], CorrelationScope::Device);
        off.hold_secs = 300;
        off.enabled = false;
        let off = with(vec![off]);
        assert_eq!(holds(&off, &candidates, &[None], at(1)), vec![None]);

        // Périmètre par étiquette : sans l'étiquette, aucun incident possible.
        let scope = CorrelationScope::Tag { key: "rack".into() };
        let mut rack = rule(1, &["host_down"], &["http_down"], scope);
        rack.hold_secs = 300;
        let rack = with(vec![rack]);
        assert_eq!(holds(&rack, &candidates, &[None], at(1)), vec![None]);
    }

    #[test]
    fn la_retenue_est_bornee_a_dix_minutes() {
        let web = node(1, &[]);
        let candidates = [firing("http@1", "http_down", &web, 0)];
        let correlations = held_rule(3_600);
        assert_eq!(
            holds(&correlations, &candidates, &[None], at(1)),
            vec![Some(Hold { rule_id: 1, until: at(10) })]
        );
        assert_eq!(holds(&correlations, &candidates, &[None], at(10)), vec![None]);
    }
}
