//! Import d'un `telegraf.conf` : `POST /api/targets/import/telegraf`.
//!
//! Même contrat que les imports Uptime Kuma et Gatus (`kuma_import.rs`) :
//! aperçu (`?dry_run=true`), puis import des lignes cochées (`?rows=1,3`),
//! avec la validation d'une création à la main. La conversion elle-même vit
//! dans `dumbmonit_pack::import::telegraf` ; les entrées sans sonde native
//! figurent dans le rapport comme reçues par la réception Telegraf.
//!
//! Corps JSON : `{"conf": "…"}`. Aucun secret du fichier n'est repris.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use dumbmonit_pack::import::telegraf::{self, Monitor, TelegrafImport};
use serde::Deserialize;

use crate::api::kuma_import::{Converted, ImportQuery, ImportReport, run};
use crate::api::{ApiError, ApiResult};
use crate::state::AppState;

/// Corps accepté : le fichier (2 Mio au plus) une fois échappé en JSON.
pub const MAX_BODY_BYTES: usize = dumbmonit_pack::import::MAX_INPUT_BYTES * 2;
/// Période minimale du produit.
const MIN_INTERVAL_SECS: u64 = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegrafBody {
    conf: String,
}

pub async fn import(
    State(state): State<AppState>,
    Query(query): Query<ImportQuery>,
    Json(body): Json<TelegrafBody>,
) -> ApiResult<(StatusCode, Json<ImportReport>)> {
    let parsed = telegraf::convert(&body.conf).map_err(|error| ApiError::BadRequest(error.0))?;
    run(&state, rows(parsed), 0, &query).await
}

fn monitor_row(monitor: Monitor) -> Converted {
    let mut notes = monitor.notes;
    let mut interval_secs = monitor.interval_secs;
    if interval_secs < MIN_INTERVAL_SECS {
        interval_secs = MIN_INTERVAL_SECS;
        notes.push("Interval raised to the 10 s minimum.".into());
    }
    Converted {
        name: monitor.name,
        source_type: monitor.input,
        kind: Some(monitor.kind),
        address: monitor.address,
        folder: "Telegraf".into(),
        interval_secs,
        enabled: true,
        tags: monitor.options,
        user_tags: BTreeMap::new(),
        ignored: None,
        notes,
    }
}

/// Moniteurs d'abord (dans l'ordre du fichier), puis les entrées laissées à la
/// réception : l'aperçu et l'import numérotent pareil.
pub fn rows(parsed: TelegrafImport) -> Vec<Converted> {
    let mut out: Vec<Converted> = parsed.monitors.into_iter().map(monitor_row).collect();
    for ingested in parsed.ingested {
        out.push(Converted {
            name: ingested.input.clone(),
            source_type: ingested.input,
            kind: None,
            address: String::new(),
            folder: "Telegraf".into(),
            interval_secs: 60,
            enabled: true,
            tags: BTreeMap::new(),
            user_tags: BTreeMap::new(),
            ignored: Some(ingested.reason),
            notes: Vec::new(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moniteurs_puis_entrees_recues() {
        let parsed = telegraf::convert(
            "[agent]\ninterval = \"5s\"\n[[inputs.docker]]\n[[inputs.ping]]\nurls = [\"192.0.2.1\"]\n",
        )
        .unwrap();
        let rows = rows(parsed);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, Some("ping"));
        assert_eq!(rows[0].interval_secs, 10, "période relevée");
        assert!(rows[0].notes.iter().any(|n| n.contains("10 s")));
        assert_eq!(rows[1].kind, None);
        assert!(rows[1].ignored.as_deref().unwrap_or_default().contains("ingestion"));
    }
}
