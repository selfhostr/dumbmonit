//! Tableaux de bord personnalisés : chacun les siens, le partage en lecture,
//! la main de l'administrateur sur les tableaux partagés, la validation de la
//! grille et le refus des jetons.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::TestApp;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

fn board(name: &str) -> Value {
    json!({
        "name": name,
        "range_secs": 86400,
        "widgets": [
            { "id": "cpu", "type": "chart", "title": "CPU", "x": 0, "y": 0, "w": 8, "h": 5,
              "config": { "series": [{ "query": "avg(dumbmonit_cpu_usage_percent)",
                                       "label": "CPU" }], "unit": "%" } },
            { "id": "top", "type": "top", "x": 8, "y": 0, "w": 4, "h": 5,
              "config": { "query": "dumbmonit_probe_duration_seconds", "limit": 5 } },
            { "id": "web", "type": "group", "x": 0, "y": 5, "w": 4, "h": 4,
              "config": { "folder": "Web" } },
            { "id": "map", "type": "map", "x": 4, "y": 5, "w": 8, "h": 6 }
        ]
    })
}

async fn create(app: &TestApp, cookie: &str, body: Value) -> Value {
    let reply = app.post("/api/dashboards", body, Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body
}

fn names(list: &Value) -> Vec<&str> {
    list.as_array().expect("liste").iter().filter_map(|d| d["name"].as_str()).collect()
}

#[tokio::test]
async fn chacun_ses_tableaux_et_le_partage_en_lecture() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;

    let ops = create(&app, &admin, board("Ops")).await;
    assert_eq!(ops["owner"], "admin");
    assert_eq!((ops["mine"].as_bool(), ops["can_edit"].as_bool()), (Some(true), Some(true)));
    assert_eq!(ops["widgets"].as_array().map(Vec::len), Some(4));
    assert_eq!(ops["widgets"][3]["config"], json!({}));
    let ops_id = ops["id"].as_i64().unwrap();

    // Un lecteur crée les siens ; il ne voit pas ceux, privés, de l'administrateur.
    let mine = create(&app, &viewer, json!({ "name": "Mine" })).await;
    assert_eq!(mine["range_secs"], 3600);
    let mine_id = mine["id"].as_i64().unwrap();
    let list = app.get("/api/dashboards", Some(&viewer)).await;
    assert_eq!(names(&list.body), vec!["Mine"]);
    let hidden = app.get(&format!("/api/dashboards/{ops_id}"), Some(&viewer)).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    // L'administrateur non plus ne voit pas un tableau privé d'autrui.
    let other = app.get(&format!("/api/dashboards/{mine_id}"), Some(&admin)).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);

    // Partagé, le tableau se lit par le lien, sans pouvoir être modifié.
    let mut shared = board("Ops");
    shared["shared"] = json!(true);
    let reply = app.put(&format!("/api/dashboards/{ops_id}"), shared, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let list = app.get("/api/dashboards", Some(&viewer)).await;
    assert_eq!(names(&list.body), vec!["Mine", "Ops"], "les siens d'abord");
    let seen = app.get(&format!("/api/dashboards/{ops_id}"), Some(&viewer)).await;
    assert_eq!(seen.status, StatusCode::OK);
    let flags = (seen.body["mine"].as_bool(), seen.body["can_edit"].as_bool());
    assert_eq!(flags, (Some(false), Some(false)));
    let uri = format!("/api/dashboards/{ops_id}");
    let refused = app.put(&uri, board("Mine too"), Some(&viewer)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let refused = app.delete(&format!("/api/dashboards/{ops_id}"), Some(&viewer)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    // Le lecteur partage le sien : l'administrateur peut le modifier, pas en
    // retirer le partage, et le tableau reste au lecteur.
    let mine_uri = format!("/api/dashboards/{mine_id}");
    let reply = app.put(&mine_uri, json!({ "name": "Mine", "shared": true }), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let wider = json!({ "name": "Mine", "shared": true, "range_secs": 604800 });
    let reply = app.put(&mine_uri, wider, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["owner"], "viewer");
    assert_eq!(reply.body["range_secs"], 604800);
    let reply = app.put(&mine_uri, json!({ "name": "Mine" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // Supprimé par son propriétaire, il disparaît pour tous.
    let gone = app.delete(&format!("/api/dashboards/{ops_id}"), Some(&admin)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let list = app.get("/api/dashboards", Some(&viewer)).await;
    assert_eq!(names(&list.body), vec!["Mine"]);
}

#[tokio::test]
async fn la_grille_est_validee_et_un_nom_sert_une_fois() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let bad_kind = json!({ "name": "X", "widgets": [
        { "id": "a", "type": "iframe", "x": 0, "y": 0, "w": 4, "h": 4 }] });
    let reply = app.post("/api/dashboards", bad_kind, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let too_wide = json!({ "name": "X", "widgets": [
        { "id": "a", "type": "map", "x": 6, "y": 0, "w": 8, "h": 4 }] });
    let reply = app.post("/api/dashboards", too_wide, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let no_query = json!({ "name": "X", "widgets": [
        { "id": "a", "type": "stat", "x": 0, "y": 0, "w": 3, "h": 2, "config": {} }] });
    let reply = app.post("/api/dashboards", no_query, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let odd_range = json!({ "name": "X", "range_secs": 42 });
    let reply = app.post("/api/dashboards", odd_range, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    // Un fichier exporté se renvoie tel quel.
    let mut exported = board("Imported");
    exported["format"] = json!("dumbmonit.dashboard");
    exported["version"] = json!(1);
    create(&app, &admin, exported.clone()).await;
    let again = app.post("/api/dashboards", exported, Some(&admin)).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
}

#[tokio::test]
async fn un_jeton_n_a_pas_de_tableaux() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let reply =
        app.post("/api/tokens", json!({ "name": "ci", "scope": "write" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let token = reply.body["secret"].as_str().expect("secret").to_string();

    for (method, body) in [("GET", None), ("POST", Some(board("Bot")))] {
        let builder = Request::builder()
            .method(method)
            .uri("/api/dashboards")
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        let request = match body {
            Some(value) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(value.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = app.router.clone().oneshot(request).await.expect("réponse");
        let status = response.status();
        let bytes = response.into_body().collect().await.expect("corps").to_bytes();
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} : {}", String::from_utf8_lossy(&bytes));
    }
}
