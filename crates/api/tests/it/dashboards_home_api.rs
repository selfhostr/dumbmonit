//! Page d'accueil au choix (migration 0620) : la vue d'ensemble par défaut,
//! l'accueil de l'instance fixé par un administrateur à un tableau partagé, le
//! choix de chaque compte qui le surcharge, et ce qui arrive quand le tableau
//! cesse d'être partagé ou disparaît. Un compte restreint par ses équipes ne
//! reçoit jamais le tableau partagé de l'instance, et les panneaux de la vue
//! d'ensemble ne lui montrent que ses moniteurs.

use crate::common;

use axum::http::StatusCode;
use common::TestApp;
use serde_json::{Value, json};

/// Les panneaux de la vue d'ensemble, comme les pose « Start from the Overview ».
fn overview_board(name: &str, shared: bool) -> Value {
    json!({
        "name": name,
        "shared": shared,
        "widgets": [
            { "id": "figures", "type": "figures", "x": 0, "y": 0, "w": 12, "h": 2 },
            { "id": "problems", "type": "problems", "x": 0, "y": 2, "w": 8, "h": 7,
              "config": { "limit": 3 } },
            { "id": "upcoming", "type": "upcoming", "x": 8, "y": 2, "w": 4, "h": 7 },
            { "id": "services", "type": "services", "x": 0, "y": 9, "w": 4, "h": 6 },
            { "id": "sites", "type": "sites", "x": 4, "y": 9, "w": 4, "h": 6 },
            { "id": "events", "type": "events", "x": 8, "y": 9, "w": 4, "h": 6 },
            { "id": "status", "type": "status_line", "x": 0, "y": 15, "w": 4, "h": 2 }
        ]
    })
}

async fn create(app: &TestApp, cookie: &str, body: Value) -> i64 {
    let reply = app.post("/api/dashboards", body, Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body["id"].as_i64().unwrap()
}

async fn home(app: &TestApp, cookie: &str) -> Value {
    let reply = app.get("/api/dashboards/home", Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

async fn choose(app: &TestApp, cookie: &str, body: Value) -> common::Reply {
    app.put("/api/dashboards/home", body, Some(cookie)).await
}

async fn create_user(app: &TestApp, admin: &str, username: &str, role: &str) -> (i64, String) {
    let password = format!("{username}-mot-de-passe-solide");
    let reply = app
        .post(
            "/api/users",
            json!({ "username": username, "role": role, "password": password }),
            Some(admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    (reply.body["id"].as_i64().unwrap(), app.login_as(username, &password).await.cookie())
}

#[tokio::test]
async fn les_panneaux_de_la_vue_d_ensemble_se_posent_sans_reglage() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let reply = app.post("/api/dashboards", overview_board("Overview", false), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let widgets = reply.body["widgets"].as_array().expect("widgets");
    assert_eq!(widgets.len(), 7);
    assert!(widgets.iter().all(|w| w["config"] == json!({})), "{widgets:?}");
}

#[tokio::test]
async fn l_accueil_de_l_instance_et_le_choix_de_chacun() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let (_, viewer) = create_user(&app, &admin, "viewer", "viewer").await;

    // Par défaut : la vue d'ensemble pour tous.
    let start = home(&app, &viewer).await;
    assert_eq!(start["dashboard"], Value::Null);
    assert_eq!(start["source"], "default");
    assert_eq!(start["choice"], "inherit");

    // L'accueil de l'instance doit être partagé, et réservé aux administrateurs.
    let ops = create(&app, &admin, overview_board("Ops", false)).await;
    let instance = "/api/dashboards/home/instance";
    let reply = app.put(instance, json!({ "dashboard_id": ops }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let ops_uri = format!("/api/dashboards/{ops}");
    let reply = app.put(&ops_uri, overview_board("Ops", true), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = app.put(instance, json!({ "dashboard_id": ops }), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = app.put(instance, json!({ "dashboard_id": ops }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["instance_dashboard_id"], ops);

    // Le lecteur le reçoit sans rien choisir.
    let seen = home(&app, &viewer).await;
    assert_eq!(seen["source"], "instance");
    assert_eq!(seen["dashboard"]["id"], ops);
    assert_eq!(seen["dashboard"]["can_edit"], false);
    assert_eq!(seen["instance_dashboard_name"], "Ops");

    // Il garde la vue d'ensemble s'il le veut.
    let reply = choose(&app, &viewer, json!({ "choice": "overview" })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["dashboard"], Value::Null);
    assert_eq!(reply.body["source"], "account");
    assert_eq!(reply.body["instance_dashboard_id"], ops);

    // Ou l'un des siens ; jamais un tableau privé d'autrui.
    let mine = create(&app, &viewer, json!({ "name": "Mine" })).await;
    let reply = choose(&app, &viewer, json!({ "choice": "dashboard", "dashboard_id": mine })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["dashboard"]["name"], "Mine");
    assert_eq!(reply.body["choice_dashboard_id"], mine);
    let private = create(&app, &admin, json!({ "name": "Private" })).await;
    let reply =
        choose(&app, &viewer, json!({ "choice": "dashboard", "dashboard_id": private })).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    let reply = choose(&app, &viewer, json!({ "choice": "dashboard" })).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let reply = choose(&app, &viewer, json!({ "choice": "wall" })).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);

    // Son tableau supprimé : il retrouve l'accueil de l'instance.
    let reply = app.delete(&format!("/api/dashboards/{mine}"), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let back = home(&app, &viewer).await;
    assert_eq!(back["choice"], "inherit");
    assert_eq!(back["source"], "instance");

    // Le partage retiré : plus d'accueil d'instance, la vue d'ensemble revient.
    let reply = choose(&app, &viewer, json!({ "choice": "dashboard", "dashboard_id": ops })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = app.put(&ops_uri, overview_board("Ops", false), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let after = home(&app, &viewer).await;
    assert_eq!(after["dashboard"], Value::Null);
    assert_eq!(after["choice"], "inherit");
    assert_eq!(after["source"], "default");
    assert_eq!(after["instance_dashboard_id"], Value::Null);
    // Son propriétaire, lui, peut encore le choisir.
    let reply = choose(&app, &admin, json!({ "choice": "dashboard", "dashboard_id": ops })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["dashboard"]["id"], ops);

    // `null` rend la vue d'ensemble à l'instance.
    let reply = app.put(instance, json!({ "dashboard_id": null }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["instance_dashboard_id"], Value::Null);
}

#[tokio::test]
async fn un_compte_restreint_garde_son_perimetre() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let schedule = json!({ "kind": "weekly", "days": [0, 1, 2, 3, 4, 5, 6], "start_minute": 0,
                           "end_minute": 1439, "utc_offset_minutes": 0 });
    for (name, address, folder) in
        [("paris", "10.0.0.1", "Paris"), ("lyon-secret", "10.0.0.2", "Lyon")]
    {
        let body = json!({ "name": name, "address": address, "kind": "dummy",
                           "group_name": folder });
        let reply = app.post("/api/targets", body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        let target = reply.body["id"].as_i64().unwrap();
        let window = json!({ "name": format!("{name}-window"), "target_id": target,
                             "schedule": schedule });
        let reply = app.post("/api/alerts/silences", window, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    let (anna, cookie) = create_user(&app, &admin, "anna", "viewer").await;
    let team = json!({ "name": "Paris", "members": [anna],
                       "grants": [{ "folder": "Paris", "level": "read" }] });
    let reply = app.post("/api/teams", team, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    // L'instance ouvre un tableau partagé : le compte restreint ne le voit pas
    // et garde la vue d'ensemble.
    let ops = create(&app, &admin, overview_board("Ops", true)).await;
    let reply = app
        .put("/api/dashboards/home/instance", json!({ "dashboard_id": ops }), Some(&admin))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let seen = home(&app, &cookie).await;
    assert_eq!(seen["dashboard"], Value::Null);
    assert_eq!(seen["instance_dashboard_id"], Value::Null, "the shared layout stays hidden");
    let reply = choose(&app, &cookie, json!({ "choice": "dashboard", "dashboard_id": ops })).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    let reply = app
        .put("/api/dashboards/home/instance", json!({ "dashboard_id": null }), Some(&cookie))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Il fait le sien à partir de la vue d'ensemble et en fait son accueil.
    let mine = create(&app, &cookie, overview_board("Paris", false)).await;
    let reply = choose(&app, &cookie, json!({ "choice": "dashboard", "dashboard_id": mine })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["dashboard"]["widgets"].as_array().map(Vec::len), Some(7));

    // Les panneaux lisent `/overview/widgets`, filtré pour lui : rien de Lyon.
    let reply = app.get("/api/overview/widgets", Some(&cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let text = reply.body.to_string();
    assert!(text.contains("paris"), "{text}");
    assert!(!text.contains("lyon-secret"), "Lyon leaks: {text}");

    // « À venir » : les fenêtres de maintenance de ses moniteurs seulement.
    let now = chrono::Utc::now();
    let span = |at: chrono::DateTime<chrono::Utc>| at.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let uri = format!(
        "/api/alerts/silences/occurrences?from={}&to={}",
        span(now),
        span(now + chrono::TimeDelta::days(14))
    );
    let reply = app.get(&uri, Some(&cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let text = reply.body.to_string();
    assert!(text.contains("paris-window"), "{text}");
    assert!(!text.contains("lyon-secret-window"), "Lyon leaks: {text}");
}
