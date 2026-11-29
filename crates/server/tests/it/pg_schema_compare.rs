//! Le schéma PostgreSQL migré est le même que le schéma SQLite migré : tables,
//! colonnes (nom, nullabilité, famille de type), clés primaires, index et clés
//! étrangères.
//!
//! Ne tourne que si `DUMBMONIT_TEST_DATABASE_URL` désigne un serveur PostgreSQL
//! (job « Rust (PostgreSQL) » de la CI) : une base au nom unique y est créée
//! puis supprimée.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use dumbmonit_server::db;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, SqlitePool};

/// Une colonne : famille de type et nullabilité.
type Column = (String, bool);

#[derive(Debug, Default, PartialEq)]
struct Table {
    columns: BTreeMap<String, Column>,
    primary_key: Vec<String>,
    /// Clé : nom de l'index, ou `unique(colonnes)` pour une contrainte `UNIQUE`
    /// (nommée automatiquement, différemment d'un moteur à l'autre).
    /// Valeur : unique, partiel, colonnes (`<expr>` pour une expression).
    indexes: BTreeMap<String, (bool, bool, Vec<String>)>,
    /// `colonne -> table.colonne ON DELETE action`.
    foreign_keys: BTreeSet<String>,
}

type Schema = BTreeMap<String, Table>;

/// Table, index, primaire, unique, partiel, issu d'une contrainte, colonnes.
type PgIndexRow = (String, String, bool, bool, bool, bool, Vec<String>);

fn family(sql_type: &str) -> String {
    match sql_type.to_ascii_lowercase().as_str() {
        "integer" | "bigint" => "integer".into(),
        "text" => "text".into(),
        "blob" | "bytea" => "bytes".into(),
        "real" | "double precision" => "float".into(),
        other => format!("autre:{other}"),
    }
}

fn index_key(name: String, from_constraint: bool, columns: &[String]) -> String {
    if from_constraint { format!("unique({})", columns.join(",")) } else { name }
}

async fn sqlite_schema(pool: &SqlitePool) -> Schema {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut schema = Schema::new();
    for name in tables {
        let mut table = Table::default();
        let columns: Vec<(String, String, bool, i64)> = sqlx::query_as(
            "SELECT name, type, \"notnull\", pk FROM pragma_table_info(?) ORDER BY pk, cid",
        )
        .bind(&name)
        .fetch_all(pool)
        .await
        .unwrap();
        for (column, sql_type, not_null, pk) in columns {
            if pk > 0 {
                table.primary_key.push(column.clone());
            }
            table.columns.insert(column, (family(&sql_type), not_null || pk > 0));
        }
        let indexes: Vec<(String, bool, String, bool)> = sqlx::query_as(
            "SELECT name, \"unique\", origin, partial FROM pragma_index_list(?) \
             WHERE origin <> 'pk'",
        )
        .bind(&name)
        .fetch_all(pool)
        .await
        .unwrap();
        for (index, unique, origin, partial) in indexes {
            let columns: Vec<Option<String>> =
                sqlx::query_scalar("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
                    .bind(&index)
                    .fetch_all(pool)
                    .await
                    .unwrap();
            let columns: Vec<String> =
                columns.into_iter().map(|c| c.unwrap_or_else(|| "<expr>".into())).collect();
            let key = index_key(index, origin == "u", &columns);
            table.indexes.insert(key, (unique, partial, columns));
        }
        let fks: Vec<(String, String, Option<String>, String)> = sqlx::query_as(
            "SELECT \"table\", \"from\", \"to\", on_delete FROM pragma_foreign_key_list(?)",
        )
        .bind(&name)
        .fetch_all(pool)
        .await
        .unwrap();
        for (parent, from, to, on_delete) in fks {
            // `REFERENCES t` sans colonne vise la clé primaire de `t`.
            let to = match to {
                Some(to) => to,
                None => sqlx::query_scalar("SELECT name FROM pragma_table_info(?) WHERE pk = 1")
                    .bind(&parent)
                    .fetch_one(pool)
                    .await
                    .unwrap(),
            };
            table.foreign_keys.insert(format!("{from} -> {parent}.{to} ON DELETE {on_delete}"));
        }
        schema.insert(name, table);
    }
    schema
}

async fn pg_schema(pool: &PgPool) -> Schema {
    let mut schema = Schema::new();
    let columns: Vec<(String, String, String, bool)> = sqlx::query_as(
        "SELECT c.table_name::text, c.column_name::text, c.data_type::text, \
                c.is_nullable = 'NO' \
         FROM information_schema.columns c \
         JOIN information_schema.tables t \
           ON t.table_schema = c.table_schema AND t.table_name = c.table_name \
         WHERE c.table_schema = 'public' AND t.table_type = 'BASE TABLE' \
           AND c.table_name <> '_sqlx_migrations'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for (table, column, data_type, not_null) in columns {
        schema.entry(table).or_default().columns.insert(column, (family(&data_type), not_null));
    }

    // Index, clé primaire comprise, avec leurs colonnes dans l'ordre.
    let indexes: Vec<PgIndexRow> = sqlx::query_as(
        "SELECT t.relname::text, ix.relname::text, i.indisprimary, i.indisunique, \
                i.indpred IS NOT NULL, \
                EXISTS (SELECT 1 FROM pg_constraint k \
                        WHERE k.conindid = i.indexrelid AND k.contype = 'u'), \
                ARRAY(SELECT COALESCE(a.attname::text, '<expr>') \
                      FROM unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
                      LEFT JOIN pg_attribute a \
                        ON a.attrelid = t.oid AND a.attnum = k.attnum AND k.attnum > 0 \
                      ORDER BY k.ord) \
         FROM pg_index i \
         JOIN pg_class t ON t.oid = i.indrelid \
         JOIN pg_class ix ON ix.oid = i.indexrelid \
         JOIN pg_namespace n ON n.oid = t.relnamespace \
         WHERE n.nspname = 'public' AND t.relname <> '_sqlx_migrations'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for (table, index, primary, unique, partial, constraint, columns) in indexes {
        let table = schema.entry(table).or_default();
        if primary {
            table.primary_key = columns;
        } else {
            let key = index_key(index, constraint, &columns);
            table.indexes.insert(key, (unique, partial, columns));
        }
    }

    let fks: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT t.relname::text, a.attname::text, p.relname::text, pa.attname::text, \
                CASE k.confdeltype WHEN 'a' THEN 'NO ACTION' WHEN 'r' THEN 'RESTRICT' \
                     WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' \
                     ELSE 'SET DEFAULT' END \
         FROM pg_constraint k \
         JOIN pg_class t ON t.oid = k.conrelid \
         JOIN pg_class p ON p.oid = k.confrelid \
         JOIN pg_namespace n ON n.oid = t.relnamespace \
         CROSS JOIN LATERAL unnest(k.conkey, k.confkey) AS u(col, pcol) \
         JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = u.col \
         JOIN pg_attribute pa ON pa.attrelid = p.oid AND pa.attnum = u.pcol \
         WHERE k.contype = 'f' AND n.nspname = 'public'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for (table, from, parent, to, on_delete) in fks {
        schema
            .entry(table)
            .or_default()
            .foreign_keys
            .insert(format!("{from} -> {parent}.{to} ON DELETE {on_delete}"));
    }
    schema
}

/// Différences lisibles entre les deux schémas, vide s'ils concordent.
fn differences(sqlite: &Schema, pg: &Schema) -> Vec<String> {
    let mut out = Vec::new();
    let names: BTreeSet<&String> = sqlite.keys().chain(pg.keys()).collect();
    for name in names {
        let (Some(s), Some(p)) = (sqlite.get(name), pg.get(name)) else {
            let side = if sqlite.contains_key(name) { "SQLite" } else { "PostgreSQL" };
            out.push(format!("{name}: table présente seulement côté {side}"));
            continue;
        };
        if s.primary_key != p.primary_key {
            out.push(format!("{name}: clé primaire {:?} / {:?}", s.primary_key, p.primary_key));
        }
        diff_maps(&mut out, name, "colonne", &s.columns, &p.columns);
        diff_maps(&mut out, name, "index", &s.indexes, &p.indexes);
        for fk in s.foreign_keys.symmetric_difference(&p.foreign_keys) {
            let side = if s.foreign_keys.contains(fk) { "SQLite" } else { "PostgreSQL" };
            out.push(format!("{name}: clé étrangère {fk} seulement côté {side}"));
        }
    }
    out
}

fn diff_maps<V: PartialEq + std::fmt::Debug>(
    out: &mut Vec<String>,
    table: &str,
    what: &str,
    sqlite: &BTreeMap<String, V>,
    pg: &BTreeMap<String, V>,
) {
    let keys: BTreeSet<&String> = sqlite.keys().chain(pg.keys()).collect();
    for key in keys {
        match (sqlite.get(key), pg.get(key)) {
            (Some(s), Some(p)) if s == p => {}
            (s, p) => out.push(format!("{table}: {what} {key}: SQLite {s:?} / PostgreSQL {p:?}")),
        }
    }
}

#[tokio::test]
async fn pg_schema_matches_sqlite() {
    let Ok(url) = std::env::var("DUMBMONIT_TEST_DATABASE_URL") else {
        println!("DUMBMONIT_TEST_DATABASE_URL absente : comparaison PostgreSQL ignorée");
        return;
    };
    if !url.starts_with("postgres") {
        println!("DUMBMONIT_TEST_DATABASE_URL n'est pas PostgreSQL : comparaison ignorée");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let sqlite = db::open(&dir.path().join(db::DATABASE_FILE)).await.expect("base SQLite");
    let expected = sqlite_schema(sqlite.sqlite().expect("base SQLite")).await;
    sqlite.close().await;

    let admin = PgConnectOptions::from_str(&url).expect("URL PostgreSQL");
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let name = format!("dm_schema_{}_{nanos}", std::process::id());
    let mut conn = PgConnection::connect_with(&admin).await.expect("connexion PostgreSQL");
    // Nom fabriqué ici (chiffres et soulignés) : rien à échapper.
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {name}"))).execute(&mut conn).await.unwrap();

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(admin.clone().database(&name))
        .await
        .unwrap();
    let migrated = db::MIGRATOR_PG.run(&pool).await;
    let actual = match &migrated {
        Ok(()) => Some(pg_schema(&pool).await),
        Err(_) => None,
    };
    pool.close().await;
    sqlx::query(AssertSqlSafe(format!("DROP DATABASE {name} WITH (FORCE)")))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.ok();

    migrated.expect("migrations PostgreSQL");
    let diff = differences(&expected, &actual.unwrap());
    assert!(diff.is_empty(), "schémas différents :\n{}", diff.join("\n"));
    assert!(expected.len() > 100, "le schéma SQLite a bien été lu");
}
