//! Métriques calculées : une métrique définie dans l'interface à partir de
//! métriques existantes (rapport, somme, variation, moyenne sur une fenêtre).
//!
//! Aucun moteur de plus : une définition se traduit en expression MetricsQL, que
//! VictoriaMetrics évalue. Une règle d'alerte ou un graphique la cite par son
//! nom (`dumbmonit_calc_<nom>`) ; [`expand`] remplace cette référence par
//! l'expression avant que la requête ne parte. Les entrées d'une définition sont
//! de simples sélecteurs (`nom{étiquette="valeur"}`), jamais des expressions
//! libres : on peut ainsi y ajouter le filtre d'une référence
//! (`dumbmonit_calc_x{target="3"}`) en toute sûreté, et la définition ne peut ni
//! boucler sur elle-même ni cacher autre chose qu'une lecture.

use serde::{Deserialize, Serialize};

/// Préfixe du nom sous lequel une règle ou un graphique cite une métrique calculée.
pub const PREFIX: &str = "dumbmonit_calc_";
/// Longueur maximale du nom d'une métrique calculée (sans le préfixe).
pub const MAX_NAME_LEN: usize = 48;
/// Fenêtre minimale et maximale d'un calcul, en secondes (une minute, quatorze jours).
pub const MIN_WINDOW_SECS: u64 = 60;
pub const MAX_WINDOW_SECS: u64 = 14 * 86_400;
/// Entrées d'une somme, au plus.
pub const MAX_SUM_INPUTS: usize = 10;
/// Étiquettes de regroupement ou d'appariement, au plus.
pub const MAX_LABELS: usize = 10;
/// Longueur maximale d'un sélecteur.
pub const MAX_SELECTOR_LEN: usize = 500;

/// Fonction appliquée à la fenêtre d'une moyenne glissante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowFunction {
    #[default]
    Avg,
    Min,
    Max,
    Sum,
}

impl WindowFunction {
    fn function(self) -> &'static str {
        match self {
            Self::Avg => "avg_over_time",
            Self::Min => "min_over_time",
            Self::Max => "max_over_time",
            Self::Sum => "sum_over_time",
        }
    }
}

/// Ce qu'une métrique calculée calcule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Calculation {
    /// `numerator / denominator`, en pourcentage si `percent`. Les séries
    /// s'apparient sur toutes leurs étiquettes, ou sur `on` quand il est donné.
    Ratio {
        numerator: String,
        denominator: String,
        #[serde(default)]
        percent: bool,
        #[serde(default)]
        on: Option<Vec<String>>,
    },
    /// Somme de plusieurs métriques. Sans `group_by`, les séries s'additionnent
    /// une à une (mêmes étiquettes) ; avec, chaque entrée est d'abord totalisée
    /// par ces étiquettes (liste vide : un seul total).
    Sum {
        inputs: Vec<String>,
        #[serde(default)]
        group_by: Option<Vec<String>>,
    },
    /// Variation sur une fenêtre : `increase` pour un compteur, `delta` pour une jauge.
    Delta {
        metric: String,
        window_secs: u64,
        #[serde(default)]
        counter: bool,
    },
    /// Moyenne (ou minimum, maximum, somme) glissante sur une fenêtre.
    Average {
        metric: String,
        window_secs: u64,
        #[serde(default)]
        function: WindowFunction,
    },
}

/// Un nom de métrique calculée valide : `[a-z][a-z0-9_]*`, 48 caractères au plus.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= MAX_NAME_LEN
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Nom complet sous lequel la métrique se cite dans une requête.
pub fn metric_name(name: &str) -> String {
    format!("{PREFIX}{name}")
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == ':'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == ':'
}

/// Un nom d'étiquette valide.
pub fn valid_label(label: &str) -> bool {
    let mut chars = label.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && label.len() <= 64
        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Position de l'accolade fermante qui suit `chars[open]` (une accolade
/// ouvrante), les guillemets étant respectés.
fn closing_brace(chars: &[char], open: usize) -> Option<usize> {
    let mut i = open + 1;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                if c == '\\' && q != '`' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '}' => return Some(i),
                '{' => return None,
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// Vérifie un sélecteur (`nom` ou `nom{…}`) et le rend nettoyé.
///
/// Une expression, une fonction, une plage ou plusieurs sélecteurs sont refusés :
/// une entrée est une lecture, rien d'autre.
pub fn selector(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("A metric is required.".to_string());
    }
    if text.len() > MAX_SELECTOR_LEN {
        return Err(format!("A metric selector is limited to {MAX_SELECTOR_LEN} characters."));
    }
    if text.chars().any(char::is_control) {
        return Err("A metric selector cannot contain control characters.".to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    if !is_ident_start(chars[0]) {
        return Err(format!("\"{text}\" is not a metric name, e.g. dumbmonit_cpu_usage_percent."));
    }
    let name_end = chars.iter().position(|c| !is_ident_char(*c)).unwrap_or(chars.len());
    if name_end == chars.len() {
        return Ok(text.to_string());
    }
    if chars[name_end] != '{' {
        return Err(format!(
            "\"{text}\" must be a metric name, optionally followed by label filters in braces."
        ));
    }
    match closing_brace(&chars, name_end) {
        Some(close) if close == chars.len() - 1 => Ok(text.to_string()),
        _ => Err(format!("The label filters of \"{text}\" are not closed properly.")),
    }
}

/// Ajoute `filter` (le contenu d'accolades : `target="3"`) à un sélecteur valide.
pub fn with_filter(selector: &str, filter: Option<&str>) -> String {
    let Some(filter) = filter.map(str::trim).filter(|f| !f.is_empty()) else {
        return selector.to_string();
    };
    match selector.find('{') {
        None => format!("{selector}{{{filter}}}"),
        Some(open) => {
            let inner = selector[open + 1..selector.len() - 1].trim();
            let head = &selector[..open];
            if inner.is_empty() {
                format!("{head}{{{filter}}}")
            } else {
                format!("{head}{{{inner},{filter}}}")
            }
        }
    }
}

/// Une durée en MetricsQL : `5m`, `2h`, `3d`, ou `90s`.
pub fn duration(secs: u64) -> String {
    if secs >= 86_400 && secs.is_multiple_of(86_400) {
        format!("{}d", secs / 86_400)
    } else if secs >= 3_600 && secs.is_multiple_of(3_600) {
        format!("{}h", secs / 3_600)
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

pub(crate) fn check_window(secs: u64) -> Result<(), String> {
    if (MIN_WINDOW_SECS..=MAX_WINDOW_SECS).contains(&secs) {
        Ok(())
    } else {
        Err(format!(
            "The window must be between {MIN_WINDOW_SECS} seconds and {} days.",
            MAX_WINDOW_SECS / 86_400
        ))
    }
}

fn check_labels(labels: &[String], what: &str) -> Result<(), String> {
    if labels.len() > MAX_LABELS {
        return Err(format!("At most {MAX_LABELS} labels are allowed in {what}."));
    }
    match labels.iter().find(|label| !valid_label(label)) {
        Some(label) => Err(format!("\"{label}\" is not a valid label name in {what}.")),
        None => Ok(()),
    }
}

fn not_calculated(selector: &str) -> Result<(), String> {
    if selector.contains(PREFIX) {
        Err("A calculated metric cannot be built from another calculated metric.".to_string())
    } else {
        Ok(())
    }
}

impl Calculation {
    /// Refuse une définition mal formée, avec une phrase qui dit pourquoi.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Ratio { numerator, denominator, on, .. } => {
                for part in [numerator, denominator] {
                    not_calculated(&selector(part)?)?;
                }
                check_labels(on.as_deref().unwrap_or_default(), "\"on\"")
            }
            Self::Sum { inputs, group_by } => {
                if !(2..=MAX_SUM_INPUTS).contains(&inputs.len()) {
                    return Err(format!("A sum needs between 2 and {MAX_SUM_INPUTS} metrics."));
                }
                for input in inputs {
                    not_calculated(&selector(input)?)?;
                }
                check_labels(group_by.as_deref().unwrap_or_default(), "\"group_by\"")
            }
            Self::Delta { metric, window_secs, .. }
            | Self::Average { metric, window_secs, .. } => {
                not_calculated(&selector(metric)?)?;
                check_window(*window_secs)
            }
        }
    }

    /// L'expression MetricsQL, après validation. `filter` (le contenu
    /// d'accolades d'une référence, `target="3"`) est ajouté à chaque entrée.
    pub fn expression(&self, filter: Option<&str>) -> Result<String, String> {
        self.validate()?;
        let read = |raw: &str| selector(raw).map(|s| with_filter(&s, filter));
        Ok(match self {
            Self::Ratio { numerator, denominator, percent, on } => {
                let matching = match on.as_deref() {
                    Some(labels) if !labels.is_empty() => format!(" on ({}) ", labels.join(", ")),
                    _ => " ".to_string(),
                };
                let ratio = format!("{} /{matching}{}", read(numerator)?, read(denominator)?);
                if *percent { format!("100 * {ratio}") } else { ratio }
            }
            Self::Sum { inputs, group_by } => {
                let parts: Result<Vec<String>, String> = inputs
                    .iter()
                    .map(|input| -> Result<String, String> {
                        let input = read(input)?;
                        Ok(match group_by {
                            None => input,
                            Some(labels) if labels.is_empty() => format!("sum({input})"),
                            Some(labels) => format!("sum by ({}) ({input})", labels.join(", ")),
                        })
                    })
                    .collect();
                parts?.join(" + ")
            }
            Self::Delta { metric, window_secs, counter } => {
                let function = if *counter { "increase" } else { "delta" };
                format!("{function}({}[{}])", read(metric)?, duration(*window_secs))
            }
            Self::Average { metric, window_secs, function } => {
                format!("{}({}[{}])", function.function(), read(metric)?, duration(*window_secs))
            }
        })
    }
}

/// Remplace dans `query` chaque référence à une métrique calculée par son
/// expression, entre parenthèses. `lookup` rend la définition d'un nom (sans le
/// préfixe). Une référence inconnue ou une définition invalide reste telle
/// quelle : la requête ne rendra simplement aucune série.
///
/// Une plage qui suit la référence (`dumbmonit_calc_x[5m]`) devient une
/// sous-requête (`(…)[5m:]`), seule forme valide pour une expression.
pub fn expand<'a>(query: &str, lookup: impl Fn(&str) -> Option<&'a Calculation>) -> String {
    if !query.contains(PREFIX) {
        return query.to_string();
    }
    let chars: Vec<char> = query.chars().collect();
    let mut out = String::with_capacity(query.len() + 64);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '"' | '\'' | '`') {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && c != '`' {
                    i += 2;
                    continue;
                }
                i += 1;
                if chars[i - 1] == c {
                    break;
                }
            }
            out.extend(&chars[start..i.min(chars.len())]);
        } else if is_ident_start(c) {
            let start = i;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let Some(name) = word.strip_prefix(PREFIX) else {
                out.push_str(&word);
                continue;
            };
            let mut filter = None;
            let mut next = i;
            if chars.get(i) == Some(&'{')
                && let Some(close) = closing_brace(&chars, i)
            {
                filter = Some(chars[i + 1..close].iter().collect::<String>());
                next = close + 1;
            }
            let expression = lookup(name).and_then(|calc| calc.expression(filter.as_deref()).ok());
            let Some(expression) = expression else {
                out.push_str(&word);
                continue;
            };
            i = next;
            out.push('(');
            out.push_str(&expression);
            out.push(')');
            if chars.get(i) == Some(&'[')
                && let Some(end) = chars[i..].iter().position(|c| *c == ']')
            {
                let range: String = chars[i + 1..i + end].iter().collect();
                out.push('[');
                out.push_str(&range);
                if !range.contains(':') {
                    out.push(':');
                }
                out.push(']');
                i += end + 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio() -> Calculation {
        Calculation::Ratio {
            numerator: "dumbmonit_mem_used_bytes".into(),
            denominator: "dumbmonit_mem_total_bytes".into(),
            percent: true,
            on: None,
        }
    }

    #[test]
    fn un_ratio_en_pourcentage_s_ecrit_en_metricsql() {
        assert_eq!(
            ratio().expression(None).unwrap(),
            "100 * dumbmonit_mem_used_bytes / dumbmonit_mem_total_bytes"
        );
    }

    #[test]
    fn un_ratio_peut_s_apparier_sur_des_etiquettes() {
        let calc = Calculation::Ratio {
            numerator: "a{x=\"1\"}".into(),
            denominator: "b".into(),
            percent: false,
            on: Some(vec!["target".into(), "mount".into()]),
        };
        assert_eq!(calc.expression(None).unwrap(), "a{x=\"1\"} / on (target, mount) b");
    }

    #[test]
    fn le_filtre_d_une_reference_s_ajoute_a_chaque_entree() {
        assert_eq!(
            ratio().expression(Some("target=\"3\"")).unwrap(),
            "100 * dumbmonit_mem_used_bytes{target=\"3\"} / dumbmonit_mem_total_bytes{target=\"3\"}"
        );
        assert_eq!(with_filter("m{a=\"b\"}", Some("t=\"1\"")), "m{a=\"b\",t=\"1\"}");
        assert_eq!(with_filter("m{}", Some("t=\"1\"")), "m{t=\"1\"}");
        assert_eq!(with_filter("m", None), "m");
    }

    #[test]
    fn une_somme_s_additionne_ou_se_regroupe() {
        let plain = Calculation::Sum { inputs: vec!["a".into(), "b".into()], group_by: None };
        assert_eq!(plain.expression(None).unwrap(), "a + b");
        let grouped = Calculation::Sum {
            inputs: vec!["a".into(), "b{k=\"v\"}".into()],
            group_by: Some(vec!["target".into()]),
        };
        assert_eq!(
            grouped.expression(None).unwrap(),
            "sum by (target) (a) + sum by (target) (b{k=\"v\"})"
        );
        let total = Calculation::Sum {
            inputs: vec!["a".into(), "b".into()],
            group_by: Some(Vec::new()),
        };
        assert_eq!(total.expression(None).unwrap(), "sum(a) + sum(b)");
    }

    #[test]
    fn une_variation_et_une_moyenne_portent_leur_fenetre() {
        let gauge = Calculation::Delta { metric: "m".into(), window_secs: 3600, counter: false };
        assert_eq!(gauge.expression(None).unwrap(), "delta(m[1h])");
        let counter = Calculation::Delta { metric: "m".into(), window_secs: 90, counter: true };
        assert_eq!(counter.expression(None).unwrap(), "increase(m[90s])");
        let max = Calculation::Average {
            metric: "m".into(),
            window_secs: 86_400,
            function: WindowFunction::Max,
        };
        assert_eq!(max.expression(None).unwrap(), "max_over_time(m[1d])");
    }

    #[test]
    fn les_entrees_douteuses_sont_refusees() {
        for bad in ["", "rate(m[5m])", "a + b", "m[5m]", "m{a=\"b\"", "1abc", "m}{"] {
            assert!(selector(bad).is_err(), "{bad:?} aurait dû être refusé");
        }
        for good in ["m", "ns:m", "m{a=\"b}\"}", "m{a=~\"x|y\",b!=\"z\"}", "  m  "] {
            assert!(selector(good).is_ok(), "{good:?} aurait dû passer");
        }
        let nested = Calculation::Delta {
            metric: "dumbmonit_calc_x".into(),
            window_secs: 300,
            counter: false,
        };
        assert!(nested.validate().is_err());
        let short = Calculation::Delta { metric: "m".into(), window_secs: 10, counter: false };
        assert!(short.validate().is_err());
        let lone = Calculation::Sum { inputs: vec!["a".into()], group_by: None };
        assert!(lone.validate().is_err());
    }

    #[test]
    fn les_noms_valides() {
        assert!(valid_name("mem_ratio"));
        assert!(valid_name("a1"));
        assert!(!valid_name(""));
        assert!(!valid_name("Mem"));
        assert!(!valid_name("1a"));
        assert!(!valid_name("a-b"));
        assert!(!valid_name(&"a".repeat(MAX_NAME_LEN + 1)));
        assert_eq!(metric_name("x"), "dumbmonit_calc_x");
    }

    fn lookup<'a>(name: &str, calc: &'a Calculation) -> Option<&'a Calculation> {
        (name == "mem").then_some(calc)
    }

    #[test]
    fn une_reference_est_remplacee_par_son_expression() {
        let calc = ratio();
        let out = expand("dumbmonit_calc_mem > 90", |n| lookup(n, &calc));
        assert_eq!(
            out,
            "(100 * dumbmonit_mem_used_bytes / dumbmonit_mem_total_bytes) > 90"
        );
    }

    #[test]
    fn une_reference_filtree_transmet_son_filtre_et_une_plage_devient_sous_requete() {
        let calc = ratio();
        let out = expand("max_over_time(dumbmonit_calc_mem{target=\"7\"}[10m])", |n| {
            lookup(n, &calc)
        });
        assert_eq!(
            out,
            "max_over_time((100 * dumbmonit_mem_used_bytes{target=\"7\"} / \
             dumbmonit_mem_total_bytes{target=\"7\"})[10m:])"
        );
        let already = expand("avg_over_time(dumbmonit_calc_mem[1h:5m])", |n| lookup(n, &calc));
        assert!(already.ends_with(")[1h:5m])"), "{already}");
    }

    #[test]
    fn les_references_inconnues_et_les_chaines_restent_intactes() {
        let calc = ratio();
        let query = "dumbmonit_calc_other + label_set(x, \"dumbmonit_calc_mem\", \"1\")";
        assert_eq!(expand(query, |n| lookup(n, &calc)), query);
        // Un nom plus long qui ne fait que contenir le préfixe n'est pas une référence.
        let embedded = "my_dumbmonit_calc_mem";
        assert_eq!(expand(embedded, |n| lookup(n, &calc)), embedded);
        assert_eq!(expand("up == 1", |n| lookup(n, &calc)), "up == 1");
    }
}
