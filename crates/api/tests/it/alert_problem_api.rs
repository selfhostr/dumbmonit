//! Tests d'intégration des gestes manuels sur un problème en cours : sévérité
//! choisie à la main et fermeture forcée. Les routes, leurs droits, le journal
//! d'audit, l'historique, et ce que le moteur en fait (un cycle parti avant le
//! clic ne doit perdre ni l'une ni l'autre).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::Utc;
use dumbmonit_api::api;
use dumbmonit_server::alerting::group::AlertOutcome;
use dumbmonit_server::alerting::machine::{AlertState, Phase};
use dumbmonit_server::alerting::model::Severity;
use dumbmonit_server::config::Config;
use dumbmonit_server::state::{AppState, Inner};
use dumbmonit_server::{collectors, db, tsdb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const UNREACHABLE_VICTORIA: &str = "http://127.0.0.1:1";
const SECRET: &str = "secret-de-test-suffisamment-long";
const PASSWORD: &str = "mot-de-passe-du-homelab";
const VIEWER_PASSWORD: &str = "mot-de-passe-du-lecteur";

struct TestApp {
    router: Router,
    pool: crate::common::TestDb,
    admin: String,
    _dir: tempfile::TempDir,
}

async fn setup() -> TestApp {
    let dir = tempfile::tempdir().expect("temporary directory");
    let mut config = Config::from_env().expect("default configuration");
    config.data_dir = dir.path().to_path_buf();
    config.setup_code = Some("test-setup-code".into());
    config.victoria_url = Some(UNREACHABLE_VICTORIA.to_string());

    let pool = crate::common::open_db(&config.database_path()).await;
    let cipher = db::init_cipher(&pool, SECRET).await.expect("cipher initialised");
    db::alerts::seed_builtin_rules(&pool).await.expect("built-in rules seeded");

    let victoria = tsdb::Victoria::new(UNREACHABLE_VICTORIA).expect("client");
    let sink = tsdb::spawn_writer(victoria.clone(), Duration::from_secs(60));
    let mut registry = collectors::Registry::new();
    registry.register(Arc::new(collectors::DummyCollector));
    let state = AppState::new(Inner {
        config,
        pool: pool.clone(),
        cipher,
        victoria,
        sink,
        collectors: registry,
    });

    let mut app = TestApp { router: api::router(state), pool, admin: String::new(), _dir: dir };
    let (status, body) = app
        .request(
            "POST",
            "/api/auth/setup",
            Some(json!({ "setup_code": "test-setup-code", "username": "admin", "password": PASSWORD })),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "admin creation: {body}");
    app.admin = app.login("admin", PASSWORD).await;
    app
}

impl TestApp {
    async fn login(&self, username: &str, password: &str) -> String {
        let request = Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "username": username, "password": password }).to_string()))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.expect("response");
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let raw = response.headers().get(header::SET_COOKIE).expect("session cookie");
        raw.to_str().unwrap().split(';').next().unwrap().to_string()
    }

    async fn viewer(&self) -> String {
        let (status, body) = self
            .request(
                "POST",
                "/api/users",
                Some(
                    json!({ "username": "viewer", "role": "viewer", "password": VIEWER_PASSWORD }),
                ),
                Some(&self.admin),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "viewer creation: {body}");
        self.login("viewer", VIEWER_PASSWORD).await
    }

    async fn request(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        cookie: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            builder =
                builder.header(header::COOKIE, cookie).header("x-requested-with", "DumbMonit");
        }
        let request = match body {
            Some(value) => builder
                .header("content-type", "application/json")
                .body(Body::from(value.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = self.router.clone().oneshot(request).await.expect("response");
        let status = response.status();
        let bytes = response.into_body().collect().await.expect("body").to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn create_target(&self, name: &str, address: &str) -> i64 {
        let (status, body) = self
            .request(
                "POST",
                "/api/targets",
                Some(json!({ "name": name, "address": address, "kind": "dummy" })),
                Some(&self.admin),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "target refused: {body}");
        body["id"].as_i64().expect("target id")
    }

    /// Une alerte `firing`, déjà notifiée, telle que le moteur l'aurait écrite.
    fn firing_alert(fingerprint: &str, target_id: i64) -> AlertOutcome {
        let now = Utc::now();
        AlertOutcome {
            fingerprint: fingerprint.to_string(),
            rule_uid: "cpu_high".to_string(),
            rule_name: "CPU".to_string(),
            target_id: Some(target_id),
            target_name: "nas".to_string(),
            series_key: "dumbmonit_cpu_usage_percent{host=\"nas\"}".to_string(),
            labels: BTreeMap::from([
                ("host".to_string(), "nas".to_string()),
                ("target".to_string(), target_id.to_string()),
            ]),
            state: AlertState {
                phase: Phase::Firing,
                condition_since: Some(now),
                firing_since: Some(now),
                last_eval_at: Some(now),
                last_notified_at: Some(now),
                notify_count: 1,
                value: Some(97.5),
                ..AlertState::default()
            },
            severity: Severity::Warning,
            value: Some(97.5),
            score: None,
            unit: "%".to_string(),
            operator: ">".to_string(),
            threshold: 90.0,
            channels: Vec::new(),
            repeat_interval: Some(Duration::from_secs(3600)),
            escalate_after: None,
            unacked_after: None,
            just_transitioned: false,
            recurred: false,
            detail: None,
        }
    }

    async fn alert(&self, fingerprint: &str) -> Value {
        self.listed("/api/alerts", fingerprint).await
    }

    async fn listed(&self, uri: &str, fingerprint: &str) -> Value {
        let (status, body) = self.request("GET", uri, None, Some(&self.admin)).await;
        assert_eq!(status, StatusCode::OK);
        body.as_array()
            .expect("list")
            .iter()
            .find(|alert| alert["fingerprint"] == json!(fingerprint))
            .cloned()
            .unwrap_or(Value::Null)
    }
}

#[tokio::test]
async fn the_severity_can_be_set_by_hand_and_given_back_to_the_rule() {
    let app = setup().await;
    let nas = app.create_target("nas", "10.0.0.7").await;
    db::alerts::save_states(&app.pool, &[TestApp::firing_alert("cpu_high@1", nas)])
        .await
        .expect("state saved");
    let before = app.alert("cpu_high@1").await;
    assert!(before["severity_override"].is_null());
    let rule_severity = before["severity"].clone();

    let (status, body) = app
        .request(
            "PUT",
            "/api/alerts/cpu_high@1/severity",
            Some(json!({ "severity": "critical" })),
            Some(&app.admin),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["severity"], json!("critical"));
    assert_eq!(body["severity_override"], json!("critical"));
    assert_eq!(body["severity_set_by"], json!("admin"));
    assert_eq!(app.alert("cpu_high@1").await["severity"], json!("critical"));

    // Un cycle parti avant le geste réécrit la ligne : la sévérité choisie reste.
    let mut rewritten = TestApp::firing_alert("cpu_high@1", nas);
    rewritten.state.last_eval_at = Some(Utc::now());
    db::alerts::save_states(&app.pool, &[rewritten]).await.expect("state rewritten");
    let stored = db::alerts::load_states(&app.pool).await.expect("states loaded");
    let state = &stored.iter().find(|a| a.fingerprint == "cpu_high@1").unwrap().state;
    assert_eq!(state.severity_override, Some(Severity::Critical));

    let (status, body) = app
        .request(
            "PUT",
            "/api/alerts/cpu_high@1/severity",
            Some(json!({ "severity": "urgent" })),
            Some(&app.admin),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = app
        .request(
            "PUT",
            "/api/alerts/cpu_high@1/severity",
            Some(json!({ "severity": null })),
            Some(&app.admin),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["severity_override"].is_null());
    assert_eq!(body["severity"], rule_severity);

    let (status, audit) = app.request("GET", "/api/auth/audit", None, Some(&app.admin)).await;
    assert_eq!(status, StatusCode::OK);
    let changes = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["action"] == json!("alert.severity_changed"))
        .count();
    assert_eq!(changes, 2, "{audit}");
}

#[tokio::test]
async fn a_closed_alert_leaves_the_list_and_the_engine_keeps_it_closed() {
    let app = setup().await;
    let nas = app.create_target("nas", "10.0.0.7").await;
    db::alerts::save_states(&app.pool, &[TestApp::firing_alert("cpu_high@1", nas)])
        .await
        .expect("state saved");

    let (status, body) =
        app.request("POST", "/api/alerts/cpu_high@1/close", None, Some(&app.admin)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["closed_by"], json!("admin"));
    assert_eq!(body["target_id"], json!(nas));
    assert!(app.alert("cpu_high@1").await.is_null(), "no longer active");

    // L'historique dit qui l'a fermée.
    let (status, history) =
        app.request("GET", "/api/alerts/history", None, Some(&app.admin)).await;
    assert_eq!(status, StatusCode::OK);
    let entry = history
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["fingerprint"] == json!("cpu_high@1"))
        .cloned()
        .expect("history entry");
    assert_eq!(entry["to_phase"], json!("resolved"));
    assert_eq!(entry["reason"], json!("closed by admin"));
    assert_eq!(entry["notified"], json!(false));

    // Le journal d'audit aussi.
    let (_, audit) = app.request("GET", "/api/auth/audit", None, Some(&app.admin)).await;
    assert!(
        audit.as_array().unwrap().iter().any(|entry| entry["action"] == json!("alert.closed")
            && entry["subject"] == json!("cpu_high@1")),
        "{audit}"
    );

    // Un cycle parti avant le clic réécrit `firing` : la base garde la fermeture.
    let mut raced = TestApp::firing_alert("cpu_high@1", nas);
    raced.state.last_eval_at = Some(Utc::now());
    db::alerts::save_states(&app.pool, &[raced]).await.expect("state rewritten");
    assert!(app.alert("cpu_high@1").await.is_null(), "still closed after an engine write");
    let stored = db::alerts::load_states(&app.pool).await.expect("states loaded");
    let state = &stored.iter().find(|a| a.fingerprint == "cpu_high@1").unwrap().state;
    assert_eq!(state.phase, Phase::Resolved);
    assert_eq!(state.closed_by.as_deref(), Some("admin"));

    // La condition retombe (le moteur écrit `ok` sans date de condition) : la
    // marque s'efface, la prochaine occurrence sera une alerte neuve.
    let mut calm = TestApp::firing_alert("cpu_high@1", nas);
    calm.state.phase = Phase::Ok;
    calm.state.condition_since = None;
    calm.state.firing_since = None;
    calm.state.last_eval_at = Some(Utc::now());
    db::alerts::save_states(&app.pool, &[calm]).await.expect("state calm");
    let stored = db::alerts::load_states(&app.pool).await.expect("states loaded");
    let state = &stored.iter().find(|a| a.fingerprint == "cpu_high@1").unwrap().state;
    assert!(!state.is_closed(), "cleared once the condition fell");

    // Une alerte qui n'est plus active ne se ferme pas deux fois.
    let (status, _) =
        app.request("POST", "/api/alerts/cpu_high@1/close", None, Some(&app.admin)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_viewer_can_neither_close_nor_change_the_severity() {
    let app = setup().await;
    let nas = app.create_target("nas", "10.0.0.7").await;
    db::alerts::save_states(&app.pool, &[TestApp::firing_alert("cpu_high@1", nas)])
        .await
        .expect("state saved");
    let viewer = app.viewer().await;
    let (status, _) =
        app.request("POST", "/api/alerts/cpu_high@1/close", None, Some(&viewer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = app
        .request(
            "PUT",
            "/api/alerts/cpu_high@1/severity",
            Some(json!({ "severity": "info" })),
            Some(&viewer),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = app.request("POST", "/api/alerts/cpu_high@1/close", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!app.alert("cpu_high@1").await.is_null(), "still active");
}
