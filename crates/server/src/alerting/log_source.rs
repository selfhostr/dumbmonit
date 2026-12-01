//! Règles « motif de journal » : le nombre de lignes qui répondent à un filtre
//! LogsQL, compté par VictoriaLogs sur une fenêtre glissante.
//!
//! [`EngineSource`] réunit les deux sources du moteur : VictoriaMetrics pour les
//! requêtes de métriques, VictoriaLogs (quand le magasin embarqué tourne) pour
//! les motifs. Le résultat prend la forme d'une série ordinaire, `target`
//! portant l'identifiant de la cible : la machine à états, la suppression par
//! dépendance, les silences et les notifications s'appliquent sans changement.

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, bail};
use async_trait::async_trait;

use crate::alerting::model::{LogGroupBy, MAX_LOG_WINDOW_SECS, MIN_LOG_WINDOW_SECS};
use crate::alerting::source::{MetricSource, SeriesPoint, SeriesRange};
use crate::tsdb::Victoria;

/// Nom de la série produite.
pub const SERIES_NAME: &str = "dumbmonit_log_matches";

/// Valeurs distinctes de la clé de dédoublonnage gardées par fenêtre, les plus
/// fréquentes d'abord : au-delà, une rafale de messages tous différents
/// ouvrirait des centaines d'alertes.
pub const MAX_GROUPS: usize = 50;

/// Longueur maximale de la valeur d'une clé recopiée en étiquette (un message
/// de journal peut être long).
const MAX_KEY_CHARS: usize = 200;

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap_or_default()
});

pub struct EngineSource<'a> {
    metrics: &'a Victoria,
    logs_url: Option<String>,
}

impl<'a> EngineSource<'a> {
    pub fn new(metrics: &'a Victoria, logs_url: Option<String>) -> Self {
        Self { metrics, logs_url }
    }
}

#[async_trait]
impl MetricSource for EngineSource<'_> {
    async fn instant(&self, query: &str) -> Result<Vec<SeriesPoint>> {
        self.metrics.instant(query).await
    }

    async fn range(
        &self,
        query: &str,
        start_s: i64,
        end_s: i64,
        step_secs: u64,
        filter: Option<&str>,
    ) -> Result<Vec<SeriesRange>> {
        self.metrics.range(query, start_s, end_s, step_secs, filter).await
    }

    async fn log_matches(
        &self,
        query: &str,
        window_secs: u64,
        per_target: bool,
        group_by: LogGroupBy,
    ) -> Result<Vec<SeriesPoint>> {
        let Some(base) = &self.logs_url else {
            bail!("the log store is off: turn it on in Settings > System");
        };
        let logsql =
            match_query(query, window_secs, per_target, group_by).map_err(anyhow::Error::msg)?;
        let response = CLIENT
            .post(format!("{base}/select/logsql/query"))
            .form(&[("query", logsql.as_str())])
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            bail!("the log store answered {status}: {}", text.trim());
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        Ok(parse_counts(&text, per_target, group_by, now_ms))
    }
}

/// La requête LogsQL qui compte les lignes d'un filtre sur la fenêtre écoulée,
/// par cible et, quand la règle en a une, par valeur de sa clé de
/// dédoublonnage (les [`MAX_GROUPS`] plus fréquentes).
pub fn match_query(
    user: &str,
    window_secs: u64,
    per_target: bool,
    group_by: LogGroupBy,
) -> Result<String, String> {
    let user = user.trim();
    if user.is_empty() {
        return Err("The log filter is required: without it, the rule watches nothing.".into());
    }
    if crate::logs::central::has_pipe(user) {
        return Err("Only filters are accepted: remove the `|` pipes from the query.".into());
    }
    let window = window_secs.clamp(MIN_LOG_WINDOW_SECS, MAX_LOG_WINDOW_SECS);
    let stats = match (per_target, group_by.field()) {
        (true, None) => "stats by (target) count() as matches".to_string(),
        (false, None) => "stats count() as matches".to_string(),
        (true, Some(field)) => format!(
            "stats by (target, {field}) count() as matches | sort by (matches desc) \
             | limit {MAX_GROUPS}"
        ),
        (false, Some(field)) => format!(
            "stats by ({field}) count() as matches | sort by (matches desc) | limit {MAX_GROUPS}"
        ),
    };
    Ok(format!("_time:{window}s ({user}) | {stats}"))
}

/// Points issus de la réponse de VictoriaLogs (une ligne JSON par groupe).
pub fn parse_counts(
    text: &str,
    per_target: bool,
    group_by: LogGroupBy,
    now_ms: i64,
) -> Vec<SeriesPoint> {
    let grouped = group_by.field().zip(group_by.label());
    let mut points = Vec::new();
    let mut total = 0.0;
    for line in text.lines() {
        let Ok(object) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(line)
        else {
            continue;
        };
        let count = object
            .get("matches")
            .and_then(|value| {
                value.as_str().map(str::to_string).or_else(|| Some(value.to_string()))
            })
            .and_then(|raw| raw.parse::<f64>().ok())
            .unwrap_or(0.0);
        total += count;
        if !per_target && grouped.is_none() {
            continue;
        }
        let mut labels = BTreeMap::new();
        labels.insert("__name__".to_string(), SERIES_NAME.to_string());
        if per_target {
            let target = object.get("target").and_then(|v| v.as_str()).unwrap_or("");
            if !target.is_empty() {
                labels.insert("target".to_string(), target.to_string());
            }
        }
        if let Some((field, label)) = grouped {
            let key = object.get(field).and_then(|v| v.as_str()).unwrap_or("");
            let key: String = key.chars().take(MAX_KEY_CHARS).collect();
            labels.insert(label.to_string(), key);
        }
        points.push(SeriesPoint { labels, value: count, ts_ms: now_ms });
    }
    if !per_target && grouped.is_none() {
        let labels = BTreeMap::from([("__name__".to_string(), SERIES_NAME.to_string())]);
        points.push(SeriesPoint { labels, value: total, ts_ms: now_ms });
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_counts_the_filter_over_the_window() {
        let none = LogGroupBy::None;
        let filter = "service:=syslog \"Failed password\"";
        let per_target = match_query(filter, 300, true, none).unwrap();
        assert_eq!(
            per_target,
            "_time:300s (service:=syslog \"Failed password\") | stats by (target) count() as matches"
        );
        assert!(match_query("x", 5, false, none).unwrap().starts_with("_time:60s "));
        assert!(match_query("x", 10_000_000, false, none).unwrap().starts_with("_time:86400s "));
        assert!(match_query("  ", 300, true, none).is_err());
        assert!(match_query("error | stats count()", 300, true, none).is_err());
    }

    #[test]
    fn counts_become_one_series_per_target() {
        let text = "{\"target\":\"12\",\"matches\":\"5\"}\n{\"target\":\"\",\"matches\":\"2\"}\n";
        let points = parse_counts(text, true, LogGroupBy::None, 7);
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].labels["target"], "12");
        assert_eq!(points[0].value, 5.0);
        assert!(!points[1].labels.contains_key("target"));
        assert_eq!(points[0].labels["__name__"], SERIES_NAME);
    }

    #[test]
    fn a_global_rule_always_yields_one_point() {
        let points = parse_counts("{\"matches\":\"3\"}\n", false, LogGroupBy::None, 1);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].value, 3.0);
        let empty = parse_counts("", false, LogGroupBy::None, 1);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].value, 0.0);
        assert!(parse_counts("", true, LogGroupBy::None, 1).is_empty());
    }

    #[test]
    fn a_dedup_key_gives_one_series_per_distinct_value() {
        let query = match_query("service:=trap", 600, true, LogGroupBy::TrapOid).unwrap();
        assert_eq!(
            query,
            "_time:600s (service:=trap) | stats by (target, trap_oid) count() as matches \
             | sort by (matches desc) | limit 50"
        );
        let global = match_query("error", 600, false, LogGroupBy::Message).unwrap();
        assert!(global.contains("| stats by (_msg) count() as matches"), "{global}");

        let text = "{\"target\":\"3\",\"trap_oid\":\"1.3.6.1.6.3.1.1.5.3\",\"matches\":\"4\"}\n\
                    {\"target\":\"3\",\"trap_oid\":\"1.3.6.1.6.3.1.1.5.5\",\"matches\":\"1\"}\n";
        let points = parse_counts(text, true, LogGroupBy::TrapOid, 9);
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].labels["trap_oid"], "1.3.6.1.6.3.1.1.5.3");
        assert_eq!(points[0].labels["target"], "3");
        assert_eq!(points[1].value, 1.0);

        let text = "{\"_msg\":\"disk full\",\"matches\":2}\n";
        let messages = parse_counts(text, false, LogGroupBy::Message, 9);
        assert_eq!(messages.len(), 1, "no total point once grouped");
        assert_eq!(messages[0].labels["message"], "disk full");
        assert!(!messages[0].labels.contains_key("target"));
    }
}
