//! Le serveur MCP applique la portée du propriétaire du jeton, comme l'API REST.
//!
//! Le scénario : mode MSP, deux clients, Acme et Beta, un équipement et une
//! alerte chacun. Le jeton `write` d'un opérateur d'Acme ne doit, par
//! l'assistant, ni lire ni toucher quoi que ce soit de Beta ; les outils qui
//! couvrent toute l'instance lui sont refusés.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use dumbmonit_server::db;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::TestApp;

const SECRET_NAME: &str = "beta-secret-nas";

async fn created(app: &TestApp, admin: &str, uri: &str, body: Value) -> Value {
    let reply = app.post(uri, body, Some(admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{uri}: {}", reply.body);
    reply.body
}

/// Identifiant d'une ressource tout juste créée.
async fn created_id(app: &TestApp, admin: &str, uri: &str, body: Value) -> i64 {
    created(app, admin, uri, body).await["id"].as_i64().expect("id")
}

/// Appelle un outil du serveur MCP avec un jeton ; rend le résultat.
async fn tool(app: &TestApp, token: &str, name: &str, arguments: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": { "name": name, "arguments": arguments } });
    let request = Request::builder()
        .method("POST")
        .uri("/api/mcp")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{name}");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let reply: Value = serde_json::from_slice(&bytes).expect("réponse JSON-RPC");
    assert!(reply.get("error").is_none(), "{name}: {reply}");
    reply["result"].clone()
}

#[tokio::test]
async fn the_assistant_of_a_client_operator_never_reaches_another_client() {
    let dir = tempfile::tempdir().unwrap();
    let config = common::base_config(dir.path());
    let pool = crate::common::open_db(&config.database_path()).await;
    let app = common::build(dir, config, pool.clone()).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;

    let acme = created_id(&app, &admin, "/api/clients", json!({ "name": "Acme" })).await;
    let beta = created_id(&app, &admin, "/api/clients", json!({ "name": "Beta" })).await;
    let reply = app.put("/api/clients/settings", json!({ "enabled": true }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let device = |name: &str, address: &str, client: i64| {
        json!({ "name": name, "address": address, "kind": "dummy", "client_id": client })
    };
    let a1 = device("acme-router", "10.1.0.1", acme);
    let a1 = created_id(&app, &admin, "/api/targets", a1).await;
    let b1 = device(SECRET_NAME, "10.77.77.77", beta);
    let b1 = created_id(&app, &admin, "/api/targets", b1).await;
    for (fingerprint, target) in [("fp-acme", a1), ("fp-beta", b1)] {
        db::query(
            "INSERT INTO alert_state (fingerprint, rule_uid, target_id, series_key, labels, phase,
                                      severity, firing_since, last_eval_at)
             VALUES (?, 'host_down', ?, ?, ?, 'firing', 'critical',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind(fingerprint)
        .bind(target)
        .bind(format!("{{target=\"{target}\"}}"))
        .bind(format!("{{\"target\":\"{target}\"}}"))
        .execute(&pool)
        .await
        .unwrap();
    }

    // Olga, opératrice d'Acme, qui gère tous les dossiers… de son client.
    let olga = json!({ "username": "olga", "role": "operator",
                       "password": "olga-mot-de-passe-solide" });
    let olga = created_id(&app, &admin, "/api/users", olga).await;
    let members = json!({ "members": [olga] });
    let reply = app.put(&format!("/api/clients/{acme}"), members, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let team = json!({ "name": "Ops", "members": [olga],
                       "grants": [{ "folder": "*", "level": "manage" }] });
    created(&app, &admin, "/api/teams", team).await;
    // Son jeton `write`, créé par un administrateur puis rattaché à elle :
    // c'est le cas d'un compte rétrogradé après avoir créé ses jetons. Il ne
    // fait plus que lire, et ne lit que ce qu'elle voit.
    let token = json!({ "name": "bot", "scope": "write" });
    let token = created(&app, &admin, "/api/tokens", token).await;
    let secret = token["secret"].as_str().unwrap().to_string();
    db::query("UPDATE api_tokens SET user_id = ? WHERE id = ?")
        .bind(olga)
        .bind(token["id"].as_i64().unwrap())
        .execute(&pool)
        .await
        .unwrap();

    // Lectures : Acme seulement.
    for name in ["list_devices", "get_status", "list_alerts", "list_silences"] {
        let result = tool(&app, &secret, name, json!({})).await;
        assert_eq!(result["isError"], false, "{name}: {result}");
        let text = result.to_string();
        assert!(!text.contains(SECRET_NAME) && !text.contains("fp-beta"), "{name}: {text}");
    }
    let listed = tool(&app, &secret, "list_devices", json!({})).await.to_string();
    assert!(listed.contains("acme-router"), "{listed}");
    let hidden = tool(&app, &secret, "get_device", json!({ "id": b1 })).await;
    assert_eq!(hidden["isError"], true, "{hidden}");

    // Aucun geste n'aboutit, et surtout pas sur Beta.
    let ack = |fingerprint: &str| json!({ "fingerprint": fingerprint, "hours": 1 });
    let refused = tool(&app, &secret, "acknowledge_alert", ack("fp-beta")).await;
    assert_eq!(refused["isError"], true, "{refused}");
    let dismiss = json!({ "fingerprint": "fp-beta" });
    let dismissed = tool(&app, &secret, "dismiss_alert", dismiss).await;
    assert_eq!(dismissed["isError"], true, "{dismissed}");
    for (name, arguments) in [
        ("silence_device", json!({ "id": b1, "hours": 1 })),
        ("set_device_enabled", json!({ "id": b1, "enabled": false })),
        ("probe_device", json!({ "id": b1 })),
    ] {
        let result = tool(&app, &secret, name, arguments).await;
        assert_eq!(result["isError"], true, "{name}: {result}");
    }
    let enabled: i64 = db::query_scalar("SELECT enabled FROM targets WHERE id = ?")
        .bind(b1)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(enabled, 1, "l'équipement de Beta n'a pas été touché");

    // Ce qui couvre toute l'instance : refusé.
    for name in ["list_agents", "list_heartbeats", "list_status_pages"] {
        let result = tool(&app, &secret, name, json!({})).await;
        assert_eq!(result["isError"], true, "{name}: {result}");
        let text = result.to_string();
        assert!(text.contains("whole instance"), "{name}: {text}");
    }
}
