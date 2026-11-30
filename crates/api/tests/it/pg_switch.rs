//! Bascule de moteur dans les deux sens, sur le serveur PostgreSQL des tests
//! (`DUMBMONIT_TEST_DATABASE_URL`, job « Rust (PostgreSQL) » de la CI) :
//!
//! * `dumbmonit db copy --to sqlite:` : une base PostgreSQL remplie par
//!   l'aller (`pg_copy.rs`) revient dans un fichier SQLite neuf, ligne pour
//!   ligne, identités comprises ; un fichier existant est refusé ;
//! * la bascule de l'interface : programmée par l'API, faite par le
//!   démarrage (`switch::prepare`), SQLite → PostgreSQL puis retour, l'ancien
//!   fichier gardé de côté.
//!
//! Sans serveur PostgreSQL, ces tests ne font rien.

use std::panic::AssertUnwindSafe;
use std::path::Path;

use axum::http::StatusCode;
use dumbmonit_server::db;
use dumbmonit_server::db::switch::{self, Engine, Outcome};
use futures::FutureExt;
use serde_json::json;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{AssertSqlSafe, SqlitePool};

use crate::common::{self, PASSWORD, TestApp};
use crate::pg_copy::{SECRET, drop_pg, fresh_pg, seeded};

/// URL de la base de test `name`, sur le serveur des tests.
fn url_of(name: &str) -> String {
    let base = std::env::var("DUMBMONIT_TEST_DATABASE_URL").expect("serveur PostgreSQL");
    let mut url = reqwest::Url::parse(base.trim()).expect("URL PostgreSQL");
    url.set_path(name);
    url.to_string()
}

/// Lignes de chaque table d'un fichier SQLite, tables triées par nom.
async fn counts(path: &Path) -> Vec<(String, i64)> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let sqlite = SqlitePool::connect_with(options).await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&sqlite)
    .await
    .unwrap();
    let mut out = Vec::with_capacity(tables.len());
    for table in tables {
        let sql = format!("SELECT count(*) FROM \"{table}\"");
        let rows: i64 = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(&sqlite).await.unwrap();
        out.push((table, rows));
    }
    sqlite.close().await;
    out
}

/// Cibles (secrets chiffrés compris) et historique d'alertes (réels).
type Sample = (Vec<(i64, String, Option<Vec<u8>>)>, Vec<(String, f64, String)>);

const TARGETS: &str = "SELECT id, name, credential_enc FROM targets ORDER BY id";
const HISTORY: &str = "SELECT fingerprint, value, reason FROM alert_history ORDER BY id";

/// Quelques valeurs à comparer octet pour octet entre deux fichiers.
async fn sample(path: &Path) -> Sample {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let sqlite = SqlitePool::connect_with(options).await.unwrap();
    let targets = sqlx::query_as(TARGETS).fetch_all(&sqlite).await.unwrap();
    let history = sqlx::query_as(HISTORY).fetch_all(&sqlite).await.unwrap();
    sqlite.close().await;
    (targets, history)
}

async fn sequence(path: &Path, table: &str) -> i64 {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let sqlite = SqlitePool::connect_with(options).await.unwrap();
    let seq: i64 = sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = ?")
        .bind(table)
        .fetch_one(&sqlite)
        .await
        .unwrap();
    sqlite.close().await;
    seq
}

#[tokio::test]
async fn pg_copy_back_to_sqlite_keeps_every_row() {
    let (app, pool, path) = seeded().await;
    pool.close().await;
    let Some((conn, target, name)) = fresh_pg().await else { return };
    let back = app._dir.path().join("retour.db");
    let checks = AssertUnwindSafe(async {
        db::copy::copy(&path, target.clone(), 7).await.expect("aller");
        let report = db::copy::copy_to_sqlite(target.clone(), &back, 7).await.expect("retour");
        println!("{report}");
        assert_eq!(counts(&back).await, counts(&path).await, "mêmes lignes partout");
        assert_eq!(sample(&back).await, sample(&path).await, "mêmes valeurs");
        assert!(report.rows() > 30, "{report}");
        // Le plancher `AUTOINCREMENT` de la cible supprimée suit le voyage.
        assert!(sequence(&back, "targets").await >= sequence(&path, "targets").await);
        // Un fichier déjà là n'est jamais écrasé.
        let again = db::copy::copy_to_sqlite(target.clone(), &back, 7).await.unwrap_err();
        assert!(format!("{again:#}").contains("already exists"), "{again:#}");
        // Le fichier copié s'ouvre comme une base du serveur.
        let reopened = db::open(&back).await.expect("ouverture");
        let cipher = db::init_cipher(&reopened, SECRET).await.expect("même secret");
        let sql = "SELECT credential_enc FROM targets WHERE name = 'NAS'";
        let row: (Vec<u8>,) =
            sqlx::query_as(sql).fetch_one(reopened.sqlite().unwrap()).await.unwrap();
        let plain = cipher.decrypt(&row.0).unwrap();
        assert!(String::from_utf8_lossy(&plain).contains("s3cr3t-NAS"));
        reopened.close().await;
    })
    .catch_unwind()
    .await;
    drop_pg(conn, &name).await;
    if let Err(panic) = checks {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn pg_switch_from_the_web_interface_both_ways() {
    let (app, pool, path) = seeded().await;
    let Some((conn, _, name)) = fresh_pg().await else { return };
    let url = url_of(&name);
    let checks = AssertUnwindSafe(round_trip(app, pool, &path, &url)).catch_unwind().await;
    drop_pg(conn, &name).await;
    if let Err(panic) = checks {
        std::panic::resume_unwind(panic);
    }
}

async fn round_trip(app: TestApp, pool: SqlitePool, path: &Path, url: &str) {
    let admin = app.admin_cookie().await;
    let before = counts(path).await;

    // Essai, puis bascule programmée vers PostgreSQL.
    let body = json!({ "url": url });
    let reply = app.post("/api/settings/database/test", body, Some(&admin)).await;
    assert_eq!(reply.body["ok"], true, "{}", reply.body);
    assert!(reply.body["server_version"].is_string(), "{}", reply.body);
    let body = json!({ "to": "postgres", "url": url, "password": PASSWORD });
    let reply = app.post("/api/settings/database/switch", body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body["pending"]["state"], "scheduled");
    assert!(!reply.body.to_string().contains(url), "{}", reply.body);
    let raw = std::fs::read_to_string(switch::path(app._dir.path())).unwrap();
    assert!(!raw.contains(url), "l'URL est chiffrée : {raw}");

    // Redémarrage : la copie est faite avant d'ouvrir la base.
    pool.close().await;
    app.db.close().await;
    let TestApp { _dir: dir, .. } = app;
    let mut config = common::base_config(dir.path());
    let outcome = switch::prepare(&mut config, SECRET).await.expect("démarrage");
    let Some(Outcome::Switched { from: Engine::Sqlite, to: Engine::Postgres, rows }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert!(rows > 30);
    assert_eq!(config.database_url.as_deref(), Some(url));
    let pg = db::postgres::open(url, 2).await.expect("PostgreSQL");
    switch::record_outcome(&pg, outcome.as_ref().unwrap()).await;
    let app = common::build(dir, config, pg).await;
    let admin = app.admin_cookie().await;
    let reply = app.get("/api/settings/database", Some(&admin)).await;
    assert_eq!(reply.body["engine"], "postgres", "{}", reply.body);
    assert!(reply.body["pending"].is_null(), "{}", reply.body);
    let last = &reply.body["last_switch"];
    assert_eq!((last["from"].as_str(), last["to"].as_str()), (Some("sqlite"), Some("postgres")));
    assert_eq!(last["rows"].as_u64(), Some(rows));

    // Et retour vers SQLite : nouveau fichier, l'ancien gardé à côté.
    let body = json!({ "to": "sqlite", "password": PASSWORD });
    let reply = app.post("/api/settings/database/switch", body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let added = json!({ "name": "Ajoutée sur PostgreSQL", "address": "10.0.0.7", "kind": "dummy" });
    let reply = app.post("/api/targets", added, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    app.db.close().await;
    let TestApp { _dir: dir, .. } = app;
    let mut config = common::base_config(dir.path());
    let outcome = switch::prepare(&mut config, SECRET).await.expect("démarrage");
    let back = matches!(outcome, Some(Outcome::Switched { to: Engine::Sqlite, .. }));
    assert!(back, "{outcome:?}");
    assert!(config.database_url.is_none(), "de nouveau sur SQLite");
    let kept: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("dumbmonit.db.before-switch-"))
        // Les fichiers -wal et -shm de SQLite suivent le fichier principal.
        .filter(|name| !name.ends_with("-wal") && !name.ends_with("-shm"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    // L'ancien fichier est intact, au journal d'audit près : la bascule y est inscrite avant la copie.
    let sans_audit = |all: Vec<(String, i64)>| -> Vec<(String, i64)> {
        all.into_iter().filter(|(t, _)| t != "audit_log").collect()
    };
    let old = sans_audit(counts(&dir.path().join(&kept[0])).await);
    assert_eq!(old, sans_audit(before.clone()), "ancien fichier intact");
    let now = counts(path).await;
    let targets = |all: &[(String, i64)]| all.iter().find(|(t, _)| t == "targets").unwrap().1;
    assert_eq!(targets(&now), targets(&before) + 1, "la cible ajoutée sur PostgreSQL revient");
    let reopened = db::open(path).await.expect("nouveau fichier");
    db::init_cipher(&reopened, SECRET).await.expect("même secret");
    assert_eq!(switch::load(dir.path()).unwrap().engine, Engine::Sqlite);
    assert!(switch::load(dir.path()).unwrap().url.is_none(), "l'URL est oubliée");
    reopened.close().await;
}
