//! Écriture des lignes reçues de Telegraf (`POST /api/telegraf/write` et
//! `/api/telegraf/api/v2/write`), sous un jeton de réception déjà vérifié.
//!
//! Réponses :
//!
//! - `204` dès qu'au moins une ligne est écrite : les lignes refusées sont
//!   journalisées (au plus une fois par minute et par jeton), pas renvoyées,
//!   pour que Telegraf ne renvoie pas en boucle un lot dont il n'a rien à
//!   corriger ;
//! - `400` quand aucune ligne n'a pu être écrite, avec la première raison ;
//! - `429` quand aucune ligne n'a pu être écrite et que toutes l'ont été pour
//!   le plafond de nouvelles séries : le lot passera à la fenêtre suivante ;
//! - `413` au-delà des limites de taille, avant toute écriture.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use dumbmonit_proto::{Sample, TargetId};
use serde::Deserialize;

use super::failure;
use crate::collectors::telegraf as activity;
use crate::state::AppState;
use crate::telegraf::budget::{self, SeriesBudget};
use crate::telegraf::directory::{Directory, HostCache};
use crate::telegraf::line::{Precision, parse_line};
use crate::telegraf::{self as ingest, Converted};

/// Taille maximale une fois décompressé.
pub const MAX_DECOMPRESSED_BYTES: u64 = 8 * 1024 * 1024;
/// Délai minimal entre deux avertissements de lignes refusées, par jeton.
const WARN_INTERVAL: Duration = Duration::from_secs(60);

/// État propre aux routes de réception : annuaire des hôtes et plafond des
/// nouvelles séries.
#[derive(Default)]
pub struct IngestState {
    pub hosts: HostCache,
    pub series: Mutex<SeriesBudget>,
    warned: Mutex<HashMap<i64, Instant>>,
}

impl IngestState {
    /// Vrai s'il est temps de journaliser les refus de ce jeton.
    fn should_warn(&self, token: i64, now: Instant) -> bool {
        let mut warned = self.warned.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if warned.get(&token).is_some_and(|at| now.duration_since(*at) < WARN_INTERVAL) {
            return false;
        }
        if warned.len() > 512 {
            warned.retain(|_, at| now.duration_since(*at) < WARN_INTERVAL);
        }
        warned.insert(token, now);
        true
    }
}

/// Jeton de réception authentifié, posé par le garde.
#[derive(Debug, Clone, Copy)]
pub struct IngestTokenId(pub i64);

#[derive(Debug, Deserialize)]
pub struct WriteQuery {
    precision: Option<String>,
}

fn gunzip(body: &[u8]) -> Result<Vec<u8>, (StatusCode, String)> {
    let mut out = Vec::new();
    let mut reader = flate2::read::GzDecoder::new(body).take(MAX_DECOMPRESSED_BYTES + 1);
    if let Err(error) = reader.read_to_end(&mut out) {
        return Err((StatusCode::BAD_REQUEST, format!("Invalid gzip body: {error}")));
    }
    if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "The decompressed body exceeds {} MiB: lower metric_batch_size in Telegraf.",
                MAX_DECOMPRESSED_BYTES / (1024 * 1024)
            ),
        ));
    }
    Ok(out)
}

/// Une ligne utile : ni vide, ni commentaire.
fn wanted(line: &&str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#')
}

/// Les lignes utiles du corps, lues au fil de l'eau.
fn useful_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(|line| line.trim_end_matches('\r')).filter(wanted)
}

/// Ce que le tri des lignes a donné.
#[derive(Default)]
struct Sorted {
    /// Échantillons à écrire et lignes, par équipement.
    by_target: HashMap<TargetId, (Vec<Sample>, usize)>,
    written: usize,
    rejected: usize,
    /// Lignes refusées pour le plafond de nouvelles séries.
    limited: usize,
    retry_after: u64,
    first_error: Option<String>,
    unmatched: HashMap<String, u64>,
    lines: usize,
}

/// Lit, rattache et convertit chaque ligne. Sans `await` : le plafond des
/// séries reste verrouillé tout du long. En erreur, le message d'un `413`.
fn sort_lines(
    text: &str,
    precision: Precision,
    directory: &Directory,
    budget: &mut SeriesBudget,
    token: i64,
    now_ms: i64,
) -> Result<Sorted, String> {
    let now = Instant::now();
    budget.tick(now);
    let mut out = Sorted::default();
    let mut hosts: HashMap<String, Option<TargetId>> = HashMap::new();
    let mut total_samples = 0usize;
    for (index, raw_line) in useful_lines(text).enumerate() {
        out.lines += 1;
        let reject = |out: &mut Sorted, why: String| {
            out.rejected += 1;
            out.first_error.get_or_insert_with(|| format!("line {}: {why}", index + 1));
        };
        let line = match parse_line(raw_line) {
            Ok(line) => line,
            Err(why) => {
                reject(&mut out, why);
                continue;
            }
        };
        let Some(host) = ingest::host_of(&line).map(str::to_lowercase) else {
            reject(&mut out, "no host tag: remove omit_hostname from the Telegraf agent".into());
            continue;
        };
        let target = match hosts.get(&host) {
            Some(target) => *target,
            None if hosts.len() >= ingest::MAX_HOSTS_PER_REQUEST => {
                reject(
                    &mut out,
                    format!(
                        "more than {} distinct hosts in one request: send each host's metrics \
                         from its own Telegraf agent",
                        ingest::MAX_HOSTS_PER_REQUEST
                    ),
                );
                continue;
            }
            None => {
                let found = directory.resolve(&host);
                hosts.insert(host.clone(), found);
                found
            }
        };
        let Some(target) = target else {
            // Même message qu'un équipement d'un autre type porte ce nom ou
            // non : la réponse ne renseigne pas sur l'inventaire.
            reject(
                &mut out,
                format!(
                    "host \"{host}\" is not attached to a device: add a Telegraf host device \
                     with this address, or map the host in Settings, Telegraf"
                ),
            );
            *out.unmatched.entry(host).or_default() += 1;
            continue;
        };
        let samples = match ingest::convert(&line, precision, now_ms) {
            Converted::Samples(samples) => samples,
            Converted::Rejected(why) => {
                reject(&mut out, why);
                continue;
            }
        };
        total_samples += samples.len();
        if total_samples > ingest::MAX_SAMPLES {
            // Rien ne sera écrit : les séries déjà admises ne comptent pas.
            budget.rollback();
            return Err(format!(
                "More than {} values in one request: lower metric_batch_size.",
                ingest::MAX_SAMPLES
            ));
        }
        let keys: Vec<u64> =
            samples.iter().map(|s| budget.fingerprint(target, &s.metric, &s.labels)).collect();
        if let Err(wait) = budget.admit(token, &keys, now) {
            out.limited += 1;
            out.retry_after = out.retry_after.max(wait);
            reject(
                &mut out,
                format!(
                    "new series limit reached for this token ({} new series per {} minutes)",
                    budget::MAX_NEW_PER_WINDOW,
                    budget::WINDOW.as_secs() / 60
                ),
            );
            continue;
        }
        let entry = out.by_target.entry(target).or_default();
        entry.0.extend(samples);
        entry.1 += 1;
        out.written += 1;
    }
    if out.written == 0 {
        budget.rollback();
    } else {
        budget.commit();
    }
    Ok(out)
}

pub async fn write(
    State(state): State<AppState>,
    Extension(ingest_state): Extension<Arc<IngestState>>,
    Extension(IngestTokenId(token)): Extension<IngestTokenId>,
    Query(params): Query<WriteQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(precision) = Precision::parse(params.precision.as_deref()) else {
        return failure(StatusCode::BAD_REQUEST, "Unknown precision: use ns, us, ms, s, m or h.");
    };
    let encoding = headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok());
    let raw = match encoding.map(str::trim) {
        None | Some("") | Some("identity") => body.to_vec(),
        Some(e) if e.eq_ignore_ascii_case("gzip") => match gunzip(&body) {
            Ok(raw) => raw,
            Err((status, message)) => return failure(status, message),
        },
        Some(other) => {
            return failure(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                format!("Content-Encoding \"{other}\" is not supported: use gzip or none."),
            );
        }
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return failure(StatusCode::BAD_REQUEST, "The body is not UTF-8 text.");
    };
    // Compter sans rien garder, et s'arrêter dès la limite franchie.
    if useful_lines(text).take(ingest::MAX_LINES + 1).count() > ingest::MAX_LINES {
        return failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "More than {} lines in one request: lower metric_batch_size.",
                ingest::MAX_LINES
            ),
        );
    }

    let directory = match ingest_state.hosts.directory(&state.pool).await {
        Ok(directory) => directory,
        Err(error) => {
            tracing::error!(?error, "Telegraf: device lookup failed");
            return failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let sorted = {
        let mut budget =
            ingest_state.series.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        sort_lines(text, precision, &directory, &mut budget, token, now_ms)
    };
    let sorted = match sorted {
        Ok(sorted) => sorted,
        Err(message) => return failure(StatusCode::PAYLOAD_TOO_LARGE, message),
    };
    for (host, count) in &sorted.unmatched {
        ingest::note_unmatched(host, *count, now_ms);
    }

    for (target_id, (mut samples, lines)) in sorted.by_target {
        let target = match crate::db::targets::get(&state.pool, &state.cipher, target_id).await {
            Ok(Some(target)) => target,
            Ok(None) => continue,
            Err(error) => {
                tracing::error!(?error, "Telegraf: device read failed");
                return failure(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
            }
        };
        ingest::forget_unmatched(&target.address);
        let base = target.base_labels();
        for sample in &mut samples {
            dumbmonit_proto::apply_identity(&base, &mut sample.labels);
        }
        state.sink.send(samples).await;
        activity::record(target_id, lines);
    }

    let (written, rejected, total) = (sorted.written, sorted.rejected, sorted.lines);
    if let Some(first) = &sorted.first_error {
        if ingest_state.should_warn(token, Instant::now()) {
            tracing::warn!(token, written, rejected, total, first = %first, "Telegraf lines rejected");
        } else {
            tracing::debug!(token, written, rejected, total, first = %first, "Telegraf lines rejected");
        }
    }

    match sorted.first_error {
        None => StatusCode::NO_CONTENT.into_response(),
        Some(_) if written > 0 => StatusCode::NO_CONTENT.into_response(),
        Some(first) if sorted.limited == rejected => {
            let mut response = failure(
                StatusCode::TOO_MANY_REQUESTS,
                format!("no line written: {rejected} of {total} lines rejected ({first})"),
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(sorted.retry_after));
            response
        }
        Some(first) => failure(
            StatusCode::BAD_REQUEST,
            format!("no line written: {rejected} of {total} lines rejected ({first})"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lignes_utiles_comptees_sans_tout_lire() {
        let text = "a v=1\r\n\n# commentaire\n  \nb v=2\n";
        assert_eq!(useful_lines(text).collect::<Vec<_>>(), ["a v=1", "b v=2"]);
        let many = "m v=1\n".repeat(ingest::MAX_LINES + 5);
        assert_eq!(useful_lines(&many).take(ingest::MAX_LINES + 1).count(), ingest::MAX_LINES + 1);
    }

    #[test]
    fn hotes_distincts_plafonnes() {
        let text: String =
            (0..ingest::MAX_HOSTS_PER_REQUEST + 3).map(|i| format!("m,host=h{i} v=1\n")).collect();
        let mut budget = SeriesBudget::default();
        let sorted =
            sort_lines(&text, Precision::Nanoseconds, &Directory::default(), &mut budget, 1, 0)
                .unwrap_or_else(|_| panic!("refus global"));
        assert_eq!(sorted.unmatched.len(), ingest::MAX_HOSTS_PER_REQUEST);
        assert_eq!(sorted.rejected, ingest::MAX_HOSTS_PER_REQUEST + 3);
    }
}
