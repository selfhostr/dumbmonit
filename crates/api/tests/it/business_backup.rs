//! Sauvegarde des services métier (migration 0460) : la règle et les composants
//! partent dans le lot, reviennent sur une instance neuve (désignés par
//! référence, pas par numéro), et relire le même lot ne crée rien de plus.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::business::{Aggregation, ServiceInput, store};
use dumbmonit_server::db;
use dumbmonit_server::db::Db;

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

async fn target(pool: &Db, name: &str, address: &str) -> i64 {
    db::query_scalar(
        "INSERT INTO targets (name, address, kind, group_name) VALUES (?, ?, 'dummy', 'Web')
         RETURNING id",
    )
    .bind(name)
    .bind(address)
    .fetch_one(pool)
    .await
    .expect("équipement")
}

#[tokio::test]
async fn business_services_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    // Un premier équipement décale les identifiants : la restauration doit
    // retrouver les bons par leur référence, pas par leur numéro.
    target(&source, "Spare", "10.0.0.9").await;
    let smtp = target(&source, "SMTP", "10.0.0.2").await;
    let imap = target(&source, "IMAP", "10.0.0.3").await;
    store::create(
        &source,
        &cipher,
        &ServiceInput {
            name: "Mail".to_string(),
            description: "Mailboxes".to_string(),
            group: "Business".to_string(),
            aggregation: Aggregation::AtLeast,
            min_ok: 2,
            alert: false,
            components: vec![imap, smtp],
        },
    )
    .await
    .expect("service");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.business_services.len(), 1);
    let carried = &exported.business_services[0];
    assert_eq!(carried.aggregation, "at_least");
    assert_eq!(carried.min_ok, 2);
    assert!(!carried.alert);
    assert_eq!(
        carried.components,
        vec!["dummy|10.0.0.3".to_string(), "dummy|10.0.0.2".to_string()],
        "the display order is kept"
    );
    assert_eq!(exported.summary().get("business_services"), Some(&1));

    let (other, cipher, _other) = instance().await;
    let new_smtp = target(&other, "SMTP", "10.0.0.2").await;
    let new_imap = target(&other, "IMAP", "10.0.0.3").await;
    let report = restore(&other, &cipher, &exported, true).await.expect("restauration");
    let section =
        report.sections.iter().find(|s| s.section == "business_services").expect("section");
    assert_eq!(section.created, 1, "{section:?}");

    let restored = store::list(&other).await.expect("lecture");
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].name, "Mail");
    assert_eq!(restored[0].description, "Mailboxes");
    assert_eq!(restored[0].aggregation, Aggregation::AtLeast);
    assert_eq!(restored[0].min_ok, 2);
    assert!(!restored[0].alert);
    assert_eq!(restored[0].components, vec![new_imap, new_smtp]);

    // Relire le même lot ne change rien aux composants.
    let again = restore(&other, &cipher, &exported, true).await.expect("relecture");
    let section =
        again.sections.iter().find(|s| s.section == "business_services").expect("section");
    assert_eq!((section.created, section.updated), (0, 1), "{section:?}");
    assert_eq!(store::list(&other).await.expect("lecture").len(), 1);
}
