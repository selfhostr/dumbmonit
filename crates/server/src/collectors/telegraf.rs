//! Collecteur « telegraf » : l'équipement qui reçoit les séries d'un hôte
//! Telegraf (`POST /api/telegraf/write`, voir `api/telegraf.rs`).
//!
//! Comme « otlp », `probe` n'interroge rien : il publie l'activité de la
//! réception. Son adresse est le nom d'hôte que Telegraf envoie dans
//! l'étiquette `host` ; c'est elle qui rattache les lignes reçues.
//!
//! Après un redémarrage du serveur, rien n'est publié jusqu'au premier envoi et
//! la sonde reste en succès. Ensuite, un hôte muet plus de trois périodes
//! (une minute au moins) est signalé injoignable.
//!
//! Ces séries ne portent pas le préfixe `telegraf_`, réservé aux séries reçues.
//!
//! | Métrique | Sens |
//! |---|---|
//! | `ingest_telegraf_last_receive_seconds` | Âge du dernier envoi accepté. |
//! | `ingest_telegraf_lines_total` | Lignes écrites depuis le démarrage. |

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dumbmonit_proto::{Collector, MetricKind, ProbeError, Sample, Target, TargetId};

/// Type de cible, tel qu'enregistré dans `Target::kind`.
pub const KIND: &str = dumbmonit_pack::import::telegraf::HOST_KIND;

struct Activity {
    last: Instant,
    lines: u64,
}

static ACTIVITY: LazyLock<Mutex<HashMap<TargetId, Activity>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Note des lignes écrites sous l'identité de la cible.
pub fn record(target: TargetId, lines: usize) {
    let mut map = ACTIVITY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = map.entry(target).or_insert(Activity { last: Instant::now(), lines: 0 });
    entry.last = Instant::now();
    entry.lines += lines as u64;
}

/// Silence toléré avant de dire l'hôte muet.
fn quiet_limit(interval: Duration) -> Duration {
    (interval * 3).max(Duration::from_secs(60))
}

#[derive(Default)]
pub struct TelegrafCollector;

#[async_trait]
impl Collector for TelegrafCollector {
    fn kind(&self) -> &'static str {
        KIND
    }

    async fn probe(&self, target: &Target) -> Result<Vec<Sample>, ProbeError> {
        let (age, lines) = {
            let map = ACTIVITY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(activity) = map.get(&target.id) else { return Ok(Vec::new()) };
            (activity.last.elapsed(), activity.lines)
        };
        if age > quiet_limit(target.interval) {
            return Err(ProbeError::Unreachable(format!(
                "no Telegraf data received for {} s: check that Telegraf runs and that its \
                 host tag is \"{}\"",
                age.as_secs(),
                target.address
            )));
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        Ok(vec![
            Sample::new(
                "ingest_telegraf_last_receive_seconds",
                age.as_secs_f64(),
                MetricKind::Gauge,
                now_ms,
            ),
            Sample::new("ingest_telegraf_lines_total", lines as f64, MetricKind::Counter, now_ms),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: TargetId) -> Target {
        Target {
            id,
            name: "web01".into(),
            address: "web01".into(),
            kind: KIND.into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: Default::default(),
            credential: dumbmonit_proto::Credential::None,
            group_name: String::new(),
            position: 0,
        }
    }

    #[tokio::test]
    async fn rien_avant_le_premier_envoi_puis_l_activite() {
        assert!(TelegrafCollector.probe(&target(988_001)).await.unwrap().is_empty());
        record(988_002, 10);
        record(988_002, 5);
        let samples = TelegrafCollector.probe(&target(988_002)).await.unwrap();
        let value = |name: &str| samples.iter().find(|s| s.metric == name).unwrap().value;
        assert_eq!(value("ingest_telegraf_lines_total"), 15.0);
        assert!(value("ingest_telegraf_last_receive_seconds") < 5.0);
    }

    #[test]
    fn silence_tolere() {
        assert_eq!(quiet_limit(Duration::from_secs(10)), Duration::from_secs(60));
        assert_eq!(quiet_limit(Duration::from_secs(300)), Duration::from_secs(900));
    }
}
