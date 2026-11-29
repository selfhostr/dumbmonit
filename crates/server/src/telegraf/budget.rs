//! Plafond de nouvelles séries par jeton de réception.
//!
//! Chaque jeu d'étiquettes distinct est une série de plus dans
//! VictoriaMetrics : un jeton fuité pourrait en créer des millions (une
//! étiquette qui change à chaque ligne) et faire gonfler la base. Le plafond
//! compte, par jeton et par fenêtre de [`WINDOW`], les séries jamais vues
//! récemment ; au-delà de [`MAX_NEW_PER_WINDOW`], la ligne est refusée.
//!
//! Le plafond global est équitable : quand il est atteint, on oublie d'abord la
//! fenêtre la plus ancienne des autres jetons (leurs séries redeviennent
//! simplement « nouvelles » pour eux) ; un jeton ne peut donc pas en bloquer un
//! autre. Une requête qui échoue sans rien écrire ne consomme rien
//! ([`SeriesBudget::rollback`]).
//!
//! Tout est en mémoire et borné : une série est retenue (une empreinte de
//! 64 bits) tant qu'elle a été vue dans la fenêtre en cours ou la précédente,
//! et [`MAX_KNOWN`] empreintes au plus sont retenues, tous jetons confondus.
//! Après un redémarrage, les séries existantes comptent de nouveau comme
//! nouvelles pendant la première fenêtre.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::time::{Duration, Instant};

use dumbmonit_proto::TargetId;

/// Fenêtre du plafond.
pub const WINDOW: Duration = Duration::from_secs(600);
/// Nouvelles séries par jeton et par fenêtre, au plus. Un hôte Telegraf
/// ordinaire en a quelques centaines : de quoi en accueillir une vingtaine
/// d'un coup sous un même jeton, les suivants à la fenêtre d'après.
pub const MAX_NEW_PER_WINDOW: usize = 10_000;
/// Empreintes retenues au plus, tous jetons confondus (quelques Mio).
pub const MAX_KNOWN: usize = 500_000;

#[derive(Default)]
struct TokenSeries {
    current: HashSet<u64>,
    previous: HashSet<u64>,
    rotated: Option<Instant>,
    new: usize,
}

/// Le plafond de toutes les séries reçues par un routeur.
pub struct SeriesBudget {
    hasher: RandomState,
    tokens: HashMap<i64, TokenSeries>,
    known: usize,
    max_new: usize,
    max_known: usize,
    /// Ce que la requête en cours a ajouté, pour pouvoir l'annuler.
    journal: Vec<Change>,
}

/// Une série ajoutée par la requête en cours.
struct Change {
    token: i64,
    key: u64,
    /// Elle venait de la fenêtre précédente (déjà comptée, pas dans `known`).
    from_previous: bool,
}

impl Default for SeriesBudget {
    fn default() -> Self {
        Self::with_limits(MAX_NEW_PER_WINDOW, MAX_KNOWN)
    }
}

impl SeriesBudget {
    pub fn with_limits(max_new: usize, max_known: usize) -> Self {
        Self {
            hasher: RandomState::new(),
            tokens: HashMap::new(),
            known: 0,
            max_new,
            max_known,
            journal: Vec::new(),
        }
    }

    /// Empreinte d'une série : l'équipement, le nom et les étiquettes.
    pub fn fingerprint(
        &self,
        target: TargetId,
        metric: &str,
        labels: &std::collections::BTreeMap<String, String>,
    ) -> u64 {
        self.hasher.hash_one((target, metric, labels))
    }

    /// Fait tourner les fenêtres échues de tous les jetons. Appelée une fois
    /// par requête : un jeton muet finit par tout oublier.
    pub fn tick(&mut self, now: Instant) {
        self.journal.clear();
        let known = &mut self.known;
        self.tokens.retain(|_, series| {
            rotate(series, now, known);
            !(series.current.is_empty() && series.previous.is_empty() && series.new == 0)
        });
    }

    /// Admet les séries d'une ligne, toutes ou aucune. En cas de refus, les
    /// secondes à attendre avant la prochaine fenêtre.
    pub fn admit(&mut self, token: i64, keys: &[u64], now: Instant) -> Result<(), u64> {
        let series = self.tokens.entry(token).or_default();
        rotate(series, now, &mut self.known);
        let unseen = keys
            .iter()
            .filter(|key| !series.current.contains(key) && !series.previous.contains(key))
            .collect::<HashSet<_>>()
            .len();
        if unseen > 0 && series.new + unseen > self.max_new {
            let started = series.rotated.unwrap_or(now);
            let left = WINDOW.saturating_sub(now.duration_since(started));
            return Err(left.as_secs() + 1);
        }
        if unseen > 0 && self.known + unseen > self.max_known {
            self.make_room(token, unseen);
            if self.known + unseen > self.max_known {
                // Rien d'autre à oublier : le jeton remplit seul le plafond.
                return Err(WINDOW.as_secs());
            }
        }
        let series = self.tokens.entry(token).or_default();
        for key in keys {
            if series.current.contains(key) {
                continue;
            }
            if series.previous.remove(key) {
                // Déjà comptée : elle passe seulement dans la fenêtre en cours.
                series.current.insert(*key);
                self.journal.push(Change { token, key: *key, from_previous: true });
            } else if series.current.insert(*key) {
                self.known += 1;
                self.journal.push(Change { token, key: *key, from_previous: false });
            }
        }
        series.new += unseen;
        Ok(())
    }

    /// Libère de la place en oubliant les fenêtres les plus anciennes des
    /// autres jetons : d'abord les précédentes, puis les courantes.
    fn make_room(&mut self, token: i64, needed: usize) {
        for previous in [true, false] {
            let mut victims: Vec<(Option<Instant>, i64)> = self
                .tokens
                .iter()
                .filter(|(id, _)| **id != token)
                .map(|(id, series)| (series.rotated, *id))
                .collect();
            victims.sort();
            for (_, id) in victims {
                if self.known + needed <= self.max_known {
                    return;
                }
                if let Some(series) = self.tokens.get_mut(&id) {
                    let set = if previous { &mut series.previous } else { &mut series.current };
                    self.known -= set.len();
                    set.clear();
                }
            }
        }
    }

    /// Valide les séries admises par la requête en cours.
    pub fn commit(&mut self) {
        self.journal.clear();
    }

    /// Annule les séries admises par la requête en cours (rien n'a été écrit).
    pub fn rollback(&mut self) {
        for change in std::mem::take(&mut self.journal).into_iter().rev() {
            let Some(series) = self.tokens.get_mut(&change.token) else { continue };
            if series.current.remove(&change.key) {
                if change.from_previous {
                    series.previous.insert(change.key);
                } else {
                    self.known -= 1;
                }
                series.new = series.new.saturating_sub(usize::from(!change.from_previous));
            }
        }
    }

    /// Empreintes retenues, tous jetons confondus.
    pub fn known(&self) -> usize {
        self.known
    }
}

fn rotate(series: &mut TokenSeries, now: Instant, known: &mut usize) {
    let started = *series.rotated.get_or_insert(now);
    let elapsed = now.duration_since(started);
    if elapsed < WINDOW {
        return;
    }
    *known -= series.previous.len();
    series.previous = std::mem::take(&mut series.current);
    if elapsed >= WINDOW * 2 {
        // Muet plus d'une fenêtre entière : la précédente est vide aussi.
        *known -= series.previous.len();
        series.previous.clear();
    }
    series.new = 0;
    series.rotated = Some(now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nouvelles_series_plafonnees_par_fenetre() {
        let mut budget = SeriesBudget::with_limits(3, 100);
        let start = Instant::now();
        assert!(budget.admit(1, &[1, 2], start).is_ok());
        assert!(budget.admit(1, &[1, 2], start).is_ok(), "déjà vues : gratuites");
        let wait = budget.admit(1, &[3, 4], start).unwrap_err();
        assert!(wait > 0 && wait <= WINDOW.as_secs() + 1);
        assert!(budget.admit(1, &[3], start).is_ok());
        assert!(budget.admit(2, &[3, 4, 5], start).is_ok(), "chaque jeton a son plafond");
        // Fenêtre suivante : le compteur repart, les séries connues restent.
        let later = start + WINDOW;
        assert!(budget.admit(1, &[1, 2, 3, 6, 7, 8], later).is_ok());
        assert_eq!(budget.known(), 9);
    }

    #[test]
    fn memoire_bornee_et_oubli() {
        let mut budget = SeriesBudget::with_limits(1_000, 4);
        let start = Instant::now();
        assert!(budget.admit(1, &[1, 2, 3], start).is_ok());
        assert!(budget.admit(2, &[4, 5], start).is_ok(), "le plus ancien est oublié, pas refusé");
        assert!(budget.known() <= 4);
        budget.tick(start + WINDOW * 2);
        assert_eq!(budget.known(), 0, "jetons muets oubliés");
        assert!(budget.tokens.is_empty());
    }

    #[test]
    fn plafond_global_equitable() {
        let mut budget = SeriesBudget::with_limits(1_000, 4);
        let start = Instant::now();
        assert!(budget.admit(1, &[1, 2, 3, 4], start).is_ok());
        assert!(budget.admit(2, &[10, 11], start).is_ok(), "un jeton ne bloque pas l'autre");
        assert!(budget.known() <= 4);
        // Un jeton seul face au plafond reste refusé.
        assert!(budget.admit(2, &[20, 21, 22, 23, 24], start).is_err());
    }

    #[test]
    fn annulation_ne_compte_rien() {
        let mut budget = SeriesBudget::with_limits(3, 100);
        let start = Instant::now();
        assert!(budget.admit(1, &[1, 2], start).is_ok());
        budget.commit();
        assert!(budget.admit(1, &[3], start).is_ok());
        budget.rollback();
        assert_eq!(budget.known(), 2);
        assert!(budget.admit(1, &[3, 4], start).is_ok(), "le budget a été rendu");
    }

    #[test]
    fn empreinte_stable() {
        let budget = SeriesBudget::default();
        let mut labels = std::collections::BTreeMap::new();
        labels.insert("cpu".to_string(), "0".to_string());
        let a = budget.fingerprint(1, "telegraf_cpu_idle", &labels);
        assert_eq!(a, budget.fingerprint(1, "telegraf_cpu_idle", &labels));
        assert_ne!(a, budget.fingerprint(2, "telegraf_cpu_idle", &labels));
    }
}
