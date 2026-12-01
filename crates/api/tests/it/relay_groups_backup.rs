//! Les groupes de relais voyagent avec la sauvegarde : délai de bascule,
//! relais et moniteurs (par référence), restaurés sur une instance vierge ;
//! relire le même lot ne change rien. Le relais choisi pour chaque moniteur,
//! lui, n'y est pas : il est recalculé par le serveur restauré.

use dumbmonit_server::backup::{ExportOptions, RestoreReport, collect, restore};
use dumbmonit_server::db;

async fn instance(
    dir: &tempfile::TempDir,
) -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher) {
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher)
}

fn counts(report: &RestoreReport, name: &str) -> (usize, usize, usize) {
    let section = report.sections.iter().find(|s| s.section == name).expect("section");
    (section.created, section.updated, section.skipped)
}

#[tokio::test]
async fn relay_groups_are_restored_with_their_relays_and_monitors() {
    let source_dir = tempfile::tempdir().unwrap();
    let (source, cipher) = instance(&source_dir).await;
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags) VALUES
         (1, 'switch', '10.0.0.1', 'snmp', 60, 1, '{}'),
         (2, 'relais-a', 'relais-a', 'agent', 60, 1, '{}'),
         (3, 'relais-b', 'relais-b', 'agent', 60, 1, '{}')",
    )
    .execute(&source)
    .await
    .unwrap();
    let group = db::relay_groups::create(&source, "Lyon", 1, 300).await.unwrap();
    db::relay_groups::set_members(&source, group, &[2, 3]).await.unwrap();
    db::relay_groups::set_target_group(&source, 1, Some(group)).await.unwrap();
    db::relay_groups::save_assignments(&source, &[(1, 2)]).await.unwrap();

    let lot = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(lot.relay_groups.len(), 1);
    let exported = &lot.relay_groups[0];
    assert_eq!(exported.name, "Lyon");
    assert_eq!(exported.failover_delay_secs, 300);
    assert_eq!(exported.relays.len(), 2);
    assert_eq!(exported.monitors.len(), 1);
    assert_eq!(exported.client, None);

    let target_dir = tempfile::tempdir().unwrap();
    let (pool, cipher) = instance(&target_dir).await;
    let report = restore(&pool, &cipher, &lot, true).await.expect("restauration");
    assert_eq!(counts(&report, "relay_groups"), (1, 0, 0), "{report:#?}");
    let groups = db::relay_groups::list(&pool).await.unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].failover_delay_secs, 300);
    let names: Vec<String> = db::query_scalar(
        "SELECT t.name FROM relay_group_members m JOIN targets t ON t.id = m.agent_id
         ORDER BY t.name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(names, ["relais-a", "relais-b"]);
    let monitors = db::relay_groups::targets(&pool).await.unwrap();
    assert_eq!(monitors.len(), 1);
    assert_eq!(monitors[0].agent_id, None, "l'affectation est recalculée, pas restaurée");

    let again = restore(&pool, &cipher, &lot, true).await.expect("seconde restauration");
    assert_eq!(counts(&again, "relay_groups"), (0, 0, 1), "rien ne bouge : {again:#?}");
}
