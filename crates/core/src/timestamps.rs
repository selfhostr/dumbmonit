//! Horodatages tels que l'application les écrit en base et les relit.
//!
//! L'heure se calcule en Rust puis se lie en paramètre : le SQL reste portable
//! entre SQLite et PostgreSQL. Le serveur les expose aussi sous `db::`.

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};

/// Horodatage tel que stocké en base et rendu par l'API : UTC, sans suffixe.
pub fn timestamp(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// [`timestamp`] de l'instant présent.
///
/// Remplace `datetime` et `strftime` de SQLite appliqués à `'now'` dans ce format : l'heure
/// est calculée en Rust puis liée en paramètre, ce qui garde le SQL portable.
pub fn now() -> String {
    timestamp(Utc::now())
}

/// Horodatage ISO 8601 suffixé `Z` (`%Y-%m-%dT%H:%M:%SZ`), le format des
/// colonnes autrefois remplies par `strftime` avec ce motif et `'now'`.
pub fn timestamp_iso_z(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// [`timestamp_iso_z`] de l'instant présent.
pub fn now_iso_z() -> String {
    timestamp_iso_z(Utc::now())
}

/// Horodatage ISO 8601 sans suffixe (`%Y-%m-%dT%H:%M:%S`), le format des
/// colonnes autrefois remplies par `strftime` avec ce motif et `'now'`.
pub fn timestamp_iso(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// [`timestamp_iso`] de l'instant présent.
pub fn now_iso() -> String {
    timestamp_iso(Utc::now())
}

/// Horodatage ISO 8601 à la milliseconde suffixé `Z`, le format de
/// `strftime` de SQLite avec le motif `%Y-%m-%dT%H:%M:%fZ`.
pub fn timestamp_iso_millis_z(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// [`timestamp_iso_millis_z`] de l'instant présent.
pub fn now_iso_millis_z() -> String {
    timestamp_iso_millis_z(Utc::now())
}

/// Instant présent décalé de `delta` (négatif pour le passé). Sert aux bornes
/// autrefois écrites en SQL avec un modificateur `'-N minutes'`, à formater ensuite avec
/// l'aide qui correspond au format de la colonne comparée.
pub fn shifted(delta: TimeDelta) -> DateTime<Utc> {
    Utc::now() + delta
}

/// Relit un horodatage stocké dans l'un des formats écrits par l'application :
/// `2024-05-01 12:00:00` ou `2024-05-01T12:00:00`, avec ou sans fraction de
/// seconde, avec ou sans `Z`.
pub fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    let raw = raw.strip_suffix('Z').unwrap_or(raw);
    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(raw, format).ok())
        .map(|naive| naive.and_utc())
}

/// Secondes écoulées depuis un horodatage stocké (`None` s'il est absent ou
/// illisible). Remplace la différence de deux `strftime` au motif `'%s'` en SQL.
pub fn seconds_since(raw: Option<&str>) -> Option<i64> {
    raw.and_then(parse_timestamp).map(|at| (Utc::now() - at).num_seconds())
}
