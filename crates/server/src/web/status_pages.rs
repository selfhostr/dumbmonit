//! Morceaux des pages de statut partagés avec le reste du serveur : requêtes de
//! disponibilité (rapports, objectifs de service), validations et logo
//! (sauvegarde). Les gestionnaires restent dans `api::status_pages`.

use std::collections::{BTreeMap, HashMap};

use dumbmonit_proto::TargetId;

use crate::state::AppState;
use crate::tsdb::InstantSeries;
use crate::web::{ApiError, ApiResult};

// --------------------------------------------------------------------------
// Validations et logo
// --------------------------------------------------------------------------

/// Types de cibles qui émettent `probe_success` : leur état vient de là, et non
/// de la simple présence de mesures. Les heartbeats (`push`) en font partie.
pub const PROBE_KINDS: [&str; 8] =
    ["http", "tcp", "dns", "ping", "tls", "push", "provider", "business"];

/// Modes d'accès d'une page.
pub const MODES: [&str; 3] = ["public", "password", "users"];

const MAX_URL_LEN: usize = 300;

/// Lien vers le site de l'organisation : vide, ou une URL http(s) absolue sans
/// identifiants. Tout autre schéma (`javascript:`, `data:`) est refusé.
pub fn validate_homepage(raw: &str) -> ApiResult<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let invalid =
        || ApiError::BadRequest("The website link must be an http:// or https:// address.".into());
    if raw.len() > MAX_URL_LEN {
        return Err(ApiError::BadRequest(format!(
            "The website link is limited to {MAX_URL_LEN} characters."
        )));
    }
    let url = reqwest::Url::parse(raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url.to_string())
}

/// Taille maximale d'un logo : de quoi tenir une image nette de 512 px.
pub const MAX_LOGO_BYTES: usize = 256 * 1024;

/// Fichier du logo d'une page, sous `<data>/status-pages/<id>.logo`.
pub fn logo_path(state: &AppState, id: i64) -> std::path::PathBuf {
    state.config.data_dir.join("status-pages").join(format!("{id}.logo"))
}

/// Type d'image reconnu à sa signature, ou `None`.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

// --------------------------------------------------------------------------
// Requêtes de disponibilité
// --------------------------------------------------------------------------

pub fn target_of(metric: &BTreeMap<String, String>) -> Option<TargetId> {
    metric.get("target")?.parse().ok()
}

pub fn instant_map(series: Vec<InstantSeries>) -> HashMap<TargetId, f64> {
    series
        .into_iter()
        .filter_map(|item| {
            let id = target_of(&item.metric)?;
            let value: f64 = item.value.1.parse().ok()?;
            value.is_finite().then_some((id, value))
        })
        .collect()
}

pub fn selector(ids: &[TargetId]) -> String {
    let joined: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    format!("target=~\"{}\"", joined.join("|"))
}

/// Part (en %) des sondes réussies de chaque cible sur `window`, décalée de
/// `offset` (vide pour « maintenant »).
///
/// Comme pour `up` (voir [`presence_slots`]), une cible dont les étiquettes ont
/// changé a plusieurs séries `probe_success` : la somme des succès sur le
/// nombre de mesures, par cible, les compte toutes, chacune avec son poids.
pub fn probe_uptime_query(sel: &str, window: &str, offset: &str) -> String {
    let range = format!("dumbmonit_probe_success{{{sel}}}[{window}]{offset}");
    format!(
        "sum by (target) (sum_over_time({range})) / sum by (target) (count_over_time({range})) * 100"
    )
}

/// Tranches de cinq minutes vivantes (1) ou muettes (0) d'une cible qui n'émet
/// que `up` en cas de succès, sur `window`.
///
/// `count_over_time` par tranche dit si la cible a répondu au moins une fois ;
/// `default 0` compte les tranches muettes comme des absences.
///
/// Une cible peut avoir plusieurs séries `up` : toute modification de ses
/// étiquettes d'identité (nom, tags, ou en 0.1.0-alpha.7 les options du type
/// retirées des `tag_*`) ouvre une nouvelle série et fige l'ancienne. Le
/// `sum by (target)` les recoud en une seule ; sans lui, une seule des séries
/// était retenue et l'historique d'avant le changement disparaissait.
pub fn presence_slots(sel: &str, window: &str) -> String {
    format!(
        "((sum by (target) (count_over_time(dumbmonit_up{{{sel}}}[5m])) > bool 0) default 0)[{window}:5m]"
    )
}

/// Horodatage de la première mesure `up` de chaque cible, toutes séries
/// confondues (voir [`presence_slots`]) : c'est le début de la couverture.
pub fn first_up_query(sel: &str, window: &str) -> String {
    format!("min by (target) (tfirst_over_time(dumbmonit_up{{{sel}}}[{window}]))")
}

/// Ramène une mesure de présence à la part de la fenêtre réellement couverte
/// par des données : avant la première mesure, `default 0` compte des absences
/// qui n'en sont pas.
pub fn rescale(measured: f64, window_secs: f64, covered_secs: f64) -> Option<f64> {
    // Moins d'une tranche de présence (5 min) : la mesure ne repose que sur une
    // ou deux tranches, le quotient n'est que du bruit de quantification. Mieux
    // vaut « pas de données » qu'un pourcentage fantaisiste.
    if covered_secs < MIN_COVERED_SECS || window_secs <= 0.0 {
        return None;
    }
    Some((measured * window_secs / covered_secs).clamp(0.0, 100.0))
}

/// Durée minimale de données pour publier une disponibilité (une tranche).
pub const MIN_COVERED_SECS: f64 = 300.0;
