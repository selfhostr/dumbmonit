//! PostgreSQL à l'exécution : vérifications de démarrage, remise à zéro de la
//! démonstration, et garde sur `LIKE` (la collation `nocase` ne l'accepte qu'à
//! partir de PostgreSQL 18, le minimum est 15).
//!
//! Les tests qui demandent un serveur ne tournent qu'avec
//! `DUMBMONIT_TEST_DATABASE_URL` (job « Rust (PostgreSQL) » de la CI).

use std::collections::BTreeSet;
use std::path::Path;
use std::str::FromStr;

use dumbmonit_server::db;
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection};

use crate::common::database::postgres_url;

/// Colonnes déclarées `COLLATE NOCASE` dans le schéma PostgreSQL.
fn nocase_columns() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../migrations/postgres");
    let mut columns = BTreeSet::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let sql = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        for line in sql.lines() {
            let line = line.trim();
            if line.to_ascii_uppercase().contains("COLLATE NOCASE")
                && !line.starts_with("--")
                && let Some(column) = line.split_whitespace().next()
                && column.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                columns.insert(column.to_ascii_lowercase());
            }
        }
    }
    columns
}

fn rust_sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// La colonne qui précède chaque `LIKE` (ou `{}` rempli par `Dialect::like`)
/// du code du serveur.
fn like_columns() -> BTreeSet<String> {
    let mut files = Vec::new();
    // La bibliothèque du serveur et l'API, qui en dépend.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    rust_sources(&manifest.join("../server/src"), &mut files);
    rust_sources(&manifest.join("src"), &mut files);
    let mut columns = BTreeSet::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for line in text.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            for (i, word) in words.iter().enumerate() {
                let upper = word.trim_matches(|c: char| !c.is_ascii_alphabetic());
                let marker =
                    matches!(upper, "LIKE" | "ILIKE") || (*word == "{}" && line.contains("like()"));
                if marker && i > 0 {
                    let column = words[i - 1].rsplit('.').next().unwrap_or_default();
                    let column =
                        column.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                    if !column.is_empty() && column != "NOT" {
                        columns.insert(column.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    columns
}

#[test]
fn aucun_like_sur_une_colonne_nocase() {
    let nocase = nocase_columns();
    assert!(nocase.contains("username"), "colonnes nocase introuvables : {nocase:?}");
    let like = like_columns();
    let both: Vec<_> = like.intersection(&nocase).collect();
    assert!(
        both.is_empty(),
        "LIKE sur une colonne nocase ({both:?}) : refusé par PostgreSQL avant la version 18"
    );
}

fn options(url: &str) -> PgConnectOptions {
    PgConnectOptions::from_str(url).unwrap()
}

#[tokio::test]
async fn une_base_qui_n_est_pas_en_utf8_est_refusee() {
    let Some(url) = postgres_url() else { return };
    let name = format!("dmt_{}_ascii", std::process::id());
    let mut admin = PgConnection::connect_with(&options(&url)).await.unwrap();
    let drop_sql = format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)");
    sqlx::query(AssertSqlSafe(drop_sql.clone())).execute(&mut admin).await.unwrap();
    let create =
        format!("CREATE DATABASE \"{name}\" TEMPLATE template0 ENCODING 'SQL_ASCII' LOCALE 'C'");
    sqlx::query(AssertSqlSafe(create)).execute(&mut admin).await.unwrap();

    let refused = db::postgres::open_with(options(&url).database(&name), 1).await;
    sqlx::query(AssertSqlSafe(drop_sql)).execute(&mut admin).await.unwrap();
    let error = format!("{:#}", refused.expect_err("base SQL_ASCII acceptée"));
    assert!(error.contains("UTF8"), "{error}");
}

#[tokio::test]
async fn la_base_migree_a_sa_collation_nocase_insensible_a_la_casse() {
    if postgres_url().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::common::open_db(&dir.path().join("t.db")).await;
    db::query("INSERT INTO teams (name) VALUES ('Réseau')").execute(&pool).await.unwrap();
    let doublon = db::query("INSERT INTO teams (name) VALUES ('RÉSEAU')").execute(&pool).await;
    assert!(doublon.is_err(), "nocase : deux noms qui ne diffèrent que par la casse");
    let found: i64 = db::query_scalar("SELECT COUNT(*) FROM teams WHERE name = 'réseau'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(found, 1);
}

/// Nombre de lignes de chaque table, hors journal des migrations.
async fn counts(pool: &db::Db) -> Vec<(String, i64)> {
    let tables: Vec<String> = db::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' \
         AND tablename <> '_sqlx_migrations' ORDER BY tablename",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut out = Vec::new();
    for table in tables {
        let sql = format!("SELECT COUNT(*) FROM \"{table}\"");
        let n: i64 = db::query_scalar(AssertSqlSafe(sql)).fetch_one(pool).await.unwrap();
        out.push((table, n));
    }
    out
}

#[tokio::test]
async fn la_demonstration_repart_d_une_base_neuve() {
    if postgres_url().is_none() {
        return;
    }
    let fresh_dir = tempfile::tempdir().unwrap();
    let fresh = crate::common::open_db(&fresh_dir.path().join("t.db")).await;
    let expected = counts(&fresh).await;

    let dir = tempfile::tempdir().unwrap();
    let pool = crate::common::open_db(&dir.path().join("t.db")).await;
    db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.unwrap();
    db::query("INSERT INTO teams (name) VALUES ('Ops')").execute(&pool).await.unwrap();
    db::query("INSERT INTO clients (name) VALUES ('Acme')").execute(&pool).await.unwrap();

    dumbmonit_server::demo::truncate_tables(&pool).await.expect("remise à zéro");
    assert_eq!(counts(&pool).await, expected, "lignes posées par les migrations");
    // L'identité des clients repart après le client par défaut.
    let id: i64 = db::query_scalar("INSERT INTO clients (name) VALUES ('Next') RETURNING id")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(id, 2);
}
