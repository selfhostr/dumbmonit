//! Dernier passage et capture du dernier échec de chaque scénario de
//! navigateur (migration `0320_browser_runs.sql`).
//!
//! Une ligne par moniteur dans chaque table, remplacée à chaque passage (pour
//! `browser_runs`) ou à chaque capture (pour `browser_screenshots`) : un
//! passage réussi laisse la capture du dernier échec en place. Rien de secret
//! n'y est écrit : les résultats d'étapes viennent du conteneur, qui masque les
//! valeurs des étapes secrètes, et sont nettoyés une seconde fois avant
//! l'écriture ([`super::outcome`]).

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;
use serde::Serialize;

use super::outcome::RunResult;
use super::template::bare_url;

use crate::db::{self, Db};

/// `GET /api/targets/{id}/browser/last`.
#[derive(Debug, Clone, Serialize)]
pub struct LastRun {
    pub ran_at: String,
    pub ok: bool,
    pub duration_ms: i64,
    pub failed_step: Option<i64>,
    pub error_kind: Option<String>,
    pub error: Option<String>,
    /// Résultats d'étapes, tels que [`RunResult::steps`].
    pub steps: serde_json::Value,
    pub final_url: Option<String>,
    /// Une capture d'échec est gardée (`GET …/browser/screenshot`).
    pub has_screenshot: bool,
    pub screenshot_taken_at: Option<String>,
    /// Étape à laquelle la capture a été prise.
    pub screenshot_step: Option<i64>,
}

/// Range le passage `run` comme le dernier de `target_id`, et sa capture s'il
/// en a une.
pub async fn save(pool: &Db, target_id: TargetId, run: &RunResult) -> Result<()> {
    let steps = serde_json::to_string(&run.steps).context("résultats d'étapes")?;
    let (error_kind, error) = match &run.error {
        Some(error) => (Some(error.kind.as_str()), Some(error.message.as_str())),
        None => (None, None),
    };
    db::query(
        "INSERT INTO browser_runs
             (target_id, ran_at, ok, duration_ms, failed_step, error_kind, error, steps_json,
              final_url)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (target_id) DO UPDATE SET
             ran_at = excluded.ran_at, ok = excluded.ok, duration_ms = excluded.duration_ms,
             failed_step = excluded.failed_step, error_kind = excluded.error_kind,
             error = excluded.error, steps_json = excluded.steps_json,
             final_url = excluded.final_url",
    )
    .bind(target_id)
    .bind(&run.ran_at)
    .bind(i64::from(run.ok))
    .bind(run.duration_ms as i64)
    .bind(run.failed_step.map(i64::from))
    .bind(error_kind)
    .bind(error)
    .bind(steps)
    .bind(run.final_url.as_deref())
    .execute(pool)
    .await
    .context("écriture du dernier passage")?;

    if let Some(shot) = &run.screenshot {
        db::query(
            "INSERT INTO browser_screenshots (target_id, taken_at, step, mime, image)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (target_id) DO UPDATE SET
                 taken_at = excluded.taken_at, step = excluded.step, mime = excluded.mime,
                 image = excluded.image",
        )
        .bind(target_id)
        .bind(&run.ran_at)
        .bind(run.failed_step.map(i64::from))
        .bind(&shot.mime)
        .bind(&shot.bytes)
        .execute(pool)
        .await
        .context("écriture de la capture")?;
    }
    Ok(())
}

/// Le dernier passage de `target_id`, avec l'état de sa capture.
pub async fn last(pool: &Db, target_id: TargetId) -> Result<Option<LastRun>> {
    let row = db::query(
        "SELECT r.ran_at, r.ok, r.duration_ms, r.failed_step, r.error_kind, r.error,
                r.steps_json, r.final_url, s.taken_at, s.step
         FROM browser_runs r
         LEFT JOIN browser_screenshots s ON s.target_id = r.target_id
         WHERE r.target_id = ?",
    )
    .bind(target_id)
    .fetch_optional(pool)
    .await
    .context("lecture du dernier passage")?;
    let Some(row) = row else { return Ok(None) };
    let steps: String = row.get("steps_json");
    // Un passage rangé avant le retrait des requêtes d'URL n'en montre pas plus.
    let mut steps = serde_json::from_str(&steps).unwrap_or(serde_json::Value::Array(Vec::new()));
    if let Some(list) = steps.as_array_mut() {
        for step in list {
            if let Some(url) = step.get_mut("url")
                && let Some(text) = url.as_str()
            {
                *url = serde_json::Value::String(bare_url(text));
            }
        }
    }
    let final_url: Option<String> = row.get("final_url");
    let taken_at: Option<String> = row.get("taken_at");
    Ok(Some(LastRun {
        ran_at: row.get("ran_at"),
        ok: row.get::<i64, _>("ok") != 0,
        duration_ms: row.get("duration_ms"),
        failed_step: row.get("failed_step"),
        error_kind: row.get("error_kind"),
        error: row.get("error"),
        steps,
        final_url: final_url.as_deref().map(bare_url),
        has_screenshot: taken_at.is_some(),
        screenshot_taken_at: taken_at,
        screenshot_step: row.get("step"),
    }))
}

/// Le dernier verdict enregistré du moniteur (`targets.last_error`), `None`
/// s'il est sain ou inconnu.
pub async fn previous_error(pool: &Db, target_id: TargetId) -> Result<Option<String>> {
    let row = db::query("SELECT last_error FROM targets WHERE id = ?")
        .bind(target_id)
        .fetch_optional(pool)
        .await
        .context("lecture du dernier verdict")?;
    Ok(row.and_then(|row| row.get::<Option<String>, _>("last_error")))
}

/// La capture du dernier échec : type MIME et octets.
pub async fn screenshot(pool: &Db, target_id: TargetId) -> Result<Option<(String, Vec<u8>)>> {
    let row = db::query("SELECT mime, image FROM browser_screenshots WHERE target_id = ?")
        .bind(target_id)
        .fetch_optional(pool)
        .await
        .context("lecture de la capture")?;
    Ok(row.map(|row| (row.get("mime"), row.get("image"))))
}
