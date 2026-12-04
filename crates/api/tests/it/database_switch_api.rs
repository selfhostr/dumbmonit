//! Réglages → Base de données : état, essai d'une base, bascule programmée,
//! annulation et redémarrage, réservés à une session d'administrateur. Et ce
//! que le démarrage fait d'une bascule qui échoue : l'ancienne base reste.
//!
//! La bascule réussie, dans les deux sens, est dans `pg_switch.rs` (il lui
//! faut un serveur PostgreSQL).

use std::time::Duration;

use axum::http::StatusCode;
use dumbmonit_server::db::switch::{self, Engine, Outcome, PendingState};
use dumbmonit_server::{db, lifecycle};
use serde_json::{Value, json};

use crate::common::{self, PASSWORD, TestApp};

const SETTINGS: &str = "/api/settings/database";
const SWITCH: &str = "/api/settings/database/switch";
const TEST: &str = "/api/settings/database/test";
const SECRET: &str = "secret-de-test-suffisamment-long";

fn engine_of(app: &TestApp) -> &'static str {
    if app.db.dialect().is_postgres() { "postgres" } else { "sqlite" }
}

async fn audit_actions(app: &TestApp, cookie: &str) -> Vec<String> {
    let reply = app.get("/api/auth/audit", Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let entries = reply.body.as_array().cloned().unwrap_or_default();
    entries.iter().filter_map(|e| e["action"].as_str().map(str::to_string)).collect()
}

#[tokio::test]
async fn the_database_settings_describe_the_running_engine() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;

    let before = app.get(SETTINGS, Some(&admin)).await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.body);
    let monitors = before.body["monitors"].as_u64().expect("nombre de moniteurs");
    for (name, address) in [("Switch", "10.0.0.1"), ("NAS", "10.0.0.2")] {
        let body = json!({ "name": name, "address": address, "kind": "dummy" });
        let reply = app.post("/api/targets", body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }

    let reply = app.get(SETTINGS, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert_eq!(body["engine"], engine_of(&app));
    assert_eq!(body["managed_by_env"], false);
    assert_eq!(body["monitors"].as_u64(), Some(monitors + 2));
    assert_eq!(body["recommendation"], json!({ "suggest_postgres": false, "reasons": [] }));
    assert!(body["pending"].is_null() && body["last_switch"].is_null(), "{body}");
    if engine_of(&app) == "sqlite" {
        assert!(body["sqlite_size_bytes"].as_u64().is_some_and(|size| size > 0), "{body}");
    } else {
        assert!(body["sqlite_size_bytes"].is_null(), "{body}");
    }

    // Réservé aux administrateurs, en session.
    assert_eq!(app.get(SETTINGS, Some(&viewer)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(SETTINGS, None).await.status, StatusCode::UNAUTHORIZED);
    let probe = json!({ "url": "postgres://u:p@127.0.0.1:1/dm" });
    let reply = app.post(TEST, probe, Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_test_never_repeats_the_password() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let body = json!({ "url": "postgres://dumbmonit:topsecret@127.0.0.1:1/dm" });
    let reply = app.post(TEST, body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["ok"], false);
    let error = reply.body["error"].as_str().expect("message");
    assert!(!error.is_empty() && !error.contains("topsecret"), "{error}");
}

#[tokio::test]
async fn a_switch_asks_for_the_password_and_can_be_cancelled() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let current = engine_of(&app);
    let other = if current == "sqlite" { "postgres" } else { "sqlite" };
    let unreachable = "postgres://dumbmonit:topsecret@127.0.0.1:1/dm";

    let body = json!({ "to": other, "url": unreachable, "password": "pas-le-bon" });
    let reply = app.post(SWITCH, body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);

    let body = json!({ "to": current, "url": unreachable, "password": PASSWORD });
    let reply = app.post(SWITCH, body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "déjà ce moteur : {}", reply.body);

    if current == "sqlite" {
        // Vers PostgreSQL, la base est essayée d'abord ; l'erreur ne répète
        // ni l'URL ni le mot de passe.
        let body = json!({ "to": "postgres", "url": unreachable, "password": PASSWORD });
        let reply = app.post(SWITCH, body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        assert!(!reply.body.to_string().contains("topsecret"), "{}", reply.body);
        for body in [
            json!({ "to": "postgres", "password": PASSWORD }),
            json!({ "to": "postgres", "url": "mysql://h/db", "password": PASSWORD }),
        ] {
            let reply = app.post(SWITCH, body, Some(&admin)).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
        }
        assert!(!switch::path(app._dir.path()).exists(), "rien d'inscrit");
        return;
    }

    // Sur PostgreSQL : retour vers SQLite programmé, puis annulé.
    let body = json!({ "to": "sqlite", "password": PASSWORD });
    let reply = app.post(SWITCH, body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let pending = &reply.body["pending"];
    assert_eq!(pending["to"], "sqlite");
    assert_eq!(pending["state"], "scheduled");
    assert!(pending["error"].is_null() && pending["requested_at"].is_string(), "{pending}");
    assert!(pending.get("url").is_none(), "{pending}");
    let reply = app.delete(SWITCH, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body["pending"].is_null(), "{}", reply.body);
    let actions = audit_actions(&app, &admin).await;
    for action in ["database.switch_scheduled", "database.switch_cancelled"] {
        assert!(actions.iter().any(|a| a == action), "{action} : {actions:?}");
    }
}

#[tokio::test]
async fn a_restart_asks_for_the_password_then_stops_the_server() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let restart = "/api/settings/database/restart";

    let reply = app.post(restart, json!({ "password": "pas-le-bon" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!lifecycle::restart_requested(), "pas d'arrêt sans le mot de passe");

    let reply = app.post(restart, json!({ "password": PASSWORD }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body, json!({ "restarting": true }));
    tokio::time::timeout(Duration::from_secs(5), lifecycle::wait_for_restart())
        .await
        .expect("arrêt demandé");
    let actions = audit_actions(&app, &admin).await;
    assert!(actions.iter().any(|a| a == "server.restart"), "{actions:?}");
}

/// Une bascule qui échoue au démarrage laisse le fichier SQLite intact et en
/// service, inscrit l'erreur (sans le mot de passe) et n'est pas retentée.
#[tokio::test]
async fn a_failed_switch_keeps_the_sqlite_database() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = common::base_config(dir.path());
    let pool = db::open(&config.database_path()).await.unwrap();
    let cipher = db::init_cipher(&pool, SECRET).await.unwrap();
    let salt = switch::instance_salt(&pool).await.unwrap();
    pool.close().await;
    let before = std::fs::read(config.database_path()).unwrap();
    let sealed = switch::seal(&cipher, "postgres://dumbmonit:topsecret@127.0.0.1:1/dm").unwrap();
    switch::schedule(dir.path(), &salt, Engine::Postgres, Some(sealed)).unwrap();

    let outcome = switch::prepare(&mut config, SECRET).await.expect("démarrage");
    let error = match outcome {
        Some(Outcome::Failed { to: Engine::Postgres, error }) => error,
        other => panic!("{other:?}"),
    };
    assert!(!error.contains("topsecret"), "{error}");
    assert!(config.database_url.is_none(), "toujours sur SQLite");
    assert_eq!(std::fs::read(config.database_path()).unwrap(), before, "fichier intact");
    let file = switch::load(dir.path()).unwrap();
    assert_eq!(file.engine, Engine::Sqlite);
    let pending = file.pending.expect("bascule gardée");
    assert_eq!(pending.state, PendingState::Failed);
    assert_eq!(pending.error.as_deref(), Some(error.as_str()));
    let raw = std::fs::read_to_string(switch::path(dir.path())).unwrap();
    assert!(!raw.contains("topsecret"), "{raw}");

    assert_eq!(switch::prepare(&mut config, SECRET).await.unwrap(), None, "pas retentée");

    // L'échec s'affiche dans l'interface, et s'efface.
    let pool = common::open_db(&config.database_path()).await;
    let app = common::build(dir, config, pool).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    let reply = app.get(SETTINGS, Some(&admin)).await;
    let pending: &Value = &reply.body["pending"];
    assert_eq!(pending["state"], "failed", "{}", reply.body);
    assert_eq!(pending["to"], "postgres");
    let reply = app.delete(SWITCH, Some(&admin)).await;
    assert!(reply.body["pending"].is_null(), "{}", reply.body);
}
