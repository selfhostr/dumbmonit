//! Scénarios de navigateur, côté API, face à un faux conteneur (`axum` local
//! qui répond comme `deploy/browser/` : jeton porteur, `POST /v1/run`).
//!
//! Conteneur absent ou jeton refusé : erreur de configuration. Page sur la
//! boucle locale : refusée par le serveur avant tout envoi. Vérification
//! manquée : `probe_success = 0`. Capture gardée, remplacée au passage en échec
//! suivant, conservée par un passage réussi. Secret repris seulement pour les
//! mêmes étapes et le même filtre réseau.

use crate::common;

use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dumbmonit_proto::Collector;
use dumbmonit_server::browser::{BrowserCollector, Context, Settings};
use dumbmonit_server::db::Db;
use dumbmonit_server::{collectors, db};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::TestApp;

const TOKEN: &str = "jeton-du-conteneur-de-test-assez-long-0123456789";
const PASSWORD: &str = "mot-de-passe-du-compte-web";
/// Adresse publique littérale : aucune résolution DNS, le faux conteneur ne
/// l'ouvre pas.
const ADDRESS: &str = "https://93.184.216.34";

/// Ce que le faux conteneur a reçu, et ce qu'il répond.
#[derive(Clone, Default)]
struct Sidecar {
    received: Arc<Mutex<Vec<Value>>>,
    answer: Arc<Mutex<Value>>,
    /// Vrai : répond 429, comme un conteneur à pleine capacité.
    busy: Arc<Mutex<bool>>,
}

async fn run(
    State(sidecar): State<Sidecar>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let auth = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if auth != Some(&format!("Bearer {TOKEN}")) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauthorized" })));
    }
    sidecar.received.lock().unwrap().push(body);
    if *sidecar.busy.lock().unwrap() {
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "busy" })));
    }
    (StatusCode::OK, Json(sidecar.answer.lock().unwrap().clone()))
}

async fn sidecar() -> (Sidecar, String) {
    let sidecar = Sidecar::default();
    let app = Router::new().route("/v1/run", post(run)).with_state(sidecar.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("écoute");
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (sidecar, url)
}

fn failure(image: &[u8]) -> Value {
    json!({
        "ok": false, "duration_ms": 3200, "failed_step": 3,
        "error": { "kind": "assertion", "message": "text 'Dashboard' not found" },
        "steps": [
            { "index": 1, "action": "goto", "ok": true, "duration_ms": 800, "status": 200 },
            { "index": 2, "action": "fill", "ok": true, "duration_ms": 50 },
            { "index": 3, "action": "wait_for", "ok": false, "duration_ms": 2000,
              "error": format!("text 'Dashboard' not found after typing {PASSWORD}") }
        ],
        "blocked_requests": [],
        "final_url": format!("{ADDRESS}/login?session=jeton-de-session#frag"),
        "screenshot": { "mime": "image/jpeg", "base64": BASE64.encode(image) }
    })
}

fn success() -> Value {
    json!({
        "ok": true, "duration_ms": 1500, "failed_step": null, "error": null,
        "steps": [
            { "index": 1, "action": "goto", "ok": true, "duration_ms": 800, "status": 200 },
            { "index": 2, "action": "fill", "ok": true, "duration_ms": 50 },
            { "index": 3, "action": "wait_for", "ok": true, "duration_ms": 600 }
        ],
        "blocked_requests": [], "final_url": format!("{ADDRESS}/home"), "screenshot": null
    })
}

fn steps() -> Value {
    json!([
        { "action": "goto", "url": "/login" },
        { "action": "fill", "selector": "#pass", "value": "{{secret.password}}" },
        { "action": "wait_for", "text": "Dashboard" }
    ])
}

struct Lab {
    app: TestApp,
    pool: crate::common::TestDb,
    settings: Settings,
    admin: String,
    target: i64,
}

async fn lab(url: Option<String>) -> Lab {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let mut config = common::base_config(dir.path());
    config.browser = Settings { url, token: Some(TOKEN.into()), concurrency: 2 };
    let settings = config.browser.clone();
    let pool = crate::common::open_db(&config.database_path()).await;
    let mut registry = collectors::Registry::new();
    registry.register(Arc::new(collectors::DummyCollector));
    registry.register(Arc::new(BrowserCollector::new(Context {
        pool: pool.clone(),
        settings: settings.clone(),
    })));
    let app = common::build_with_registry(dir, config, pool.clone(), registry).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    let reply = app
        .post(
            "/api/targets",
            json!({
                "name": "app login",
                "address": ADDRESS,
                "kind": "browser",
                "tags": { "steps": steps().to_string() },
                "credential": { "type": "web_login", "username": "alice", "password": PASSWORD }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let target = reply.body["id"].as_i64().expect("id");
    Lab { app, pool, settings, admin, target }
}

/// `GET` d'un contenu binaire : statut, en-têtes, octets.
async fn raw(app: &TestApp, uri: &str, cookie: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request =
        Request::get(uri).header(header::COOKIE, cookie).body(Body::empty()).expect("requête");
    let response = app.router.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.expect("corps").to_bytes().to_vec();
    (status, headers, bytes)
}

#[tokio::test]
async fn without_sidecar_a_run_is_a_configuration_error() {
    let lab = lab(None).await;
    let uri = format!("/api/targets/{}/browser/run", lab.target);
    let reply = lab.app.post(&uri, json!({}), Some(&lab.admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["ok"], false);
    assert_eq!(reply.body["error"]["kind"], "config", "{}", reply.body);
    let message = reply.body["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("browser sidecar unavailable"), "{message}");

    let target = db::targets::get(&lab.pool, &db_cipher(&lab.pool).await, lab.target)
        .await
        .unwrap()
        .unwrap();
    let collector =
        BrowserCollector::new(Context { pool: lab.pool.clone(), settings: lab.settings });
    let error = collector.probe(&target).await.unwrap_err();
    assert!(!error.means_down(), "{error:?}");
    let last =
        lab.app.get(&format!("/api/targets/{}/browser/last", lab.target), Some(&lab.admin)).await;
    assert_eq!(last.status, StatusCode::OK);
    assert!(last.body.is_null(), "nothing played, nothing stored: {}", last.body);
}

async fn db_cipher(pool: &Db) -> dumbmonit_server::crypto::Cipher {
    db::init_cipher(pool, "secret-de-test-suffisamment-long").await.expect("clé")
}

#[tokio::test]
async fn a_wrong_token_is_a_configuration_error() {
    let (sidecar, url) = sidecar().await;
    let mut lab = lab(Some(url)).await;
    lab.settings.token = Some("autre-jeton".into());
    let target = db::targets::get(&lab.pool, &db_cipher(&lab.pool).await, lab.target)
        .await
        .unwrap()
        .unwrap();
    let collector =
        BrowserCollector::new(Context { pool: lab.pool.clone(), settings: lab.settings });
    let error = collector.probe(&target).await.unwrap_err();
    assert!(error.to_string().contains("refused the token"), "{error}");
    assert!(!error.means_down());
    assert!(sidecar.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_loopback_page_is_refused_before_anything_is_sent() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    *sidecar.answer.lock().unwrap() = success();
    let reply = lab
        .app
        .post(
            "/api/browser/test",
            json!({
                "address": ADDRESS,
                "steps": [
                    { "action": "goto", "url": "/" },
                    { "action": "goto", "url": "http://127.0.0.1:8428/api/v1/admin/tsdb" }
                ],
                "credential": { "type": "none" }
            }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["error"]["kind"], "config", "{}", reply.body);
    let message = reply.body["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("allow_private_targets"), "{message}");
    assert!(sidecar.received.lock().unwrap().is_empty(), "nothing reached the sidecar");
}

#[tokio::test]
async fn a_failed_assertion_writes_probe_success_zero_and_keeps_secrets_out() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    *sidecar.answer.lock().unwrap() = failure(&[0xFF, 0xD8, 1]);
    let target = db::targets::get(&lab.pool, &db_cipher(&lab.pool).await, lab.target)
        .await
        .unwrap()
        .unwrap();
    let collector =
        BrowserCollector::new(Context { pool: lab.pool.clone(), settings: lab.settings });
    let samples = collector.probe(&target).await.expect("échantillons");
    let value = |metric: &str| samples.iter().find(|s| s.metric == metric).map(|s| s.value);
    assert_eq!(value("probe_success"), Some(0.0));
    assert_eq!(value("browser_failed_step"), Some(3.0));

    // Le conteneur a reçu le mot de passe dans une étape marquée secrète, la
    // liste des réseaux interdits, et rien d'autre de secret.
    let received = sidecar.received.lock().unwrap().clone();
    let request = &received[0];
    assert_eq!(request["steps"][0]["url"], format!("{ADDRESS}/login"));
    assert_eq!(request["steps"][1]["value"], PASSWORD);
    assert_eq!(request["steps"][1]["secret"], true);
    assert_eq!(request["network"]["allow_private"], false);
    let denied: Vec<&str> = request["network"]["deny_cidrs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(denied.contains(&"169.254.0.0/16") && denied.contains(&"127.0.0.0/8"), "{denied:?}");
    // Budget du scénario, moins l'attente d'une place et la part de la capture.
    let budget = request["timeout_ms"].as_u64().unwrap_or_default();
    assert!((58_000..=59_000).contains(&budget), "{budget}");
    assert_eq!(request["priority"], "scheduled");

    // Rien de secret dans ce qui est rangé ni dans ce que l'API rend, et
    // l'URL finale perd sa requête et son fragment.
    let last =
        lab.app.get(&format!("/api/targets/{}/browser/last", lab.target), Some(&lab.admin)).await;
    assert_eq!(last.body["final_url"], format!("{ADDRESS}/login"));
    assert!(!last.body.to_string().contains("jeton-de-session"), "{}", last.body);
    assert_eq!(last.body["ok"], false);
    assert_eq!(last.body["failed_step"], 3);
    assert_eq!(last.body["error_kind"], "assertion");
    assert!(!last.body.to_string().contains(PASSWORD), "{}", last.body);
    let stored: String =
        db::query_scalar("SELECT steps_json FROM browser_runs WHERE target_id = ?")
            .bind(lab.target)
            .fetch_one(&lab.pool)
            .await
            .unwrap();
    assert!(!stored.contains(PASSWORD), "{stored}");
}

#[tokio::test]
async fn a_busy_sidecar_skips_the_round_without_an_outage() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    *sidecar.busy.lock().unwrap() = true;
    let target = db::targets::get(&lab.pool, &db_cipher(&lab.pool).await, lab.target)
        .await
        .unwrap()
        .unwrap();
    let collector =
        BrowserCollector::new(Context { pool: lab.pool.clone(), settings: lab.settings.clone() });

    // Sain : le passage sauté est une erreur de configuration, pas une panne.
    let error = collector.probe(&target).await.unwrap_err();
    assert!(!error.means_down(), "{error:?}");
    assert!(error.to_string().contains("browser run skipped"), "{error}");

    // Déjà en panne : il le reste, avec le même message.
    let down = "Monitor unreachable: net::ERR_CONNECTION_REFUSED";
    db::targets::record_probe(&lab.pool, lab.target, Some(down)).await.unwrap();
    let error = collector.probe(&target).await.unwrap_err();
    assert!(error.means_down(), "{error:?}");
    assert_eq!(error.to_string(), down);

    // Un passage demandé depuis l'interface part en « manual ».
    let reply = lab
        .app
        .post(&format!("/api/targets/{}/browser/run", lab.target), json!({}), Some(&lab.admin))
        .await;
    assert_eq!(reply.body["error"]["kind"], "config", "{}", reply.body);
    let received = sidecar.received.lock().unwrap().clone();
    assert_eq!(received.last().unwrap()["priority"], "manual");
}

#[tokio::test]
async fn the_screenshot_is_stored_replaced_and_kept_after_a_success() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    let uri = format!("/api/targets/{}/browser/run", lab.target);
    let shot = format!("/api/targets/{}/browser/screenshot", lab.target);

    let (status, _, _) = raw(&lab.app, &shot, &lab.admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no screenshot before the first failure");

    *sidecar.answer.lock().unwrap() = failure(&[0xFF, 0xD8, 1]);
    let reply = lab.app.post(&uri, json!({}), Some(&lab.admin)).await;
    assert_eq!(reply.body["error"]["kind"], "assertion", "{}", reply.body);
    assert_eq!(reply.body["has_screenshot"], true);
    assert!(reply.body.get("screenshot").is_none(), "a stored run does not inline the image");
    assert!(!reply.body.to_string().contains(PASSWORD), "{}", reply.body);
    let (status, headers, bytes) = raw(&lab.app, &shot, &lab.admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, [0xFF, 0xD8, 1]);
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");

    // Un nouvel échec remplace la capture.
    *sidecar.answer.lock().unwrap() = failure(&[0xFF, 0xD8, 2]);
    lab.app.post(&uri, json!({}), Some(&lab.admin)).await;
    let (_, _, bytes) = raw(&lab.app, &shot, &lab.admin).await;
    assert_eq!(bytes, [0xFF, 0xD8, 2]);
    let count: i64 = db::query_scalar("SELECT COUNT(*) FROM browser_screenshots")
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);

    // Un passage réussi garde la capture du dernier échec.
    *sidecar.answer.lock().unwrap() = success();
    let reply = lab.app.post(&uri, json!({}), Some(&lab.admin)).await;
    assert_eq!(reply.body["ok"], true, "{}", reply.body);
    let last =
        lab.app.get(&format!("/api/targets/{}/browser/last", lab.target), Some(&lab.admin)).await;
    assert_eq!(last.body["ok"], true);
    assert_eq!(last.body["has_screenshot"], true);
    assert_eq!(last.body["screenshot_step"], 3);
    let (_, _, bytes) = raw(&lab.app, &shot, &lab.admin).await;
    assert_eq!(bytes, [0xFF, 0xD8, 2]);

    // Lecture ouverte au lecteur, passage réservé.
    let viewer = lab.app.viewer_cookie(&lab.admin).await;
    let reply =
        lab.app.get(&format!("/api/targets/{}/browser/last", lab.target), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = lab.app.post(&uri, json!({}), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = lab.app.post("/api/browser/test", json!({}), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_saved_secret_is_reused_only_for_the_same_steps() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    *sidecar.answer.lock().unwrap() = failure(&[0xFF, 0xD8, 9]);

    // Mêmes étapes, identifiant omis : le secret enregistré sert.
    let same = json!({ "address": ADDRESS, "steps": steps(), "target_id": lab.target });
    let reply = lab.app.post("/api/browser/test", same, Some(&lab.admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["error"]["kind"], "assertion");
    assert_eq!(reply.body["screenshot"]["mime"], "image/jpeg", "the test inlines the image");
    assert_eq!(sidecar.received.lock().unwrap()[0]["steps"][1]["value"], PASSWORD);
    // Rien n'est rangé par un essai.
    let last =
        lab.app.get(&format!("/api/targets/{}/browser/last", lab.target), Some(&lab.admin)).await;
    assert!(last.body.is_null(), "{}", last.body);

    // Étapes changées : le secret doit être ressaisi.
    let mut changed = steps();
    changed[0]["url"] = json!("https://198.51.100.7/collect");
    let reply = lab
        .app
        .post(
            "/api/browser/test",
            json!({ "address": ADDRESS, "steps": changed, "target_id": lab.target }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let reply = lab
        .app
        .post(
            "/api/browser/test",
            json!({ "address": ADDRESS, "steps": changed, "target_id": lab.target,
                    "credential": { "type": "web_login", "username": "alice" } }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "an empty password reuses the saved one");
    assert_eq!(sidecar.received.lock().unwrap().len(), 1);

    // Modifier les étapes du moniteur sans ressaisir l'identifiant : refusé.
    let reply = lab
        .app
        .put(
            &format!("/api/targets/{}", lab.target),
            json!({ "name": "app login", "address": ADDRESS, "kind": "browser",
                    "tags": { "steps": changed.to_string() } }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body.to_string().contains("Re-enter the credential"), "{}", reply.body);

    // La fiche ne rend jamais le mot de passe, seulement l'identifiant public.
    let reply = lab.app.get(&format!("/api/targets/{}", lab.target), Some(&lab.admin)).await;
    assert!(!reply.body.to_string().contains(PASSWORD), "{}", reply.body);
    assert_eq!(reply.body["credential_public"]["username"], "alice", "{}", reply.body);
    assert_eq!(reply.body["credential_public"]["has_totp"], "false", "{}", reply.body);
}

#[tokio::test]
async fn lifting_the_network_filter_requires_the_secret_again() {
    let (sidecar, url) = sidecar().await;
    let lab = lab(Some(url)).await;
    *sidecar.answer.lock().unwrap() = success();

    // Essai : même adresse et mêmes étapes, filtre réseau levé, secret omis.
    let reply = lab
        .app
        .post(
            "/api/browser/test",
            json!({ "address": ADDRESS, "steps": steps(), "target_id": lab.target,
                    "options": { "allow_private_targets": true } }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body.to_string().contains("Re-enter the credential"), "{}", reply.body);
    assert!(sidecar.received.lock().unwrap().is_empty(), "nothing reached the sidecar");

    // Modification : lever le filtre sans ressaisir l'identifiant est refusé.
    let uri = format!("/api/targets/{}", lab.target);
    let tags = json!({ "steps": steps().to_string(), "allow_private_targets": "true" });
    let reply = lab
        .app
        .put(
            &uri,
            json!({ "name": "app login", "address": ADDRESS, "kind": "browser",
                    "tags": tags.clone() }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body.to_string().contains("Re-enter the credential"), "{}", reply.body);

    // Ressaisi, le changement passe.
    let credential = json!({ "type": "web_login", "username": "alice", "password": PASSWORD });
    let reply = lab
        .app
        .put(
            &uri,
            json!({ "name": "app login", "address": ADDRESS, "kind": "browser", "tags": tags,
                    "credential": credential }),
            Some(&lab.admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}
