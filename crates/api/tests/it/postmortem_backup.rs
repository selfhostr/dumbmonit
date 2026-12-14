//! Sauvegarde des post-mortems d'incident (migration 0261) : ils partent dans
//! le lot, reviennent à l'identique sur une instance neuve, et relire le même
//! lot ne change rien.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::db::status_pages::{
    ActionItem, IncidentInput, PostmortemInput, TimelineEntry,
};

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

#[tokio::test]
async fn postmortems_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    let incident = db::status_pages::create_incident(
        &source,
        &IncidentInput {
            page_id: None,
            title: "API down".to_string(),
            kind: "incident".to_string(),
            status: "resolved".to_string(),
            severity: "major".to_string(),
            starts_at: "2026-11-01T10:00:00Z".to_string(),
            ends_at: Some("2026-11-01T11:00:00Z".to_string()),
        },
    )
    .await
    .expect("incident");
    let postmortem = PostmortemInput {
        summary: "The API was down for an hour.".to_string(),
        impact: "Every client.".to_string(),
        root_cause: "An expired certificate.".to_string(),
        timeline: vec![TimelineEntry {
            at: "2026-11-01T10:00:00Z".to_string(),
            text: "Alert fired.".to_string(),
        }],
        actions: vec![ActionItem { text: "Watch certificate expiry".to_string(), done: true }],
        published: true,
    };
    db::status_pages::save_postmortem(&source, incident, &postmortem).await.expect("post-mortem");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    let carried = exported.incidents[0].postmortem.clone().expect("post-mortem in the backup");
    assert!(carried.published && carried.published_at.is_some());

    let (target_pool, cipher, _other) = instance().await;
    restore(&target_pool, &cipher, &exported, true).await.expect("restauration");
    let incidents = db::status_pages::list_incidents(&target_pool).await.expect("incidents");
    let back = db::status_pages::get_postmortem(&target_pool, incidents[0].id)
        .await
        .expect("lecture")
        .expect("post-mortem restored");
    assert_eq!(back.summary, postmortem.summary);
    assert_eq!(back.timeline, postmortem.timeline);
    assert_eq!(back.actions, postmortem.actions);
    assert!(back.published);
    assert_eq!(back.published_at, carried.published_at, "the publication date is kept");

    // Relire le même lot ne change rien.
    let again = restore(&target_pool, &cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "incidents").expect("section");
    assert_eq!((section.created, section.updated), (0, 0), "{section:?}");
}
