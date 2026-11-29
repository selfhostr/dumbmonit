//! Restauration sur PostgreSQL : une ligne refusée par la base n'emporte pas
//! la transaction entière (point de reprise par élément), et les points de
//! reprise sont libérés au fil de l'eau, sans chaîne de sous-transactions.
//!
//! Le test de restauration ne tourne qu'avec `DUMBMONIT_TEST_DATABASE_URL`
//! (job « Rust (PostgreSQL) » de la CI) : il provoque les refus par un octet
//! nul dans un texte, que PostgreSQL rejette et que SQLite accepte.

use dumbmonit_server::backup::bundle::{
    BundleApiToken, BundleLunLink, BundleNetconfigHostKey, BundleNetconfigVersion, BundleNode,
    BundleTopologyCorrection, BundleTopologyRule, BundleUpgradeNote, target_ref,
};
use dumbmonit_server::backup::{ExportOptions, RestoreReport, collect, restore};
use dumbmonit_server::db;
use sqlx::AssertSqlSafe;

use crate::common::database::postgres_url;

const SECRET: &str = "secret-de-test-suffisamment-long";

async fn instance(
    dir: &tempfile::TempDir,
) -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher) {
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, SECRET).await.expect("clé");
    (pool, cipher)
}

/// Créés, sautés, et notes de refus d'une section.
fn section(report: &RestoreReport, name: &str) -> (usize, usize, usize) {
    let section = report.sections.iter().find(|s| s.section == name).expect("section");
    let refusals =
        section.notes.iter().filter(|note| note.contains("was refused by the database")).count();
    (section.created, section.skipped, refusals)
}

async fn count(pool: &db::Db, table: &str) -> i64 {
    // Noms de table écrits en dur dans ce fichier, jamais venus d'ailleurs.
    db::query_scalar(AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .unwrap()
}

fn node(target: &str) -> BundleNode {
    BundleNode { target: target.to_string(), child: None }
}

fn correction(from: &str, to: &str, author: &str) -> BundleTopologyCorrection {
    BundleTopologyCorrection {
        kind: "parent".into(),
        from: Some(node(from)),
        to: node(to),
        source: None,
        value: None,
        use_for_alerts: false,
        previous_parent: None,
        author: author.into(),
        created_at: String::new(),
    }
}

fn rule(subnet: &str, parent: &str, author: &str) -> BundleTopologyRule {
    BundleTopologyRule {
        kind: "parent".into(),
        status: "active".into(),
        subnet: Some(subnet.into()),
        address: None,
        target_kind: None,
        source: None,
        parent: Some(node(parent)),
        evidence: 1,
        author: author.into(),
        created_at: String::new(),
    }
}

fn version(target: &str, fetched_at: &str, profile: &str) -> BundleNetconfigVersion {
    BundleNetconfigVersion {
        target: target.into(),
        fetched_at: fetched_at.into(),
        last_seen_at: fetched_at.into(),
        profile: profile.into(),
        added: 1,
        removed: 0,
        content: "hostname sw1\n".into(),
    }
}

#[tokio::test]
async fn pg_une_ligne_refusee_par_section_laisse_restaurer_le_reste() {
    if postgres_url().is_none() {
        eprintln!("sans DUMBMONIT_TEST_DATABASE_URL : test propre à PostgreSQL, sauté");
        return;
    }
    let source_dir = tempfile::tempdir().unwrap();
    let (source, cipher) = instance(&source_dir).await;
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags)
         VALUES (60, 'sw', '10.0.7.2', 'dummy', 60, 1, '{}'),
                (61, 'nas', '10.0.7.10', 'dummy', 60, 1, '{}')",
    )
    .execute(&source)
    .await
    .unwrap();
    let mut lot = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    let (a, b) = (target_ref("dummy", "10.0.7.2"), target_ref("dummy", "10.0.7.10"));
    // Une ligne valable et une ligne que PostgreSQL refuse (octet nul) par
    // section, la mauvaise en premier : la bonne passe après le refus.
    lot.topology_corrections = vec![correction(&b, &a, "bad\0author"), correction(&a, &b, "admin")];
    lot.topology_rules =
        vec![rule("10.0.8.0/24", &b, "bad\0author"), rule("10.0.7.0/24", &a, "admin")];
    let link = |lun: &str, entity: &str| BundleLunLink {
        target: b.clone(),
        lun: lun.into(),
        consumer: a.clone(),
        family: "vsphere_datastore".into(),
        entity: entity.into(),
        author: "admin".into(),
    };
    lot.lun_links = vec![link("uuid-2", "bad\0entity"), link("uuid-1", "datastore1")];
    let note = |note_id: &str, closed_by: &str| BundleUpgradeNote {
        version: "0.23.0".into(),
        note_id: note_id.into(),
        closed_at: String::new(),
        closed_by: closed_by.into(),
    };
    lot.upgrade_notes_closed = vec![note("n2", "bad\0admin"), note("n1", "admin")];
    let key = |target: &str, host_key: &str| BundleNetconfigHostKey {
        target: target.into(),
        host_key: host_key.into(),
    };
    lot.netconfig_host_keys = vec![key(&b, "ssh-ed25519 bad\0key"), key(&a, "ssh-ed25519 AAAA")];
    lot.netconfig_versions = vec![
        version(&a, "2026-11-01T00:00:00Z", "bad\0profile"),
        version(&a, "2026-11-02T00:00:00Z", "cisco_ios"),
    ];
    let token = |name: &str, hash: &str| BundleApiToken {
        name: name.into(),
        prefix: "dmk_test".into(),
        token_hash: hash.into(),
        scope: "read".into(),
        created_at: None,
        revoked_at: None,
        user: None,
    };
    lot.api_tokens = vec![token("bad\0name", "AAAAAAAA"), token("ci", "AQEBAQEB")];

    let target_dir = tempfile::tempdir().unwrap();
    let (pool, cipher) = instance(&target_dir).await;
    let report = restore(&pool, &cipher, &lot, true).await.expect("restauration");
    assert!(report.applied, "{report:#?}");
    for name in [
        "topology_corrections",
        "topology_rules",
        "lun_links",
        "upgrade_notes_closed",
        "netconfig_host_keys",
        "netconfig_versions",
        "api_tokens",
    ] {
        assert_eq!(section(&report, name), (1, 1, 1), "{name} : {report:#?}");
    }
    assert_eq!(count(&pool, "targets").await, 2);
    for table in [
        "topology_corrections",
        "topology_rules",
        "lun_links",
        "upgrade_notes_closed",
        "netconfig_state",
        "netconfig_versions",
        "api_tokens",
    ] {
        assert_eq!(count(&pool, table).await, 1, "{table} : la ligne valable est restaurée");
    }
}

/// Mille éléments sous point de reprise, chacun libéré : aucun ne reste, et un
/// élément annulé ne défait que lui. Sur les deux moteurs.
#[tokio::test]
async fn pg_les_points_de_reprise_sont_liberes_au_fil_des_elements() {
    let dir = tempfile::tempdir().unwrap();
    let (pool, _) = instance(&dir).await;
    let mut tx = pool.begin().await.unwrap();
    for i in 0..1000 {
        tx.savepoint().await.unwrap();
        let written = db::query("INSERT INTO settings (key, value) VALUES (?, ?)")
            .bind(format!("sp-{i}"))
            .bind(b"1".to_vec())
            .execute(&mut *tx)
            .await
            .map(|_| ());
        tx.settle(written).await.unwrap().unwrap();
        assert!(!tx.has_savepoint());
    }
    // Un élément refusé (clé en double) : défait seul, transaction utilisable.
    tx.savepoint().await.unwrap();
    let duplicate = db::query("INSERT INTO settings (key, value) VALUES ('sp-0', ?)")
        .bind(b"2".to_vec())
        .execute(&mut *tx)
        .await;
    assert!(tx.settle(duplicate).await.unwrap().is_err());
    assert!(!tx.has_savepoint());
    // Un point de reprise oublié est libéré par le suivant : jamais deux.
    tx.savepoint().await.unwrap();
    tx.savepoint().await.unwrap();
    tx.release_savepoint().await.unwrap();
    // Plus aucun `dm_item` : y revenir est une erreur.
    let left = db::query("ROLLBACK TO SAVEPOINT dm_item").execute(&mut *tx).await;
    assert!(left.is_err(), "un point de reprise est resté ouvert");
    drop(tx);
    let written: i64 = db::query_scalar("SELECT COUNT(*) FROM settings WHERE key LIKE 'sp-%'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(written, 0, "transaction abandonnée : rien n'est écrit");
}
