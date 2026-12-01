//! Corrélation d'événements : les règles se créent, se relisent, se modifient
//! et se suppriment par l'API ; seuls un administrateur ou la permission
//! `monitors.manage` les écrivent ; une alerte symptôme expose sa cause ; et
//! les règles partent dans la sauvegarde puis reviennent à l'identique.
//! Le raisonnement lui-même (qui est cause, qui est symptôme) est testé hors
//! ligne, dans `alerting::correlate` et `alerting::cycle`.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::http::StatusCode;
use chrono::Utc;
use dumbmonit_server::alerting::correlate::{CorrelationRule, CorrelationScope};
use dumbmonit_server::alerting::group::AlertOutcome;
use dumbmonit_server::alerting::machine::{AlertState, Phase};
use dumbmonit_server::alerting::model::Severity;
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use serde_json::{Value, json};

use crate::common;

fn power_cut() -> Value {
    json!({
        "name": "Power cut",
        "cause": { "include": [{ "field": "rule", "value": "ups_on_battery" }] },
        "symptom": {
            "include": [
                { "field": "rule", "value": "http_down" },
                { "field": "rule", "value": "host_down" }
            ],
            "exclude": [{ "field": "tag", "key": "role", "value": "lab" }]
        },
        "scope": { "kind": "site" },
        "window_secs": 300
    })
}

#[tokio::test]
async fn a_correlation_rule_goes_through_its_whole_life() {
    let app = common::TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let created = app.post("/api/alerts/correlations", power_cut(), Some(&admin)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = created.body["id"].as_i64().expect("id");
    assert_eq!(created.body["enabled"], json!(true), "enabled unless said otherwise");
    assert_eq!(created.body["scope"], json!({ "kind": "site" }));
    assert_eq!(created.body["symptom"]["include"].as_array().map(Vec::len), Some(2));

    // Même nom : refusé, sans créer de seconde règle.
    let twice = app.post("/api/alerts/correlations", power_cut(), Some(&admin)).await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{}", twice.body);

    // Un filtre sans condition exigée désignerait toute l'instance.
    let mut loose = power_cut();
    loose["name"] = json!("Loose");
    loose["cause"] = json!({ "exclude": [{ "field": "rule", "value": "x" }] });
    let refused = app.post("/api/alerts/correlations", loose, Some(&admin)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);

    let mut edited = power_cut();
    edited["scope"] = json!({ "kind": "tag", "key": "rack" });
    edited["window_secs"] = json!(600);
    edited["enabled"] = json!(false);
    edited["hold_secs"] = json!(120);
    let uri = format!("/api/alerts/correlations/{id}");
    let updated = app.put(&uri, edited, Some(&admin)).await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);

    let listed = app.get("/api/alerts/correlations", Some(&admin)).await;
    assert_eq!(listed.status, StatusCode::OK);
    let rules = listed.body.as_array().expect("list");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["scope"], json!({ "kind": "tag", "key": "rack" }));
    assert_eq!(rules[0]["window_secs"], json!(600));
    assert_eq!(rules[0]["enabled"], json!(false));
    assert_eq!(rules[0]["hold_secs"], json!(120));

    // Plus de dix minutes de retenue : refusé.
    let mut long = power_cut();
    long["hold_secs"] = json!(601);
    let refused = app.put(&uri, long, Some(&admin)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);

    let missing = app.put("/api/alerts/correlations/9999", power_cut(), Some(&admin)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(&uri, Some(&admin)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.delete(&uri, Some(&admin)).await.status, StatusCode::NOT_FOUND);
    let empty = app.get("/api/alerts/correlations", Some(&admin)).await;
    assert_eq!(empty.body, json!([]));

    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    let actions: Vec<Value> =
        audit.body.as_array().expect("audit").iter().map(|e| e["action"].clone()).collect();
    for verb in ["created", "updated", "deleted"] {
        let action = format!("alert_correlation.{verb}");
        assert!(actions.contains(&json!(action)), "{action}: {actions:?}");
    }
}

#[tokio::test]
async fn a_viewer_reads_the_rules_but_does_not_write_them() {
    let app = common::TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;

    let refused = app.post("/api/alerts/correlations", power_cut(), Some(&viewer)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

    let created = app.post("/api/alerts/correlations", power_cut(), Some(&admin)).await;
    assert_eq!(created.status, StatusCode::CREATED);
    let listed = app.get("/api/alerts/correlations", Some(&viewer)).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.body.as_array().map(Vec::len), Some(1));

    let id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/alerts/correlations/{id}");
    assert_eq!(app.delete(&uri, Some(&viewer)).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_symptom_names_its_cause_in_the_active_alerts() {
    let app = common::TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let now = Utc::now();

    let target = app
        .post(
            "/api/targets",
            json!({ "name": "web", "address": "10.0.0.8", "kind": "dummy" }),
            Some(&admin),
        )
        .await;
    assert_eq!(target.status, StatusCode::CREATED, "{}", target.body);
    let web = target.body["id"].as_i64().unwrap();

    let outcome = AlertOutcome {
        fingerprint: "host_down@0000000000000008".to_string(),
        rule_uid: "host_down".to_string(),
        rule_name: "Host down".to_string(),
        target_id: Some(web),
        target_name: "web".to_string(),
        series_key: "dumbmonit_http_up{target=\"8\"}".to_string(),
        labels: BTreeMap::from([("target".to_string(), web.to_string())]),
        state: AlertState {
            phase: Phase::Firing,
            condition_since: Some(now),
            firing_since: Some(now),
            last_eval_at: Some(now),
            suppressed: true,
            suppressed_by: Some(web),
            correlated_to: Some("ups_on_battery@0000000000000008".to_string()),
            correlation_id: Some(3),
            ..AlertState::default()
        },
        severity: Severity::Critical,
        value: Some(0.0),
        score: None,
        unit: String::new(),
        operator: "<".to_string(),
        threshold: 1.0,
        channels: Vec::new(),
        repeat_interval: Some(Duration::from_secs(3600)),
        escalate_after: None,
        unacked_after: None,
        just_transitioned: true,
        recurred: false,
        detail: None,
    };
    // Sans sa règle en base, l'écriture retirerait aussitôt l'alerte.
    db::alerts::seed_builtin_rules(&app.db.db()).await.expect("built-in rules seeded");
    db::alerts::save_states(&app.db.db(), &[outcome]).await.expect("state saved");

    let listed = app.get("/api/alerts", Some(&admin)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let alert = listed
        .body
        .as_array()
        .and_then(|alerts| alerts.iter().find(|a| a["rule_uid"] == json!("host_down")))
        .unwrap_or_else(|| panic!("alert listed: {}", listed.body))
        .clone();
    assert_eq!(alert["phase"], json!("firing"), "the engine phase is untouched");
    assert_eq!(alert["effective_phase"], json!("suppressed"));
    assert_eq!(alert["suppressed_by"], json!(web));
    assert_eq!(alert["correlated_to"], json!("ups_on_battery@0000000000000008"));
    assert_eq!(alert["correlation_id"], json!(3));
}

/// Instance nue : une base migrée et sa clé, sans routeur.
async fn instance() -> (common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

#[tokio::test]
async fn correlation_rules_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    let rule = CorrelationRule {
        id: 0,
        name: "Power cut".to_string(),
        enabled: false,
        cause: serde_json::from_value(power_cut()["cause"].clone()).expect("cause"),
        symptom: serde_json::from_value(power_cut()["symptom"].clone()).expect("symptom"),
        scope: CorrelationScope::Tag { key: "rack".to_string() },
        window_secs: 300,
        hold_secs: 120,
    };
    db::correlations::insert(&source, &rule).await.expect("insertion");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.alert_correlations.len(), 1);
    assert_eq!(exported.summary().get("alert_correlations"), Some(&1));

    let (target, cipher, _other) = instance().await;
    let report = restore(&target, &cipher, &exported, true).await.expect("restauration");
    let section =
        report.sections.iter().find(|s| s.section == "alert_correlations").expect("section");
    assert_eq!(section.created, 1, "{section:?}");

    let restored = db::correlations::list(&target).await.expect("lecture");
    assert_eq!(restored.len(), 1);
    assert_eq!(CorrelationRule { id: 0, ..restored[0].clone() }, rule);

    // Relire le même lot ne change rien.
    let again = restore(&target, &cipher, &exported, true).await.expect("relecture");
    let section =
        again.sections.iter().find(|s| s.section == "alert_correlations").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 0, 1), "{section:?}");

    // Une règle modifiée dans le lot est réécrite, pas doublée.
    let mut changed = exported.clone();
    changed.alert_correlations[0].window_secs = 900;
    changed.alert_correlations[0].hold_secs = 0;
    let third = restore(&target, &cipher, &changed, true).await.expect("mise à jour");
    let section =
        third.sections.iter().find(|s| s.section == "alert_correlations").expect("section");
    assert_eq!((section.created, section.updated), (0, 1), "{section:?}");
    let restored = db::correlations::list(&target).await.expect("lecture");
    assert_eq!(restored.len(), 1);
    assert_eq!((restored[0].window_secs, restored[0].hold_secs), (900, 0));
}
