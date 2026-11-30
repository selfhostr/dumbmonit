//! `dumbmonit db copy` : une base SQLite réaliste (comptes, cibles avec
//! secrets chiffrés, clients, alertes, historique de tâches PBS) est copiée
//! dans une base PostgreSQL neuve, puis comparée ligne à ligne sur quelques
//! tables, octet par octet sur les BLOB, et sur les identités.
//!
//! La copie elle-même ne tourne que si `DUMBMONIT_TEST_DATABASE_URL` désigne
//! un serveur PostgreSQL (job « Rust (PostgreSQL) » de la CI) : une base au
//! nom unique y est créée puis supprimée. Les refus côté SQLite, eux, tournent
//! partout.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use dumbmonit_server::crypto::Cipher;
use dumbmonit_server::db;
use futures::FutureExt;
use serde_json::json;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, Row, SqlitePool};

use crate::common::{self, TestApp};

pub(crate) const SECRET: &str = "secret-de-test-suffisamment-long";

/// Une instance réaliste, montée par l'API puis complétée en SQL ; rend
/// l'application (qui garde le répertoire), le pool et le chemin du fichier.
pub(crate) async fn seeded() -> (TestApp, SqlitePool, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let config = common::base_config(dir.path());
    let path = config.database_path();
    let db = db::open(&path).await.unwrap();
    let pool = db.sqlite().expect("base SQLite").clone();
    let app = common::build(dir, config, db).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    app.viewer_cookie(&admin).await;

    for (name, address) in [("Switch", "10.0.0.1"), ("NAS", "10.0.0.2"), ("Proxmox", "10.0.0.3")] {
        let body = json!({
            "name": name,
            "address": address,
            "kind": "dummy",
            "credential": { "type": "snmp_community", "community": format!("s3cr3t-{name}") }
        });
        let reply = app.post("/api/targets", body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    // Une quatrième cible supprimée : `AUTOINCREMENT` ne resservira pas son id.
    let reply = app
        .post(
            "/api/targets",
            json!({"name": "Jetable", "address": "10.0.0.9", "kind": "dummy"}),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let gone = reply.body["id"].as_i64().unwrap();
    let reply = app.delete(&format!("/api/targets/{gone}"), Some(&admin)).await;
    assert!(reply.status.is_success(), "{}", reply.body);

    for sql in [
        "INSERT INTO clients (id, name, logo, sla_objective) VALUES (2, 'Acme', x'89504e470d0a1a0a00ff', 99.95)",
        "UPDATE targets SET client_id = 2 WHERE name = 'NAS'",
        // Une cible rattachée à une cible créée après elle.
        "UPDATE targets SET parent_id = (SELECT id FROM targets WHERE name = 'Proxmox') \
         WHERE name = 'Switch'",
        "INSERT INTO pbs_task_history (target_id, upid, worker_type, \"user\", starttime, status) \
         SELECT id, 'UPID:pbs:1', 'backup', 'root@pam', 1700000000, 'OK' FROM targets \
         WHERE name = 'NAS'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    // Assez de lignes pour plusieurs lots, avec des réels non triviaux.
    for i in 0..25 {
        sqlx::query(
            "INSERT INTO alert_history (fingerprint, rule_uid, target_id, from_phase, to_phase, \
             severity, value, reason, at) VALUES (?, 'cpu', 1, 'pending', 'firing', 'warning', ?, \
             'été « chaud »', '2026-11-28 10:00:00')",
        )
        .bind(format!("fp-{i}"))
        .bind(0.1 + 0.2 * f64::from(i))
        .execute(&pool)
        .await
        .unwrap();
    }
    (app, pool, path)
}

/// Base PostgreSQL au nom unique ; `None` sans serveur de test.
pub(crate) async fn fresh_pg() -> Option<(PgConnection, PgConnectOptions, String)> {
    let Ok(url) = std::env::var("DUMBMONIT_TEST_DATABASE_URL") else {
        println!("DUMBMONIT_TEST_DATABASE_URL absente : copie vers PostgreSQL ignorée");
        return None;
    };
    if !url.starts_with("postgres") {
        println!("DUMBMONIT_TEST_DATABASE_URL n'est pas PostgreSQL : copie ignorée");
        return None;
    }
    let admin = PgConnectOptions::from_str(&url).expect("URL PostgreSQL");
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let name = format!("dm_copy_{}_{nanos}", std::process::id());
    let mut conn = PgConnection::connect_with(&admin).await.expect("connexion PostgreSQL");
    // Nom fabriqué ici (chiffres et soulignés) : rien à échapper.
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {name}"))).execute(&mut conn).await.unwrap();
    let target = admin.database(&name);
    Some((conn, target, name))
}

pub(crate) async fn drop_pg(mut conn: PgConnection, name: &str) {
    sqlx::query(AssertSqlSafe(format!("DROP DATABASE {name} WITH (FORCE)")))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.ok();
}

#[tokio::test]
async fn pg_copy_refuses_a_database_in_use_or_not_fully_migrated() {
    let (_app, pool, path) = seeded().await;
    let target = PgConnectOptions::from_str("postgres://u:p@127.0.0.1:1/x").unwrap();
    let error = db::copy::copy(&path, target.clone(), 100).await.unwrap_err();
    assert!(format!("{error:#}").contains("in use"), "{error:#}");
    pool.close().await;

    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join(db::DATABASE_FILE);
    db::open_up_to(&old, 300).await.unwrap().close().await;
    let error = db::copy::copy(&old, target.clone(), 100).await.unwrap_err();
    assert!(format!("{error:#}").contains("not fully migrated"), "{error:#}");

    let error = db::copy::copy(Path::new("/nonexistent/dumbmonit.db"), target, 100).await;
    assert!(format!("{:#}", error.unwrap_err()).contains("no database file"));
}

#[tokio::test]
async fn pg_copy_moves_every_row_byte_for_byte() {
    let (_app, pool, path) = seeded().await;
    pool.close().await;
    let before = std::fs::read(&path).unwrap();
    let Some((conn, target, name)) = fresh_pg().await else { return };

    let copied = db::copy::copy(&path, target.clone(), 7).await;
    let after = std::fs::read(&path).unwrap();
    let pg = PgPoolOptions::new().max_connections(1).connect_with(target.clone()).await.unwrap();
    // Une vérification qui échoue ne doit pas laisser la base de test derrière elle.
    let checks = match &copied {
        Ok(report) => Some(AssertUnwindSafe(check(&path, &pg, report)).catch_unwind().await),
        Err(_) => None,
    };
    // Une seconde copie vers la même base est refusée.
    let again = db::copy::copy(&path, target, 7).await;
    pg.close().await;
    drop_pg(conn, &name).await;

    let report = copied.expect("copie");
    println!("{report}");
    assert_eq!(after, before, "le fichier SQLite est intact");
    if let Some(Err(panic)) = checks {
        std::panic::resume_unwind(panic);
    }
    let again = again.expect_err("cible déjà remplie");
    assert!(format!("{again:#}").contains("already holds data"), "{again:#}");
}

/// Vérifications après copie, sur la base PostgreSQL encore présente.
async fn check(path: &Path, pg: &PgPool, report: &db::copy::Report) {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let sqlite = SqlitePool::connect_with(options).await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&sqlite)
    .await
    .unwrap();
    assert_eq!(report.tables.len(), tables.len(), "toutes les tables sont copiées");
    for table in &tables {
        let sql = format!("SELECT count(*) FROM \"{table}\"");
        let s: i64 =
            sqlx::query_scalar(AssertSqlSafe(sql.clone())).fetch_one(&sqlite).await.unwrap();
        let p: i64 = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(pg).await.unwrap();
        assert_eq!(s, p, "{table}");
    }
    assert!(report.rows() > 30, "{report}");

    // Secrets chiffrés : mêmes octets, et le même secret les déchiffre avec le
    // sel copié.
    let (salt, canary): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT salt, canary FROM instance").fetch_one(pg).await.unwrap();
    let cipher = Cipher::derive(SECRET, &salt).unwrap();
    cipher.verify_canary(&canary).unwrap();
    let sql = "SELECT id, name, client_id, parent_id, credential_enc FROM targets ORDER BY id";
    type TargetRow = (i64, String, i64, Option<i64>, Option<Vec<u8>>);
    let from: Vec<TargetRow> = sqlx::query_as(sql).fetch_all(&sqlite).await.unwrap();
    let to: Vec<TargetRow> = sqlx::query_as(sql).fetch_all(pg).await.unwrap();
    assert_eq!(from, to);
    assert_eq!(from.len(), 3);
    let nas = to.iter().find(|t| t.1 == "NAS").unwrap();
    assert_eq!(nas.2, 2, "client de la cible");
    let plain = cipher.decrypt(nas.4.as_deref().unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&plain).contains("s3cr3t-NAS"));
    let switch = to.iter().find(|t| t.1 == "Switch").unwrap();
    let proxmox = to.iter().find(|t| t.1 == "Proxmox").unwrap();
    assert_eq!(switch.3, Some(proxmox.0), "rattachement à une cible créée après");

    for sql in [
        "SELECT CAST(id AS TEXT), logo FROM clients",
        "SELECT key, value FROM settings",
        "SELECT CAST(id AS TEXT), totp_secret FROM users",
    ] {
        let mut from: Vec<(String, Option<Vec<u8>>)> =
            sqlx::query_as(sql).fetch_all(&sqlite).await.unwrap();
        let mut to: Vec<(String, Option<Vec<u8>>)> =
            sqlx::query_as(sql).fetch_all(pg).await.unwrap();
        // Tri ici : les deux moteurs ne classent pas le texte de la même façon.
        from.sort();
        to.sort();
        assert_eq!(from, to, "{sql}");
    }
    let sql = "SELECT \"user\", status FROM pbs_task_history";
    let row = sqlx::query(sql).fetch_one(pg).await.unwrap();
    assert_eq!(row.get::<String, _>(0), "root@pam");
    let sql = "SELECT fingerprint, value, reason FROM alert_history ORDER BY id";
    let from: Vec<(String, f64, String)> = sqlx::query_as(sql).fetch_all(&sqlite).await.unwrap();
    let to: Vec<(String, f64, String)> = sqlx::query_as(sql).fetch_all(pg).await.unwrap();
    assert_eq!(from, to, "réels et texte à l'identique");
    let sql = "SELECT client_id, user_id, source FROM client_members ORDER BY 1, 2";
    let from: Vec<(i64, i64, String)> = sqlx::query_as(sql).fetch_all(&sqlite).await.unwrap();
    let to: Vec<(i64, i64, String)> = sqlx::query_as(sql).fetch_all(pg).await.unwrap();
    assert_eq!(from, to, "aucune ligne ajoutée par un déclencheur");

    // Identités : la suivante vient après la plus grande, ou après le
    // plancher `AUTOINCREMENT` de la cible supprimée.
    for table in ["targets", "clients", "users", "alert_history"] {
        let sql = format!("SELECT max(id) FROM {table}");
        let max: Option<i64> =
            sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(&sqlite).await.unwrap();
        let floor: Option<i64> =
            sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = ?")
                .bind(table)
                .fetch_optional(&sqlite)
                .await
                .unwrap();
        let expected = max.unwrap_or(0).max(floor.unwrap_or(0)) + 1;
        let sql = format!("SELECT nextval(pg_get_serial_sequence('{table}', 'id'))");
        let next: i64 = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(pg).await.unwrap();
        assert_eq!(next, expected, "{table}");
    }
    let floor: i64 = sqlx::query_scalar("SELECT seq FROM sqlite_sequence WHERE name = 'targets'")
        .fetch_one(&sqlite)
        .await
        .unwrap();
    let max: i64 =
        sqlx::query_scalar("SELECT max(id) FROM targets").fetch_one(&sqlite).await.unwrap();
    assert!(floor > max, "la cible supprimée laisse un plancher");
    sqlite.close().await;
}
