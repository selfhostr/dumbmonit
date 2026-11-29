//! Réception Telegraf de bout en bout : jetons de réception, écriture par les
//! trois sorties de Telegraf, rattachement des hôtes, limites et import d'un
//! `telegraf.conf`.

use std::io::Write;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::TestApp;

/// Requête brute, telle que Telegraf l'envoie.
async fn send(
    app: &TestApp,
    uri: &str,
    auth: Option<&str>,
    gzip: bool,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method("POST").uri(uri);
    if let Some(auth) = auth {
        builder = builder.header(header::AUTHORIZATION, auth);
    }
    if gzip {
        builder = builder.header(header::CONTENT_ENCODING, "gzip");
    }
    let request = builder.body(Body::from(body)).unwrap();
    let response = app.router.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

async fn device(app: &TestApp, cookie: &str, name: &str, address: &str) -> i64 {
    let reply = app
        .post(
            "/api/targets",
            // Le registre du harnais est réduit : un équipement de démonstration
            // suffit, le rattachement se fait par adresse quel que soit le type.
            json!({ "name": name, "address": address, "kind": "dummy" }),
            Some(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body["id"].as_i64().expect("identifiant")
}

async fn token(app: &TestApp, cookie: &str) -> (i64, String) {
    let reply = app.post("/api/telegraf/tokens", json!({ "name": "lab" }), Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let secret = reply.body["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("dmi_"));
    (reply.body["id"].as_i64().unwrap(), secret)
}

#[tokio::test]
async fn ingestion_authentifiee_et_rattachee() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    device(&app, &admin, "Web 01", "tg-web01").await;
    let (id, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");
    let line = b"cpu,host=TG-Web01,cpu=cpu-total usage_idle=97.5,usage_user=2i\n".to_vec();

    // Sans jeton, avec un jeton d'API ou inconnu : refusé avant toute lecture.
    let (status, _) = send(&app, "/api/telegraf/write", None, false, line.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) =
        send(&app, "/api/telegraf/write", Some("Bearer dmt_0011"), false, line.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let wrong = format!("Bearer dmi_{}", "0".repeat(32));
    let (status, _) = send(&app, "/api/telegraf/write", Some(&wrong), false, line.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // outputs.http, outputs.influxdb_v2 (gzip) et outputs.influxdb (Basic).
    let (status, body) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, line.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let v2 = format!("Token {secret}");
    let (status, body) = send(
        &app,
        "/api/telegraf/api/v2/write?org=x&bucket=y&precision=s",
        Some(&v2),
        true,
        gzip(b"mem,host=tg-web01 used_percent=40 1700000000\n"),
    )
    .await;
    // Horodatage de 2023 : hors de la fenêtre, refusé ligne par ligne.
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("partial write"), "{body}");
    let (status, body) =
        send(&app, "/api/telegraf/api/v2/write", Some(&v2), true, gzip(&line)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("telegraf:{secret}"));
    let basic = format!("Basic {basic}");
    let (status, _) =
        send(&app, "/api/telegraf/write?db=telegraf", Some(&basic), false, line.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) =
        send(&app, "/api/telegraf/query", Some(&basic), false, b"q=CREATE".to_vec()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["results"][0]["statement_id"], 0);

    // Dernière utilisation notée, empreinte jamais montrée.
    let list = app.get("/api/telegraf/tokens", Some(&admin)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body[0]["last_used_at"].is_string(), "{}", list.body);
    assert!(list.body[0].get("secret").is_none() && list.body[0].get("token_hash").is_none());

    // Révoqué : refusé.
    let revoked = app.delete(&format!("/api/telegraf/tokens/{id}"), Some(&admin)).await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);
    let (status, _) = send(&app, "/api/telegraf/write", Some(&bearer), false, line).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn hote_inconnu_puis_rattache() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let target = device(&app, &admin, "NAS", "tg-nas").await;
    let (_, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");
    let body = b"disk,host=tg-ghost-7781,path=/ used=1\ndisk,host=tg-nas,path=/ used=2\n# c\n";

    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, body.to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = reply["error"].as_str().unwrap();
    assert!(
        message.contains("1 of 2 lines rejected") && message.contains("tg-ghost-7781"),
        "{message}"
    );

    let hosts = app.get("/api/telegraf/hosts", Some(&admin)).await;
    let unmatched = hosts.body["unmatched"].as_array().unwrap();
    assert!(unmatched.iter().any(|u| u["host"] == "tg-ghost-7781"), "{}", hosts.body);

    let missing = app
        .put(
            "/api/telegraf/hosts",
            json!({ "hosts": [{ "host": "x", "target_id": 999_999 }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);
    let saved = app
        .put(
            "/api/telegraf/hosts",
            json!({ "hosts": [{ "host": "TG-Ghost-7781", "target_id": target }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(saved.body["hosts"][0]["host"], "tg-ghost-7781");
    assert!(
        !saved.body["unmatched"].as_array().unwrap().iter().any(|u| u["host"] == "tg-ghost-7781")
    );

    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, body.to_vec()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
}

#[tokio::test]
async fn limites_de_taille() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let (_, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");

    let big = vec![b'a'; 1024 * 1024 + 10];
    let (status, _) = send(&app, "/api/telegraf/write", Some(&bearer), false, big).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    // Bombe : 9 Mio de zéros compressés en quelques kilo-octets.
    let bomb = gzip(&vec![b'0'; 9 * 1024 * 1024]);
    assert!(bomb.len() < 1024 * 1024);
    let (status, _) = send(&app, "/api/telegraf/write", Some(&bearer), true, bomb).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let many: String = (0..10_001).map(|i| format!("m,host=h v={i}\n")).collect();
    let (status, _) =
        send(&app, "/api/telegraf/write", Some(&bearer), true, gzip(many.as_bytes())).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, _) =
        send(&app, "/api/telegraf/write?precision=weeks", Some(&bearer), false, b"m v=1".to_vec())
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn gestion_reservee_aux_administrateurs() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    assert_eq!(app.get("/api/telegraf/tokens", None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/telegraf/tokens", Some(&viewer)).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get("/api/telegraf/hosts", Some(&viewer)).await.status, StatusCode::FORBIDDEN);
    token(&app, &admin).await;
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    assert_eq!(audit.status, StatusCode::OK);
    assert!(audit.body.to_string().contains("telegraf.token_created"), "{}", audit.body);
}

#[tokio::test]
async fn import_d_un_telegraf_conf() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let conf = r#"
[agent]
  hostname = "tg-import-host"
[[inputs.cpu]]
[[inputs.ping]]
  urls = ["192.0.2.10"]
[[inputs.http_response]]
  urls = ["https://www.example.org/"]
  password = "hunter2"
[[inputs.docker]]
"#;
    let preview = app
        .post("/api/targets/import/telegraf?dry_run=true", json!({ "conf": conf }), Some(&admin))
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.body);
    let rows = preview.body["rows"].as_array().unwrap();
    let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap_or("-")).collect();
    // Entrées dans l'ordre alphabétique du fichier lu ; l'hôte en tête.
    assert_eq!(kinds, ["telegraf", "http", "ping", "-"]);
    assert_eq!(rows[1]["status"], "ok", "{}", preview.body);
    assert_eq!(rows[3]["status"], "skipped");
    assert!(!preview.body.to_string().contains("hunter2"));

    let applied = app
        .post("/api/targets/import/telegraf?rows=2", json!({ "conf": conf }), Some(&admin))
        .await;
    assert_eq!(applied.status, StatusCode::CREATED, "{}", applied.body);
    assert_eq!(applied.body["created"], 1);

    let bad =
        app.post("/api/targets/import/telegraf", json!({ "conf": "x = [" }), Some(&admin)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}
