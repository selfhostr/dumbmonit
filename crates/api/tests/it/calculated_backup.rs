//! Sauvegarde des métriques calculées (migration 0540) : elles partent dans le
//! lot, reviennent sur une instance neuve, relire le même lot ne crée rien de
//! plus, et une définition invalide est écartée et signalée. La condition
//! guidée d'une règle voyage avec les réglages de la règle.

use dumbmonit_server::alerting::calc_store;
use dumbmonit_server::alerting::calculated::Calculation;
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use serde_json::json;

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

fn ratio() -> Calculation {
    Calculation::Ratio {
        numerator: "dumbmonit_mem_used_bytes".into(),
        denominator: "dumbmonit_mem_total_bytes".into(),
        percent: true,
        on: None,
    }
}

#[tokio::test]
async fn calculated_metrics_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    calc_store::insert(&source, "memory_used_percent", "Memory in use", "%", &ratio())
        .await
        .expect("insertion");
    calc_store::insert(
        &source,
        "traffic",
        "",
        "",
        &Calculation::Sum { inputs: vec!["rx".into(), "tx".into()], group_by: None },
    )
    .await
    .expect("insertion");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.calculated_metrics.len(), 2);
    assert_eq!(exported.summary().get("calculated_metrics"), Some(&2));

    let (target, cipher, _other) = instance().await;
    let report = restore(&target, &cipher, &exported, true).await.expect("restauration");
    let section =
        report.sections.iter().find(|s| s.section == "calculated_metrics").expect("section");
    assert_eq!(section.created, 2, "{section:?}");

    let restored = calc_store::list(&target).await.expect("lecture");
    let memory = restored.iter().find(|d| d.name == "memory_used_percent").expect("définition");
    assert_eq!(memory.description, "Memory in use");
    assert_eq!(memory.unit, "%");
    assert_eq!(memory.calculation, ratio());

    // Relire le même lot ne change rien.
    let again = restore(&target, &cipher, &exported, true).await.expect("relecture");
    let section =
        again.sections.iter().find(|s| s.section == "calculated_metrics").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 0, 2), "{section:?}");

    // Un lot qui change une définition la met à jour.
    let mut edited = exported.clone();
    edited.calculated_metrics[0].description = "Changed".into();
    let report = restore(&target, &cipher, &edited, true).await.expect("mise à jour");
    let section =
        report.sections.iter().find(|s| s.section == "calculated_metrics").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 1, 1), "{section:?}");
}

#[tokio::test]
async fn an_invalid_definition_is_left_out_and_reported() {
    let (source, cipher, _dir) = instance().await;
    let mut bundle = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    bundle.calculated_metrics = vec![
        dumbmonit_server::backup::calculated::BundleCalculated {
            name: "Bad Name".into(),
            description: String::new(),
            unit: String::new(),
            calculation: json!({ "kind": "ratio", "numerator": "a", "denominator": "b" }),
        },
        dumbmonit_server::backup::calculated::BundleCalculated {
            name: "no_expression".into(),
            description: String::new(),
            unit: String::new(),
            calculation: json!({ "kind": "ratio", "numerator": "rate(a[5m])", "denominator": "b" }),
        },
    ];
    let report = restore(&source, &cipher, &bundle, true).await.expect("restauration");
    let section =
        report.sections.iter().find(|s| s.section == "calculated_metrics").expect("section");
    assert_eq!((section.created, section.skipped), (0, 2), "{section:?}");
    assert_eq!(section.notes.len(), 2);
    assert_eq!(calc_store::count(&source).await.unwrap(), 0);
}

#[tokio::test]
async fn a_guided_condition_travels_with_its_rule() {
    let (source, cipher, _dir) = instance().await;
    db::alerts::seed_builtin_rules(&source).await.expect("règles livrées");
    // N'importe quelle règle livrée sert de support : seul le transport de la condition compte.
    let (id, uid): (i64, String) =
        db::query_as("SELECT id, uid FROM alert_rules ORDER BY id LIMIT 1")
            .fetch_one(&source)
            .await
            .expect("une règle livrée");
    let condition =
        json!({ "type": "no_data", "metric": "dumbmonit_backup_ok", "window_secs": 600 });
    db::alerts::set_rule_condition(&source, id, Some(&condition)).await.expect("condition");
    assert_eq!(
        db::alerts::rule_conditions(&source).await.expect("lecture").get(&id),
        Some(&condition)
    );

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    let (target, cipher, _other) = instance().await;
    restore(&target, &cipher, &exported, true).await.expect("restauration");
    let new_id: i64 = db::query_scalar("SELECT id FROM alert_rules WHERE uid = ?")
        .bind(&uid)
        .fetch_one(&target)
        .await
        .expect("règle restaurée");
    assert_eq!(
        db::alerts::rule_conditions(&target).await.expect("lecture").get(&new_id),
        Some(&condition)
    );

    // L'enlever la retire des réglages, sans toucher au reste de la règle.
    db::alerts::set_rule_condition(&target, new_id, None).await.expect("retrait");
    assert!(db::alerts::rule_conditions(&target).await.expect("lecture").is_empty());
}
