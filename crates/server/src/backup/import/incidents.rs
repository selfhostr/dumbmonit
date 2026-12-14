//! Incidents et post-mortems.

use super::*;

use crate::db;

pub(super) async fn restore_incidents(tx: &mut db::Tx, bundle: &Bundle) -> Result<SectionReport> {
    let mut report = SectionReport::new("incidents");
    let pages: HashMap<String, i64> = db::query("SELECT id, slug FROM status_pages")
        .fetch_all(&mut **tx)
        .await
        .context("relecture des pages de statut")?
        .iter()
        .map(|row| Ok((row.try_get("slug")?, row.try_get("id")?)))
        .collect::<Result<_>>()?;

    for incident in &bundle.incidents {
        let page_id = match &incident.page {
            None => None,
            Some(slug) => match pages.get(slug) {
                Some(id) => Some(*id),
                None => {
                    report.skipped += 1;
                    report.notes.push(format!(
                        "Incident \"{}\": its status page ({slug}) is not in this backup.",
                        incident.title
                    ));
                    continue;
                }
            },
        };

        // Un incident est un fait daté, pas un réglage : s'il est déjà là, on
        // le laisse tel quel plutôt que de réécrire un récit.
        let existing = db::query(
            "SELECT id FROM incidents WHERE page_id IS NOT DISTINCT FROM ? AND title = ? AND starts_at = ?",
        )
        .bind(page_id)
        .bind(&incident.title)
        .bind(&incident.starts_at)
        .fetch_optional(&mut **tx)
        .await
        .context("recherche de l'incident")?;
        if let Some(row) = existing {
            // Le post-mortem du lot rejoint un incident déjà là qui n'en a pas ;
            // celui que l'instance a déjà écrit n'est jamais remplacé.
            let id: i64 = row.try_get("id")?;
            let added = match &incident.postmortem {
                Some(postmortem) => {
                    restore_postmortem(tx, id, &incident.status, postmortem).await?
                }
                None => false,
            };
            if added {
                report.updated += 1;
            } else {
                report.skipped += 1;
            }
            continue;
        }

        let row = db::query(
            "INSERT INTO incidents (page_id, title, kind, status, severity, starts_at, ends_at)
             VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(page_id)
        .bind(&incident.title)
        .bind(&incident.kind)
        .bind(&incident.status)
        .bind(&incident.severity)
        .bind(&incident.starts_at)
        .bind(&incident.ends_at)
        .fetch_one(&mut **tx)
        .await
        .context("création de l'incident")?;
        let id: i64 = row.try_get("id")?;

        for update in &incident.updates {
            db::query(
                "INSERT INTO incident_updates (incident_id, status, body, created_at)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(id)
            .bind(&update.status)
            .bind(&update.body)
            .bind(&update.created_at)
            .execute(&mut **tx)
            .await
            .context("création d'une mise à jour d'incident")?;
        }
        if let Some(postmortem) = &incident.postmortem {
            restore_postmortem(tx, id, &incident.status, postmortem).await?;
        }
        report.created += 1;
    }
    Ok(report)
}

/// Écrit le post-mortem d'un incident s'il n'en a pas encore. Un lot édité à
/// la main ne publie pas le post-mortem d'un incident encore ouvert.
async fn restore_postmortem(
    tx: &mut db::Tx,
    incident_id: i64,
    status: &str,
    postmortem: &BundlePostmortem,
) -> Result<bool> {
    let published = postmortem.published && matches!(status, "resolved" | "completed");
    let published_at = if published {
        postmortem.published_at.clone().or_else(|| Some(crate::db::now()))
    } else {
        None
    };
    let done = db::query(
        "INSERT INTO incident_postmortems
             (incident_id, summary, impact, root_cause, timeline, actions, published, published_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(incident_id)
    .bind(&postmortem.summary)
    .bind(&postmortem.impact)
    .bind(&postmortem.root_cause)
    .bind(serde_json::to_string(&postmortem.timeline)?)
    .bind(serde_json::to_string(&postmortem.actions)?)
    .bind(published)
    .bind(published_at)
    .execute(&mut **tx)
    .await
    .context("création d'un post-mortem")?;
    Ok(done.rows_affected() > 0)
}
