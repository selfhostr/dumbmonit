use std::borrow::Cow;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::*;

async fn memory_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let options =
        SqliteConnectOptions::new().filename(dir.path().join("t.db")).create_if_missing(true);
    let pool = SqlitePoolOptions::new().max_connections(2).connect_with(options).await.unwrap();
    let db = Db::from(pool);
    query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL, n INTEGER)")
        .execute(&db)
        .await
        .unwrap();
    (dir, db)
}

#[test]
fn bare_placeholders_are_numbered_in_order() {
    assert_eq!(
        rewrite_placeholders("SELECT * FROM t WHERE a = ? AND b = ?"),
        "SELECT * FROM t WHERE a = $1 AND b = $2"
    );
}

#[test]
fn numbered_placeholders_keep_their_number() {
    assert_eq!(
        rewrite_placeholders("UPDATE t SET a = ?2 WHERE id = ?1 OR parent = ?1"),
        "UPDATE t SET a = $2 WHERE id = $1 OR parent = $1"
    );
    // Comme SQLite : un `?` nu suit le plus grand numéro déjà attribué.
    assert_eq!(rewrite_placeholders("VALUES (?3, ?, ?1, ?)"), "VALUES ($3, $4, $1, $5)");
}

#[test]
fn placeholders_in_strings_and_comments_are_left_alone() {
    let sql = "SELECT '?', \"a?\", 'it''s ?' -- pourquoi ?\n, ? /* et ? */ FROM t WHERE x = ?";
    assert_eq!(
        rewrite_placeholders(sql),
        "SELECT '?', \"a?\", 'it''s ?' -- pourquoi ?\n, $1 /* et ? */ FROM t WHERE x = $2"
    );
}

#[test]
fn text_without_placeholder_is_borrowed() {
    assert!(matches!(rewrite_placeholders("SELECT 1"), Cow::Borrowed(_)));
    assert!(matches!(rewrite_placeholders("SELECT '?'"), Cow::Borrowed(_)));
}

#[test]
fn rewritten_text_is_cached() {
    let first = postgres_sql("SELECT ? AS cache_test");
    let second = postgres_sql("SELECT ? AS cache_test");
    assert_eq!(&*first, "SELECT $1 AS cache_test");
    assert!(std::sync::Arc::ptr_eq(&first, &second));
}

#[test]
#[should_panic(expected = "clé JSON inattendue")]
fn json_key_must_be_an_identifier() {
    let _ = Dialect::Postgres.json_text("args", "a' OR '1");
}

#[test]
fn dialect_fragments() {
    assert_eq!(Dialect::Sqlite.json_text("args", "name"), "json_extract(args, '$.name')");
    assert_eq!(Dialect::Postgres.json_text("args", "name"), "(CAST(args AS JSONB) ->> 'name')");
    assert!(Dialect::Postgres.epoch("at").contains("EXTRACT(EPOCH"));
}

#[tokio::test]
async fn binds_rows_and_results() {
    let (_dir, db) = memory_db().await;
    assert_eq!(db.dialect(), Dialect::Sqlite);
    assert!(db.sqlite().is_some() && db.postgres().is_none());

    let done = query("INSERT INTO t (name, n) VALUES (?, ?), (?2, ?1)")
        .bind("a")
        .bind(Some(3_i64))
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(done.rows_affected(), 2);

    let row = query("SELECT name, n FROM t WHERE id = ?").bind(1_i64).fetch_one(&db).await.unwrap();
    assert_eq!(row.get::<String, _>("name"), "a");
    assert_eq!(row.get::<Option<i64>, _>(1), Some(3));
    assert_eq!(row.len(), 2);
    assert!(row.try_get::<String, _>("absent").is_err());

    let pairs: Vec<(i64, String)> =
        query_as("SELECT id, name FROM t ORDER BY id").fetch_all(&db).await.unwrap();
    assert_eq!(pairs, vec![(1, "a".to_owned()), (2, "3".to_owned())]);

    let count: i64 = query_scalar("SELECT COUNT(*) FROM t").fetch_one(&db).await.unwrap();
    assert_eq!(count, 2);
    let none: Option<i64> =
        query_scalar("SELECT id FROM t WHERE id = 99").fetch_optional(&db).await.unwrap();
    assert_eq!(none, None);
    let missing = query("SELECT id FROM t WHERE id = 99").fetch_one(&db).await;
    assert!(matches!(missing, Err(sqlx::Error::RowNotFound)));
}

#[tokio::test]
async fn transactions_commit_and_roll_back() {
    let (_dir, db) = memory_db().await;

    let mut tx = db.begin().await.unwrap();
    assert_eq!(tx.dialect(), Dialect::Sqlite);
    query("INSERT INTO t (name) VALUES ('gardé')").execute(&mut *tx).await.unwrap();
    let seen: i64 = query_scalar("SELECT COUNT(*) FROM t").fetch_one(&mut tx).await.unwrap();
    assert_eq!(seen, 1);
    tx.commit().await.unwrap();

    let mut tx = db.begin().await.unwrap();
    query("INSERT INTO t (name) VALUES ('annulé')").execute(&mut *tx).await.unwrap();
    tx.rollback().await.unwrap();

    {
        let mut tx = db.begin().await.unwrap();
        query("INSERT INTO t (name) VALUES ('abandonné')").execute(&mut *tx).await.unwrap();
    }

    let names: Vec<String> = query_scalar("SELECT name FROM t").fetch_all(&db).await.unwrap();
    assert_eq!(names, vec!["gardé".to_owned()]);
}

#[tokio::test]
async fn dialect_helpers_run_on_sqlite() {
    let (_dir, db) = memory_db().await;
    let dialect = db.dialect();
    let sql = format!(
        "SELECT {}, {}",
        dialect.json_text("'{\"name\":\"x\"}'", "name"),
        dialect.epoch("'1970-01-02T00:00:00Z'")
    );
    let (name, epoch): (String, i64) =
        query_as(sqlx::AssertSqlSafe(sql)).fetch_one(&db).await.unwrap();
    assert_eq!((name.as_str(), epoch), ("x", 86_400));
}
