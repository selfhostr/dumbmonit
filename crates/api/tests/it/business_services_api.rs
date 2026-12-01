//! Tests d'intégration des services métier : cycle de vie, validation, état
//! calculé depuis les composants, arbre sans cycle, droits, lien avec les SLO
//! et l'alerte facultative.

use crate::common;

use axum::http::StatusCode;
use dumbmonit_server::business::{self, engine};
use dumbmonit_server::db::{self, Db};
use serde_json::{Value, json};

use common::TestApp;

async fn create_target(app: &TestApp, cookie: &str, name: &str, address: &str) -> i64 {
    let reply = app
        .post(
            "/api/targets",
            json!({ "name": name, "address": address, "kind": "dummy" }),
            Some(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "target: {}", reply.body);
    reply.body["id"].as_i64().expect("target id")
}

async fn create_service(app: &TestApp, cookie: &str, body: Value) -> Value {
    let reply = app.post("/api/business-services", body, Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "service: {}", reply.body);
    reply.body
}

/// Un moniteur sondé une fois, sain ou en panne.
async fn probed(pool: &Db, id: i64, error: Option<&str>) {
    db::query("UPDATE targets SET last_probe_at = ?, last_error = ? WHERE id = ?")
        .bind(db::now_iso_z())
        .bind(error)
        .bind(id)
        .execute(pool)
        .await
        .expect("sonde enregistrée");
}

/// Surcharges qui coupent `service_down` pour la cible.
async fn muted_count(pool: &Db, target: i64) -> i64 {
    db::query_scalar::<i64>(
        "SELECT COUNT(*) FROM rule_overrides
         WHERE rule_uid = 'service_down' AND target_id = ? AND enabled = 0",
    )
    .bind(target)
    .fetch_one(pool)
    .await
    .expect("surcharges")
}

#[tokio::test]
async fn a_service_lives_from_creation_to_deletion() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let smtp = create_target(&app, &admin, "SMTP", "10.0.0.1").await;
    let imap = create_target(&app, &admin, "IMAP", "10.0.0.2").await;
    probed(&app.db, smtp, None).await;
    probed(&app.db, imap, None).await;

    let created = create_service(
        &app,
        &admin,
        json!({
            "name": " Mail ",
            "description": "Mailboxes",
            "group": "Business",
            "aggregation": "all",
            "components": [smtp, imap, smtp]
        }),
    )
    .await;
    let id = created["id"].as_i64().expect("service id");
    let target_id = created["target_id"].as_i64().expect("monitor id");
    assert_eq!(created["name"], "Mail");
    assert_eq!(created["aggregation"], "all");
    assert_eq!(created["alert"], true, "alert on by default");
    assert_eq!(created["components"], json!([smtp, imap]), "duplicates dropped");
    assert_eq!(created["state"], "ok");
    assert!(created["cause"].is_null());
    assert_eq!((created["total"].as_i64(), created["healthy"].as_i64()), (Some(2), Some(2)));
    assert_eq!(created["tree"]["children"].as_array().map(Vec::len), Some(2));
    assert_eq!(created["tree"]["kind"], "business");

    // La cible du service est un moniteur comme les autres.
    let monitor = app.get(&format!("/api/targets/{target_id}"), Some(&admin)).await;
    assert_eq!(monitor.status, StatusCode::OK, "{}", monitor.body);
    assert_eq!(monitor.body["kind"], "business");
    assert_eq!(monitor.body["group_name"], "Business");

    let list = app.get("/api/business-services", Some(&admin)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body.as_array().map(Vec::len), Some(1));

    let updated = app
        .put(
            &format!("/api/business-services/{id}"),
            json!({
                "name": "Mail platform",
                "aggregation": "at_least",
                "min_ok": 1,
                "alert": false,
                "components": [imap]
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    assert_eq!(updated.body["name"], "Mail platform");
    assert_eq!(updated.body["aggregation"], "at_least");
    assert_eq!(updated.body["components"], json!([imap]));
    let renamed = app.get(&format!("/api/targets/{target_id}"), Some(&admin)).await;
    assert_eq!(renamed.body["name"], "Mail platform");

    let deleted = app.delete(&format!("/api/business-services/{id}"), Some(&admin)).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.get(&format!("/api/business-services/{id}"), Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.get(&format!("/api/targets/{target_id}"), Some(&admin)).await.status,
        StatusCode::NOT_FOUND,
        "the monitor goes with the service"
    );
    // Les composants, eux, restent.
    let kept = app.get(&format!("/api/targets/{imap}"), Some(&admin)).await;
    assert_eq!(kept.status, StatusCode::OK);

    // Création, modification et suppression passent au journal d'audit.
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    let actions: Vec<Value> =
        audit.body.as_array().expect("audit").iter().map(|e| e["action"].clone()).collect();
    for verb in ["created", "updated", "deleted"] {
        let action = format!("business_service.{verb}");
        assert!(actions.contains(&json!(action)), "{action}: {actions:?}");
    }
}

#[tokio::test]
async fn a_service_stays_out_of_configuration_files() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let smtp = create_target(&app, &admin, "SMTP", "10.0.0.1").await;
    let created =
        create_service(&app, &admin, json!({ "name": "Mail", "components": [smtp] })).await;
    let monitor = app.get(&format!("/api/targets/{}", created["target_id"]), Some(&admin)).await;
    let address = monitor.body["address"].as_str().expect("address").to_string();

    // L'export ne la contient pas : sans ses composants, la cible ne dit rien.
    let export = app.get("/api/config/export?format=json", Some(&admin)).await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.body);
    let kinds: Vec<&str> = export.body["config"]["targets"]
        .as_array()
        .map(|targets| targets.iter().filter_map(|t| t["kind"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(kinds, vec!["dummy"], "{}", export.body);

    // Et un fichier qui en déclare une est refusé, avec une explication.
    let declared = format!(
        "version: 1\ntargets:\n  - kind: business\n    address: '{address}'\n    name: Mail\n    \
         interval_secs: 60\n    enabled: true\n"
    );
    let body = json!({ "yaml": declared, "prune": false });
    let refused = app.post("/api/config/plan", body, Some(&admin)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    assert!(refused.body.to_string().contains("business service"), "{}", refused.body);
}

#[tokio::test]
async fn the_state_follows_the_components_and_names_the_cause() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let a = create_target(&app, &admin, "Node A", "10.0.1.1").await;
    let b = create_target(&app, &admin, "Node B", "10.0.1.2").await;
    let c = create_target(&app, &admin, "Node C", "10.0.1.3").await;
    for id in [a, b, c] {
        probed(&app.db, id, None).await;
    }
    let all = create_service(
        &app,
        &admin,
        json!({ "name": "Strict", "aggregation": "all", "components": [a, b, c] }),
    )
    .await;
    let cluster = create_service(
        &app,
        &admin,
        json!({ "name": "Cluster", "aggregation": "at_least", "min_ok": 2,
                "components": [a, b, c] }),
    )
    .await;
    let all_id = all["id"].as_i64().unwrap();
    let cluster_id = cluster["id"].as_i64().unwrap();
    assert_eq!(all["state"], "ok");

    probed(&app.db, c, Some("Timed out after 5s")).await;
    let strict = app.get(&format!("/api/business-services/{all_id}"), Some(&admin)).await;
    assert_eq!(strict.body["state"], "down");
    assert!(strict.body["cause"].as_str().unwrap().contains("Node C"), "{}", strict.body);
    let counts = (strict.body["total"].as_i64(), strict.body["healthy"].as_i64());
    assert_eq!(counts, (Some(3), Some(2)));
    let leaf = &strict.body["tree"]["children"][2];
    assert_eq!(leaf["state"], "down");
    assert_eq!(leaf["reason"], "Timed out after 5s");

    let degraded = app.get(&format!("/api/business-services/{cluster_id}"), Some(&admin)).await;
    assert_eq!(degraded.body["state"], "warning", "two of three still hold");

    probed(&app.db, b, Some("Timed out after 5s")).await;
    let failed = app.get(&format!("/api/business-services/{cluster_id}"), Some(&admin)).await;
    assert_eq!(failed.body["state"], "down");
    assert!(failed.body["cause"].as_str().unwrap().contains("Only 1 of 3"));
}

#[tokio::test]
async fn services_nest_and_the_tree_stays_acyclic() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.2.1").await;
    let db_node = create_target(&app, &admin, "Database", "10.0.2.2").await;
    probed(&app.db, web, None).await;
    probed(&app.db, db_node, Some("Timed out after 5s")).await;

    let storage =
        create_service(&app, &admin, json!({ "name": "Storage", "components": [db_node] })).await;
    let storage_id = storage["id"].as_i64().unwrap();
    let storage_target = storage["target_id"].as_i64().unwrap();
    let shop = create_service(
        &app,
        &admin,
        json!({ "name": "Shop", "components": [web, storage_target] }),
    )
    .await;
    let shop_id = shop["id"].as_i64().unwrap();
    let shop_target = shop["target_id"].as_i64().unwrap();
    assert_eq!(shop["state"], "down");
    let inner = &shop["tree"]["children"][1];
    assert_eq!(inner["name"], "Storage");
    assert_eq!(inner["children"][0]["name"], "Database");
    assert_eq!(inner["children"][0]["state"], "down");

    // Storage ne peut pas contenir Shop, qui le contient.
    let cycle = app
        .put(
            &format!("/api/business-services/{storage_id}"),
            json!({ "name": "Storage", "components": [shop_target] }),
            Some(&admin),
        )
        .await;
    assert_eq!(cycle.status, StatusCode::BAD_REQUEST, "{}", cycle.body);
    // Ni se contenir lui-même.
    let itself = app
        .put(
            &format!("/api/business-services/{shop_id}"),
            json!({ "name": "Shop", "components": [shop_target] }),
            Some(&admin),
        )
        .await;
    assert_eq!(itself.status, StatusCode::BAD_REQUEST, "{}", itself.body);
}

#[tokio::test]
async fn invalid_requests_are_refused() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.3.1").await;
    let post = |body: Value| app.post("/api/business-services", body, Some(&admin));

    let nameless = post(json!({ "name": "", "components": [web] })).await;
    assert_eq!(nameless.status, StatusCode::BAD_REQUEST);
    let empty = post(json!({ "name": "Empty", "components": [] })).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        post(json!({ "name": "Ghost", "components": [web, 9999] })).await.status,
        StatusCode::BAD_REQUEST,
        "an unknown component"
    );
    assert_eq!(
        post(json!({ "name": "Too many", "aggregation": "at_least", "min_ok": 2,
                     "components": [web] }))
        .await
        .status,
        StatusCode::BAD_REQUEST,
        "2 healthy components out of 1"
    );

    create_service(&app, &admin, json!({ "name": "Web", "components": [web] })).await;
    assert_eq!(
        post(json!({ "name": "Web", "components": [web] })).await.status,
        StatusCode::CONFLICT,
        "names are unique"
    );
    assert_eq!(
        app.get("/api/business-services/9999", Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn readers_read_and_only_writers_write() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.4.1").await;
    let body = json!({ "name": "Site", "components": [web] });
    let service = create_service(&app, &admin, body).await;
    let id = service["id"].as_i64().unwrap();
    let viewer = app.viewer_cookie(&admin).await;

    assert_eq!(app.get("/api/business-services", Some(&viewer)).await.status, StatusCode::OK);
    assert_eq!(
        app.get(&format!("/api/business-services/{id}"), Some(&viewer)).await.status,
        StatusCode::OK
    );
    let body = json!({ "name": "Other", "components": [web] });
    assert_eq!(
        app.post("/api/business-services", body.clone(), Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.put(&format!("/api/business-services/{id}"), body, Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.delete(&format!("/api/business-services/{id}"), Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(app.get("/api/business-services", None).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_alert_is_optional_per_service() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.5.1").await;
    let silent = create_service(
        &app,
        &admin,
        json!({ "name": "Silent", "alert": false, "components": [web] }),
    )
    .await;
    let loud = create_service(&app, &admin, json!({ "name": "Loud", "components": [web] })).await;

    let muted = |target: i64| muted_count(&app.db, target);
    let silent_target = silent["target_id"].as_i64().unwrap();
    let loud_target = loud["target_id"].as_i64().unwrap();
    assert_eq!(muted(silent_target).await, 1, "service_down is switched off for it");
    assert_eq!(muted(loud_target).await, 0);

    // Rallumer l'alerte lève la surcharge.
    let id = silent["id"].as_i64().unwrap();
    let reply = app
        .put(
            &format!("/api/business-services/{id}"),
            json!({ "name": "Silent", "alert": true, "components": [web] }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(muted(silent_target).await, 0);
}

#[tokio::test]
async fn a_service_is_a_target_for_slos() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.6.1").await;
    let body = json!({ "name": "Site", "components": [web] });
    let service = create_service(&app, &admin, body).await;
    let target = service["target_id"].as_i64().unwrap();

    let slo = app
        .post(
            "/api/slos",
            json!({
                "name": "Site availability",
                "objective": 99.9,
                "window_days": 30,
                "scope": { "targets": [target], "groups": [] }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(slo.status, StatusCode::CREATED, "{}", slo.body);
    assert_eq!(slo.body["members"], json!([target]));
}

#[tokio::test]
async fn state_changes_are_kept_with_their_cause() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let web = create_target(&app, &admin, "Web", "10.0.7.1").await;
    probed(&app.db, web, None).await;
    let body = json!({ "name": "Site", "components": [web] });
    let service = create_service(&app, &admin, body).await;
    let id = service["id"].as_i64().unwrap();
    let target = service["target_id"].as_i64().unwrap();

    // Le premier calcul, à la création, a posé l'état « ok ».
    let first = app.get(&format!("/api/business-services/{id}"), Some(&admin)).await;
    assert_eq!(first.body["history"][0]["state"], "ok");
    assert!(first.body["state_since"].is_string());

    probed(&app.db, web, Some("Timed out after 5s")).await;
    let node = engine::refresh(&app.db, target).await.expect("calcul").expect("service");
    assert_eq!(node.state, business::State::Down);
    // Un second calcul au même état n'ajoute rien au journal.
    engine::refresh(&app.db, target).await.expect("calcul");

    let detail = app.get(&format!("/api/business-services/{id}"), Some(&admin)).await;
    let history = detail.body["history"].as_array().unwrap();
    assert_eq!(history.len(), 2, "{history:?}");
    assert_eq!(history[0]["state"], "down", "newest first");
    assert!(history[0]["cause"].as_str().unwrap().contains("Web"));
    assert_eq!(history[1]["state"], "ok");
    assert!(detail.body["state_since"].is_string());
}
