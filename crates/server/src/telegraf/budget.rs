//! Plafond de nouvelles séries par jeton de réception.
//!
//! Chaque jeu d'étiquettes distinct est une série de plus dans
//! VictoriaMetrics : un jeton fuité pourrait en créer des millions (une
//! étiquette qui change à chaque ligne) et faire gonfler la base. Le plafond
//! compte, par jeton et par fenêtre de [`WINDOW`], les séries jamais vues
//! récemment ; au-delà de [`MAX_NEW_PER_WINDOW`], la ligne est refusée.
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
}

impl Default for SeriesBudget {
    fn default() -> Self {
        Self::with_limits(MAX_NEW_PER_WINDOW, MAX_KNOWN)
    }
}

impl SeriesBudget {
    pub fn with_limits(max_new: usize, max_known: usize) -> Self {
        Self { hasher: RandomState::new(), tokens: HashMap::new(), known: 0, max_new, max_known }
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
        if unseen > 0
            && (series.new + unseen > self.max_new || self.known + unseen > self.max_known)
        {
            let started = series.rotated.unwrap_or(now);
            let left = WINDOW.saturating_sub(now.duration_since(started));
            return Err(left.as_secs() + 1);
        }
        for key in keys {
            if series.current.contains(key) {
                continue;
            }
            if series.previous.remove(key) {
                // Déjà comptée : elle passe seulement dans la fenêtre en cours.
                series.current.insert(*key);
            } else if series.current.insert(*key) {
                self.known += 1;
            }
        }
        series.new += unseen;
        Ok(())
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
        assert!(budget.admit(2, &[4, 5], start).is_err(), "plafond global");
        assert!(budget.admit(2, &[4], start).is_ok());
        budget.tick(start + WINDOW * 2);
        assert_eq!(budget.known(), 0, "jetons muets oubliés");
        assert!(budget.tokens.is_empty());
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
