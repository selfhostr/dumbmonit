//! Réception Telegraf de bout en bout : jetons de réception, écriture par les
//! trois sorties de Telegraf, rattachement des hôtes, limites et import d'un
//! `telegraf.conf`.

use std::io::Write;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use dumbmonit_server::db::{self, Db};
use dumbmonit_server::{collectors, telegraf};

use crate::common::{self, TestApp};

/// Instance au registre réduit, avec le type « hôte Telegraf », et sa base
/// pour y poser des équipements directement.
async fn lab() -> (TestApp, Db, String) {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let config = common::base_config(dir.path());
    let pool = db::open(&config.database_path()).await.expect("base");
    let mut registry = collectors::Registry::new();
    registry.register(Arc::new(collectors::DummyCollector));
    registry.register(Arc::new(collectors::telegraf::TelegrafCollector));
    let app = common::build_with_registry(dir, config, pool.clone(), registry).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    (app, pool, admin)
}

/// Un équipement du type donné, posé en base.
async fn device(pool: &Db, kind: &str, name: &str, address: &str) -> i64 {
    db::query_scalar(
        "INSERT INTO targets (name, address, kind, group_name) VALUES (?, ?, ?, '') RETURNING id",
    )
    .bind(name)
    .bind(address)
    .bind(kind)
    .fetch_one(pool)
    .await
    .expect("équipement")
}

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

async fn token(app: &TestApp, cookie: &str) -> (i64, String) {
    let reply = app.post("/api/telegraf/tokens", json!({ "name": "lab" }), Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let secret = reply.body["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("dmi_"));
    (reply.body["id"].as_i64().unwrap(), secret)
}

#[tokio::test]
async fn ingestion_authentifiee_et_rattachee() {
    let (app, pool, admin) = lab().await;
    device(&pool, "telegraf", "Web 01", "tg-web01").await;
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
    // Horodatage de 2023 : hors de la fenêtre ; rien d'écrit, donc 400.
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("no line written"), "{body}");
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
    let (app, pool, admin) = lab().await;
    let target = device(&pool, "telegraf", "NAS", "tg-nas").await;
    let (_, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");
    let ghost = b"disk,host=tg-ghost-7781,path=/ used=1\n".to_vec();
    let body = b"disk,host=tg-ghost-7781,path=/ used=1\ndisk,host=tg-nas,path=/ used=2\n# c\n";

    // Écriture partielle : 204, pour que Telegraf ne renvoie pas le lot.
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, body.to_vec()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
    // Rien d'écrit : 400, la raison lisible dans le journal de Telegraf.
    let (status, reply) = send(&app, "/api/telegraf/write", Some(&bearer), false, ghost).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = reply["error"].as_str().unwrap();
    assert!(
        message.contains("1 of 1 lines rejected") && message.contains("\"tg-ghost-7781\" is not"),
        "{message}"
    );

    let hosts = app.get("/api/telegraf/hosts", Some(&admin)).await;
    let unmatched = hosts.body["unmatched"].as_array().unwrap();
    let noted = unmatched.iter().find(|u| u["host"] == "tg-ghost-7781").expect("hôte noté");
    assert!(noted["lines"].as_u64().unwrap() >= 2, "{}", hosts.body);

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

    // La table vient de changer : l'annuaire en mémoire est relu aussitôt.
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, body.to_vec()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
}

#[tokio::test]
async fn rattachement_automatique_limite_aux_hotes_telegraf() {
    let (app, pool, admin) = lab().await;
    let (_, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");
    // Un équipement d'un autre type porte ce nom : pas de rattachement seul.
    let router = device(&pool, "dummy", "tg-router", "tg-router").await;
    let line = |host: &str| format!("cpu,host={host} usage_idle=1\n").into_bytes();

    let (status, existing) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, line("tg-router")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, absent) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, line("tg-nowhere")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Même réponse, au nom près : rien ne dit qu'un équipement existe.
    assert_eq!(
        existing["error"].as_str().unwrap().replace("tg-router", "X"),
        absent["error"].as_str().unwrap().replace("tg-nowhere", "X")
    );

    // Un équipement ajouté depuis est vu sans attendre la fin du cache.
    device(&pool, "telegraf", "Late", "tg-late").await;
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, line("tg-late")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");

    // La table de correspondance reste un choix explicite, vers tout type.
    let saved = app
        .put(
            "/api/telegraf/hosts",
            json!({ "hosts": [{ "host": "tg-router", "target_id": router }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, line("tg-router")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
    let settings = telegraf::load(&pool).await.unwrap();
    assert_eq!(telegraf::resolve(&pool, &settings, "TG-Router").await.unwrap(), Some(router));
}

#[tokio::test]
async fn plafond_de_nouvelles_series_par_jeton() {
    let (app, pool, admin) = lab().await;
    device(&pool, "telegraf", "Busy", "tg-busy").await;
    let (_, secret) = token(&app, &admin).await;
    let bearer = format!("Bearer {secret}");
    let (_, other) = token(&app, &admin).await;
    let other = format!("Bearer {other}");

    // Une étiquette qui change à chaque ligne : autant de séries que de lignes.
    let cap = telegraf::budget::MAX_NEW_PER_WINDOW;
    let flood: String = (0..cap).map(|i| format!("m,host=tg-busy,id={i} v=1\n")).collect();
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), true, gzip(flood.as_bytes())).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");

    // Les séries déjà vues passent ; une nouvelle, seule, attend la fenêtre.
    let seen = b"m,host=tg-busy,id=0 v=2\n".to_vec();
    let (status, _) = send(&app, "/api/telegraf/write", Some(&bearer), false, seen).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let fresh = b"m,host=tg-busy,id=fresh v=1\n".to_vec();
    let (status, reply) =
        send(&app, "/api/telegraf/write", Some(&bearer), false, fresh.clone()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("new series limit"), "{reply}");
    // Un autre jeton a son propre plafond.
    let (status, reply) = send(&app, "/api/telegraf/write", Some(&other), false, fresh).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
}

#[tokio::test]
async fn limites_de_taille() {
    let (app, _pool, admin) = lab().await;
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
