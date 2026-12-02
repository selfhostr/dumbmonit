//! Conditions guidées : « plus de données depuis X », « a changé », « N
//! occurrences en X minutes », « au-dessus de X pendant Y », combinables en ET /
//! OU, que l'éditeur de règle traduit en une règle ordinaire.
//!
//! Une condition guidée ne crée pas un nouveau type de règle : [`Guided::compile`]
//! rend la requête MetricsQL, l'opérateur, le seuil et la durée `for` d'une règle
//! de seuil classique. Le mode expert reste intact (on peut toujours éditer la
//! requête à la main) ; la condition d'origine est gardée avec la règle pour que
//! l'éditeur la rouvre en mode guidé.
//!
//! Les conditions d'une combinaison sont appariées par équipement (`on (target)`) :
//! « le disque est plein ET le service est arrêté » ne vaut que pour le même
//! équipement.

use serde::{Deserialize, Serialize};

use crate::calculated::{self, MAX_WINDOW_SECS, MIN_WINDOW_SECS};
use crate::model::Operator;

/// Profondeur maximale d'une combinaison.
pub const MAX_DEPTH: usize = 3;
/// Conditions simples au plus dans une règle.
pub const MAX_LEAVES: usize = 10;
/// Durée de maintien maximale d'une condition de seuil, en secondes (sept jours).
pub const MAX_HOLD_SECS: u64 = 7 * 86_400;
/// Plus grand nombre d'occurrences ou de changements demandé.
pub const MAX_OCCURRENCES: u32 = 10_000;
/// Mémoire minimale d'une série pour « plus de données » : une série qui n'a
/// rien écrit depuis plus longtemps que cela n'existe plus pour la requête.
const MIN_LOOKBACK_SECS: u64 = 7 * 86_400;
/// Pas du comptage d'occurrences : une évaluation par minute.
const COUNT_STEP: &str = "1m";

/// Comparaison d'une mesure à une valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp {
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = "==")]
    Eq,
    #[serde(rename = "!=")]
    Ne,
}

impl Cmp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Eq => "==",
            Self::Ne => "!=",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Gt => "above",
            Self::Ge => "at or above",
            Self::Lt => "below",
            Self::Le => "at or below",
            Self::Eq => "equal to",
            Self::Ne => "different from",
        }
    }

    /// L'opérateur d'une règle de seuil, quand elle sait le porter.
    fn operator(self) -> Option<Operator> {
        match self {
            Self::Gt => Some(Operator::Gt),
            Self::Ge => Some(Operator::Ge),
            Self::Lt => Some(Operator::Lt),
            Self::Le => Some(Operator::Le),
            Self::Eq | Self::Ne => None,
        }
    }
}

fn one() -> u32 {
    1
}

/// Une condition guidée.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Guided {
    /// `metric` franchit `value`, et le reste pendant `for_secs` (0 : tout de suite).
    Threshold {
        metric: String,
        operator: Cmp,
        value: f64,
        #[serde(default)]
        for_secs: u64,
    },
    /// Aucune donnée reçue depuis `window_secs` pour une série qui en envoyait.
    NoData { metric: String, window_secs: u64 },
    /// La valeur a changé au moins `min_changes` fois sur `window_secs`.
    Changed {
        metric: String,
        window_secs: u64,
        #[serde(default = "one")]
        min_changes: u32,
    },
    /// La mesure a franchi `value` au moins `min_count` fois (minutes, au pas
    /// d'une minute) sur `window_secs`.
    Count { metric: String, operator: Cmp, value: f64, window_secs: u64, min_count: u32 },
    /// Toutes ces conditions à la fois (ET).
    All { conditions: Vec<Guided> },
    /// L'une de ces conditions au moins (OU).
    Any { conditions: Vec<Guided> },
}

/// La règle ordinaire qui réalise une condition guidée.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Compiled {
    pub query: String,
    pub operator: Operator,
    pub threshold: f64,
    pub for_secs: u64,
    /// La condition, en une phrase anglaise.
    pub summary: String,
}

/// Un nombre dans une expression : entier quand il l'est.
fn num(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// « 5 minutes », « 1 hour », « 90 seconds ».
fn human(secs: u64) -> String {
    let (n, unit) = if secs >= 86_400 && secs.is_multiple_of(86_400) {
        (secs / 86_400, "day")
    } else if secs >= 3_600 && secs.is_multiple_of(3_600) {
        (secs / 3_600, "hour")
    } else if secs >= 60 && secs.is_multiple_of(60) {
        (secs / 60, "minute")
    } else {
        (secs, "second")
    };
    if n == 1 { format!("{n} {unit}") } else { format!("{n} {unit}s") }
}

/// Mémoire de la requête « plus de données » : sept jours au moins, deux fois la
/// fenêtre au besoin.
fn lookback(window_secs: u64) -> u64 {
    MIN_LOOKBACK_SECS.max(window_secs.saturating_mul(2))
}

impl Guided {
    /// Traduit la condition en règle ordinaire, ou dit ce qui ne va pas.
    pub fn compile(&self) -> Result<Compiled, String> {
        let mut leaves = 0;
        self.check(1, &mut leaves)?;
        match self {
            Self::All { conditions } | Self::Any { conditions } if conditions.len() == 1 => {
                return conditions[0].compile();
            }
            _ => {}
        }
        if let Some(native) = self.native()? {
            return Ok(native);
        }
        Ok(Compiled {
            query: format!("clamp({}, 1, 1)", self.boolean()?),
            operator: Operator::Ge,
            threshold: 1.0,
            for_secs: 0,
            summary: self.summary(),
        })
    }

    /// Les contrôles de forme : profondeur, nombre de conditions, bornes.
    fn check(&self, depth: usize, leaves: &mut usize) -> Result<(), String> {
        match self {
            Self::Threshold { metric, operator, value, for_secs } => {
                *leaves += 1;
                calculated::selector(metric)?;
                if !value.is_finite() {
                    return Err("The value must be a finite number.".to_string());
                }
                if *for_secs > MAX_HOLD_SECS {
                    return Err("The hold duration cannot exceed 7 days.".to_string());
                }
                if *for_secs > 0 && matches!(operator, Cmp::Eq | Cmp::Ne) {
                    return Err(
                        "A hold duration needs a comparison such as above or below.".to_string()
                    );
                }
            }
            Self::NoData { metric, window_secs } => {
                *leaves += 1;
                calculated::selector(metric)?;
                window(*window_secs)?;
            }
            Self::Changed { metric, window_secs, min_changes } => {
                *leaves += 1;
                calculated::selector(metric)?;
                window(*window_secs)?;
                occurrences(*min_changes)?;
            }
            Self::Count { metric, value, window_secs, min_count, .. } => {
                *leaves += 1;
                calculated::selector(metric)?;
                if !value.is_finite() {
                    return Err("The value must be a finite number.".to_string());
                }
                window(*window_secs)?;
                occurrences(*min_count)?;
            }
            Self::All { conditions } | Self::Any { conditions } => {
                if conditions.is_empty() {
                    return Err("A combination needs at least one condition.".to_string());
                }
                if depth >= MAX_DEPTH {
                    return Err(format!(
                        "Combinations cannot be nested more than {} deep.",
                        MAX_DEPTH - 1
                    ));
                }
                for condition in conditions {
                    condition.check(depth + 1, leaves)?;
                }
            }
        }
        if *leaves > MAX_LEAVES {
            return Err(format!("A rule can combine at most {MAX_LEAVES} conditions."));
        }
        Ok(())
    }

    /// La règle de seuil directe d'une condition simple, quand elle existe.
    fn native(&self) -> Result<Option<Compiled>, String> {
        Ok(match self {
            Self::Threshold { metric, operator, value, for_secs } => {
                let Some(op) = operator.operator() else { return Ok(None) };
                Some(Compiled {
                    query: calculated::selector(metric)?,
                    operator: op,
                    threshold: *value,
                    for_secs: *for_secs,
                    summary: self.summary(),
                })
            }
            Self::NoData { metric, window_secs } => Some(Compiled {
                query: format!(
                    "time() - tlast_over_time({}[{}])",
                    calculated::selector(metric)?,
                    calculated::duration(lookback(*window_secs))
                ),
                operator: Operator::Gt,
                threshold: *window_secs as f64,
                for_secs: 0,
                summary: self.summary(),
            }),
            Self::Changed { metric, window_secs, min_changes } => Some(Compiled {
                query: format!(
                    "changes({}[{}])",
                    calculated::selector(metric)?,
                    calculated::duration(*window_secs)
                ),
                operator: Operator::Ge,
                threshold: f64::from(*min_changes),
                for_secs: 0,
                summary: self.summary(),
            }),
            Self::Count { metric, operator, value, window_secs, min_count } => Some(Compiled {
                query: format!(
                    "count_over_time(({} {} {})[{}:{COUNT_STEP}])",
                    calculated::selector(metric)?,
                    operator.as_str(),
                    num(*value),
                    calculated::duration(*window_secs)
                ),
                operator: Operator::Ge,
                threshold: f64::from(*min_count),
                for_secs: 0,
                summary: self.summary(),
            }),
            Self::All { .. } | Self::Any { .. } => None,
        })
    }

    /// La condition sous forme filtrante : « la série existe quand c'est vrai ».
    /// La durée de maintien d'un seuil entre dans l'expression : la durée `for`
    /// de la règle ne pourrait servir qu'à une seule condition d'une combinaison.
    fn boolean(&self) -> Result<String, String> {
        Ok(match self {
            Self::Threshold { metric, operator, value, for_secs } => {
                let metric = calculated::selector(metric)?;
                let held = match (*for_secs, operator) {
                    (0, _) => metric,
                    (secs, Cmp::Gt | Cmp::Ge) => {
                        format!("min_over_time({metric}[{}])", calculated::duration(secs))
                    }
                    (secs, _) => {
                        format!("max_over_time({metric}[{}])", calculated::duration(secs))
                    }
                };
                format!("({held} {} {})", operator.as_str(), num(*value))
            }
            Self::NoData { .. } | Self::Changed { .. } | Self::Count { .. } => {
                let native = self.native()?.ok_or("The condition cannot be combined.")?;
                format!("({} {} {})", native.query, native.operator, num(native.threshold))
            }
            Self::All { conditions } => join(conditions, " and on (target) ")?,
            Self::Any { conditions } => join(conditions, " or ")?,
        })
    }

    fn summary(&self) -> String {
        match self {
            Self::Threshold { metric, operator, value, for_secs } => {
                let hold = if *for_secs > 0 {
                    format!(" for {}", human(*for_secs))
                } else {
                    String::new()
                };
                format!("{} is {} {}{hold}", metric.trim(), operator.words(), num(*value))
            }
            Self::NoData { metric, window_secs } => {
                format!("no data from {} for {}", metric.trim(), human(*window_secs))
            }
            Self::Changed { metric, window_secs, min_changes } => {
                let times = if *min_changes == 1 {
                    "changed".to_string()
                } else {
                    format!("changed at least {min_changes} times")
                };
                format!("{} {times} in {}", metric.trim(), human(*window_secs))
            }
            Self::Count { metric, operator, value, window_secs, min_count } => format!(
                "{} was {} {} at least {min_count} {} in {}",
                metric.trim(),
                operator.words(),
                num(*value),
                if *min_count == 1 { "time" } else { "times" },
                human(*window_secs)
            ),
            Self::All { conditions } => {
                let parts: Vec<String> = conditions.iter().map(Self::summary).collect();
                format!("({})", parts.join(") and ("))
            }
            Self::Any { conditions } => {
                let parts: Vec<String> = conditions.iter().map(Self::summary).collect();
                format!("({})", parts.join(") or ("))
            }
        }
    }
}

fn join(conditions: &[Guided], glue: &str) -> Result<String, String> {
    let parts: Result<Vec<String>, String> =
        conditions.iter().map(|condition| condition.boolean()).collect();
    Ok(format!("({})", parts?.join(glue)))
}

fn window(secs: u64) -> Result<(), String> {
    if (MIN_WINDOW_SECS..=MAX_WINDOW_SECS).contains(&secs) {
        Ok(())
    } else {
        Err(format!(
            "The window must be between {MIN_WINDOW_SECS} seconds and {} days.",
            MAX_WINDOW_SECS / 86_400
        ))
    }
}

fn occurrences(n: u32) -> Result<(), String> {
    if (1..=MAX_OCCURRENCES).contains(&n) {
        Ok(())
    } else {
        Err(format!("The number of occurrences must be between 1 and {MAX_OCCURRENCES}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(metric: &str, value: f64) -> Guided {
        Guided::Threshold { metric: metric.into(), operator: Cmp::Gt, value, for_secs: 0 }
    }

    #[test]
    fn un_seuil_tenu_devient_une_regle_de_seuil_avec_sa_duree() {
        let guided = Guided::Threshold {
            metric: "dumbmonit_cpu_usage_percent".into(),
            operator: Cmp::Gt,
            value: 90.0,
            for_secs: 300,
        };
        let rule = guided.compile().unwrap();
        assert_eq!(rule.query, "dumbmonit_cpu_usage_percent");
        assert_eq!(rule.operator, Operator::Gt);
        assert_eq!(rule.threshold, 90.0);
        assert_eq!(rule.for_secs, 300);
        assert_eq!(rule.summary, "dumbmonit_cpu_usage_percent is above 90 for 5 minutes");
    }

    #[test]
    fn plus_de_donnees_mesure_l_age_du_dernier_point() {
        let rule = Guided::NoData { metric: "dumbmonit_up{target=\"3\"}".into(), window_secs: 600 }
            .compile()
            .unwrap();
        assert_eq!(rule.query, "time() - tlast_over_time(dumbmonit_up{target=\"3\"}[7d])");
        assert_eq!(rule.operator, Operator::Gt);
        assert_eq!(rule.threshold, 600.0);
        assert_eq!(rule.summary, "no data from dumbmonit_up{target=\"3\"} for 10 minutes");
        // Une longue fenêtre élargit la mémoire de la requête.
        let long =
            Guided::NoData { metric: "m".into(), window_secs: 5 * 86_400 }.compile().unwrap();
        assert_eq!(long.query, "time() - tlast_over_time(m[10d])");
    }

    #[test]
    fn a_change_compte_les_changements() {
        let rule = Guided::Changed { metric: "version".into(), window_secs: 3600, min_changes: 1 }
            .compile()
            .unwrap();
        assert_eq!(rule.query, "changes(version[1h])");
        assert_eq!((rule.operator, rule.threshold), (Operator::Ge, 1.0));
        assert_eq!(rule.summary, "version changed in 1 hour");
    }

    #[test]
    fn un_compte_d_occurrences_filtre_puis_compte_a_la_minute() {
        let rule = Guided::Count {
            metric: "errors".into(),
            operator: Cmp::Gt,
            value: 0.5,
            window_secs: 1800,
            min_count: 3,
        }
        .compile()
        .unwrap();
        assert_eq!(rule.query, "count_over_time((errors > 0.5)[30m:1m])");
        assert_eq!((rule.operator, rule.threshold), (Operator::Ge, 3.0));
        assert_eq!(rule.summary, "errors was above 0.5 at least 3 times in 30 minutes");
    }

    #[test]
    fn et_apparie_par_equipement_et_ou_laisse_passer_l_un_ou_l_autre() {
        let both =
            Guided::All { conditions: vec![leaf("a", 1.0), leaf("b", 2.0)] }.compile().unwrap();
        assert_eq!(both.query, "clamp(((a > 1) and on (target) (b > 2)), 1, 1)");
        assert_eq!((both.operator, both.threshold, both.for_secs), (Operator::Ge, 1.0, 0));
        assert_eq!(both.summary, "(a is above 1) and (b is above 2)");

        let either =
            Guided::Any { conditions: vec![leaf("a", 1.0), leaf("b", 2.0)] }.compile().unwrap();
        assert_eq!(either.query, "clamp(((a > 1) or (b > 2)), 1, 1)");
    }

    #[test]
    fn dans_une_combinaison_la_duree_de_maintien_entre_dans_l_expression() {
        let held =
            Guided::Threshold { metric: "a".into(), operator: Cmp::Lt, value: 10.0, for_secs: 600 };
        let rule = Guided::Any {
            conditions: vec![held, Guided::NoData { metric: "b".into(), window_secs: 300 }],
        }
        .compile()
        .unwrap();
        assert_eq!(
            rule.query,
            "clamp(((max_over_time(a[10m]) < 10) or \
             (time() - tlast_over_time(b[7d]) > 300)), 1, 1)"
        );
    }

    #[test]
    fn un_groupe_dans_la_regle_garde_ses_parentheses() {
        // « Disque plein ET (service arrêté OU muet) », tel que l'éditeur l'envoie.
        let rule = Guided::All {
            conditions: vec![
                leaf("disk", 95.0),
                Guided::Any {
                    conditions: vec![
                        leaf("down", 0.0),
                        Guided::NoData { metric: "up".into(), window_secs: 600 },
                    ],
                },
            ],
        }
        .compile()
        .unwrap();
        assert_eq!(
            rule.query,
            "clamp(((disk > 95) and on (target) ((down > 0) or \
             (time() - tlast_over_time(up[7d]) > 600))), 1, 1)"
        );
        assert_eq!(
            rule.summary,
            "(disk is above 95) and ((down is above 0) or (no data from up for 10 minutes))"
        );
    }

    #[test]
    fn une_combinaison_d_une_seule_condition_se_reduit_a_cette_condition() {
        let single = Guided::All { conditions: vec![leaf("a", 1.0)] }.compile().unwrap();
        assert_eq!(single.query, "a");
    }

    #[test]
    fn egal_et_different_passent_par_la_forme_filtrante() {
        let rule = Guided::Threshold {
            metric: "state".into(),
            operator: Cmp::Eq,
            value: 2.0,
            for_secs: 0,
        }
        .compile()
        .unwrap();
        assert_eq!(rule.query, "clamp((state == 2), 1, 1)");
        assert_eq!(rule.operator, Operator::Ge);
    }

    #[test]
    fn les_conditions_mal_formees_sont_refusees() {
        let bad_metric = leaf("rate(x[5m])", 1.0);
        assert!(bad_metric.compile().is_err());
        assert!(leaf("m", f64::NAN).compile().is_err());
        assert!(Guided::NoData { metric: "m".into(), window_secs: 5 }.compile().is_err());
        assert!(
            Guided::Count {
                metric: "m".into(),
                operator: Cmp::Gt,
                value: 1.0,
                window_secs: 600,
                min_count: 0
            }
            .compile()
            .is_err()
        );
        assert!(Guided::All { conditions: Vec::new() }.compile().is_err());
        let many = Guided::All { conditions: (0..11).map(|i| leaf("m", f64::from(i))).collect() };
        assert!(many.compile().is_err());
        let mut deep = leaf("m", 1.0);
        for _ in 0..MAX_DEPTH {
            deep = Guided::All { conditions: vec![deep, leaf("n", 1.0)] };
        }
        assert!(deep.compile().is_err());
        let held_eq =
            Guided::Threshold { metric: "m".into(), operator: Cmp::Ne, value: 1.0, for_secs: 60 };
        assert!(held_eq.compile().is_err());
    }

    #[test]
    fn la_forme_json_est_celle_de_l_editeur() {
        let guided: Guided = serde_json::from_value(json!({
            "type": "all",
            "conditions": [
                { "type": "threshold", "metric": "a", "operator": ">=", "value": 5, "for_secs": 120 },
                { "type": "changed", "metric": "b", "window_secs": 600 }
            ]
        }))
        .unwrap();
        let Guided::All { conditions } = &guided else { panic!("une combinaison était attendue") };
        assert_eq!(conditions.len(), 2);
        assert!(matches!(conditions[1], Guided::Changed { min_changes: 1, .. }));
        let back = serde_json::to_value(&guided).unwrap();
        assert_eq!(serde_json::from_value::<Guided>(back).unwrap(), guided);
    }
}
