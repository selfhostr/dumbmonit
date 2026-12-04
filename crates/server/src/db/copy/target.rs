//! Côté PostgreSQL : la cible est migrée par `MIGRATOR_PG`, doit être vide,
//! puis reçoit les lignes par lots dans une seule transaction, vérifiées avant
//! la validation.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use futures::TryStreamExt;
use sqlx::{AssertSqlSafe, PgPool, Postgres, SqlitePool, Transaction};

use super::ident;
use super::source::Table;
use super::value::{KeySum, PgType, Value};

/// Lignes posées par les migrations elles-mêmes sur une base neuve (voir la
/// fin de `crates/migrations/postgres/0310_baseline.sql`) : `(table, condition SQL)`. Une
/// cible qui n'a rien d'autre est vide ; ces lignes sont remplacées par celles
/// de la source, qui les a aussi.
const SEEDED: &[(&str, &str)] = &[("clients", "id = 1"), ("settings", "key = 'features'")];

/// Plafond des paramètres d'une requête PostgreSQL.
const MAX_PARAMS: usize = 65_535;

/// Colonnes de la cible, par table : nom et type, dans l'ordre de la table.
pub(super) type Columns = BTreeMap<String, Vec<(String, PgType)>>;

/// Migre la cible ; refuse un schéma qui contient déjà des tables étrangères
/// à dumbmonit et vérifie que les deux migrateurs s'arrêtent au même numéro.
pub(super) async fn migrate(pool: &PgPool, sqlite_version: i64) -> Result<()> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
    )
    .fetch_all(pool)
    .await
    .context("reading the target schema")?;
    if !tables.is_empty() && !tables.iter().any(|t| t == "_sqlx_migrations") {
        bail!(
            "the target schema already holds tables that dumbmonit did not create ({} \
             tables): use an empty database",
            tables.len()
        );
    }
    let latest = crate::db::MIGRATOR_PG.iter().map(|m| m.version).max().unwrap_or(0);
    if latest != sqlite_version {
        bail!(
            "this binary's PostgreSQL migrations stop at {latest} and its SQLite ones at \
             {sqlite_version}: the release is inconsistent"
        );
    }
    crate::db::MIGRATOR_PG.run(pool).await.context("migrating the PostgreSQL database")?;
    Ok(())
}

/// Colonnes copiables (pas les colonnes générées) de chaque table.
pub(super) async fn columns(pool: &PgPool) -> Result<Columns> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text, data_type::text \
         FROM information_schema.columns \
         WHERE table_schema = current_schema() AND is_generated = 'NEVER' \
           AND table_name <> '_sqlx_migrations' \
         ORDER BY table_name, ordinal_position",
    )
    .fetch_all(pool)
    .await?;
    let mut columns = Columns::new();
    for (table, column, data_type) in rows {
        let ty = PgType::parse(&data_type).with_context(|| format!("{table}.{column}"))?;
        columns.entry(table).or_default().push((column, ty));
    }
    Ok(columns)
}

/// Même tables, mêmes colonnes des deux côtés.
pub(super) fn ensure_same_schema(tables: &[Table], columns: &Columns) -> Result<()> {
    let mut problems = Vec::new();
    for table in tables {
        let Some(target) = columns.get(&table.name) else {
            problems.push(format!("table {} missing in PostgreSQL", table.name));
            continue;
        };
        let mut source: Vec<&str> = table.columns.iter().map(String::as_str).collect();
        let mut theirs: Vec<&str> = target.iter().map(|(c, _)| c.as_str()).collect();
        source.sort_unstable();
        theirs.sort_unstable();
        if source != theirs {
            problems.push(format!("columns of {} differ", table.name));
        }
    }
    for name in columns.keys() {
        if !tables.iter().any(|t| &t.name == name) {
            problems.push(format!("table {name} missing in SQLite"));
        }
    }
    if !problems.is_empty() {
        bail!("the two schemas differ: {}", problems.join("; "));
    }
    Ok(())
}

/// Refuse une cible qui contient autre chose que les lignes de ses migrations.
pub(super) async fn ensure_empty(pool: &PgPool, tables: &[Table]) -> Result<()> {
    let mut filled = Vec::new();
    for table in tables {
        let sql = count_unseeded(&table.name);
        let rows: i64 = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(pool).await?;
        if rows > 0 {
            filled.push(format!("{} ({rows})", table.name));
        }
    }
    if !filled.is_empty() {
        bail!(
            "the target database already holds data in {}: copy into a new, empty database",
            filled.join(", ")
        );
    }
    Ok(())
}

/// Requête qui compte les lignes d'une table, hors celles de ses migrations.
pub(super) fn count_unseeded(table: &str) -> String {
    let seed = SEEDED.iter().find(|(name, _)| *name == table).map(|(_, cond)| *cond);
    // Noms lus dans le schéma et cités, conditions constantes ci-dessus.
    match seed {
        Some(cond) => format!("SELECT count(*) FROM {} WHERE NOT ({cond})", ident(table)),
        None => format!("SELECT count(*) FROM {}", ident(table)),
    }
}

/// Ce qu'une table a donné : lignes lues et somme de contrôle de leurs clés.
pub(super) struct Copied {
    pub rows: u64,
    pub keys: KeySum,
}

/// Colonnes de la somme de contrôle : la clé primaire, ou toute la ligne.
pub(super) fn key_columns(table: &Table) -> &[String] {
    if table.primary_key.is_empty() { &table.columns } else { &table.primary_key }
}

/// Coupe les déclencheurs propres au schéma (ceux des clés étrangères restent)
/// et vide les lignes des migrations : les données copiées les remplacent et
/// les déclencheurs n'en dériveraient que des doublons.
pub(super) async fn begin(tx: &mut Transaction<'_, Postgres>, tables: &[Table]) -> Result<()> {
    for table in tables {
        let sql = format!("ALTER TABLE {} DISABLE TRIGGER USER", ident(&table.name));
        sqlx::query(AssertSqlSafe(sql)).execute(&mut **tx).await?;
    }
    for table in tables.iter().rev() {
        if SEEDED.iter().any(|(name, _)| *name == table.name) {
            let sql = format!("DELETE FROM {}", ident(&table.name));
            sqlx::query(AssertSqlSafe(sql)).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

/// Rétablit les déclencheurs, une fois toutes les lignes en place.
pub(super) async fn finish(tx: &mut Transaction<'_, Postgres>, tables: &[Table]) -> Result<()> {
    for table in tables {
        let sql = format!("ALTER TABLE {} ENABLE TRIGGER USER", ident(&table.name));
        sqlx::query(AssertSqlSafe(sql)).execute(&mut **tx).await?;
    }
    Ok(())
}

/// Copie une table par lots de `batch` lignes au plus.
pub(super) async fn copy_table(
    sqlite: &SqlitePool,
    tx: &mut Transaction<'_, Postgres>,
    table: &Table,
    target: &[(String, PgType)],
    batch: usize,
) -> Result<Copied> {
    let types: Vec<PgType> = table
        .columns
        .iter()
        .map(|c| target.iter().find(|(name, _)| name == c).map(|(_, ty)| *ty))
        .collect::<Option<_>>()
        .context("column missing in PostgreSQL")?;
    let index = |name: &String| table.columns.iter().position(|c| c == name);
    let key: Vec<usize> = key_columns(table).iter().filter_map(index).collect();
    let self_refs: Vec<usize> = table.self_refs.iter().filter_map(index).collect();
    let column_list: Vec<String> = table.columns.iter().map(|c| ident(c)).collect();
    let column_list = column_list.join(", ");
    let per_statement = batch.clamp(1, MAX_PARAMS / table.columns.len().max(1));

    // Noms lus dans le schéma SQLite et cités : rien d'extérieur n'entre ici.
    let select = format!("SELECT {column_list} FROM {}", ident(&table.name));
    let mut rows = sqlx::query(AssertSqlSafe(select)).fetch(sqlite);
    let mut pending: Vec<Vec<Value>> = Vec::with_capacity(per_statement);
    let mut deferred: Vec<Vec<Value>> = Vec::new();
    let mut copied = Copied { rows: 0, keys: KeySum::default() };
    while let Some(row) = rows.try_next().await? {
        let mut values = Vec::with_capacity(types.len());
        for (i, ty) in types.iter().enumerate() {
            let value = Value::from_sqlite(&row, i)
                .and_then(|v| v.convert(*ty).map_err(anyhow::Error::msg))
                .with_context(|| {
                    format!("{}.{} (row {})", table.name, table.columns[i], copied.rows + 1)
                })?;
            values.push(value);
        }
        let key_values: Vec<Value> = key.iter().map(|&i| values[i].clone()).collect();
        copied.keys.add(&key_values);
        if self_refs.iter().any(|&i| values[i] != Value::Null) {
            let mut later = vec![values[key[0]].clone()];
            for &i in &self_refs {
                later.push(std::mem::replace(&mut values[i], Value::Null));
            }
            deferred.push(later);
        }
        pending.push(values);
        copied.rows += 1;
        if pending.len() == per_statement {
            insert(tx, &table.name, &column_list, &types, std::mem::take(&mut pending)).await?;
        }
    }
    if !pending.is_empty() {
        insert(tx, &table.name, &column_list, &types, pending).await?;
    }
    if !deferred.is_empty() {
        let mut columns = vec![(table.primary_key[0].clone(), types[key[0]])];
        columns.extend(self_refs.iter().map(|&i| (table.columns[i].clone(), types[i])));
        let per_update = batch.clamp(1, MAX_PARAMS / columns.len());
        for chunk in deferred.chunks(per_update) {
            fill_self_refs(tx, &table.name, &columns, chunk.to_vec()).await?;
        }
    }
    Ok(copied)
}

/// Un `INSERT … VALUES (…), (…)` lié valeur par valeur.
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    table: &str,
    column_list: &str,
    types: &[PgType],
    rows: Vec<Vec<Value>>,
) -> Result<()> {
    let mut sql = format!("INSERT INTO {} ({column_list}) VALUES ", ident(table));
    push_placeholders(&mut sql, rows.len(), types.len(), None);
    let mut query = sqlx::query(AssertSqlSafe(sql));
    for row in rows {
        for (value, ty) in row.into_iter().zip(types) {
            query = value.bind(query, *ty);
        }
    }
    query.execute(&mut **tx).await.with_context(|| format!("inserting into {table}"))?;
    Ok(())
}

/// Remplit les colonnes qui désignent la même table, la clé en tête.
async fn fill_self_refs(
    tx: &mut Transaction<'_, Postgres>,
    table: &str,
    columns: &[(String, PgType)],
    rows: Vec<Vec<Value>>,
) -> Result<()> {
    let names: Vec<String> = columns.iter().map(|(c, _)| ident(c)).collect();
    let sets: Vec<String> = names[1..].iter().map(|c| format!("{c} = v.{c}")).collect();
    let types: Vec<PgType> = columns.iter().map(|(_, ty)| *ty).collect();
    let mut sql = format!("UPDATE {} AS t SET {} FROM (VALUES ", ident(table), sets.join(", "));
    push_placeholders(&mut sql, rows.len(), types.len(), Some(&types));
    sql.push_str(&format!(") AS v ({}) WHERE t.{key} = v.{key}", names.join(", "), key = names[0]));
    let mut query = sqlx::query(AssertSqlSafe(sql));
    for row in rows {
        for (value, ty) in row.into_iter().zip(&types) {
            query = value.bind(query, *ty);
        }
    }
    query.execute(&mut **tx).await.with_context(|| format!("linking the rows of {table}"))?;
    Ok(())
}

/// `($1, $2), ($3, $4)…`, avec un transtypage explicite si demandé (une liste
/// `VALUES` n'a pas de colonne cible d'où PostgreSQL déduirait le type).
fn push_placeholders(sql: &mut String, rows: usize, width: usize, casts: Option<&[PgType]>) {
    let mut n = 0;
    for row in 0..rows {
        sql.push_str(if row == 0 { "(" } else { ", (" });
        for column in 0..width {
            n += 1;
            if column > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&format!("${n}"));
            if let Some(casts) = casts {
                sql.push_str(match casts[column] {
                    PgType::Int8 => "::bigint",
                    PgType::Float8 => "::double precision",
                    PgType::Text => "::text",
                    PgType::Bytea => "::bytea",
                });
            }
        }
        sql.push(')');
    }
}

/// Recale chaque identité après la plus grande valeur copiée, ou après le
/// plancher `sqlite_sequence` s'il est plus haut ; rend le nombre d'identités.
pub(super) async fn reset_identities(
    tx: &mut Transaction<'_, Postgres>,
    floors: &BTreeMap<String, i64>,
) -> Result<usize> {
    let identities: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns \
         WHERE table_schema = current_schema() AND is_identity = 'YES' ORDER BY table_name",
    )
    .fetch_all(&mut **tx)
    .await?;
    for (table, column) in &identities {
        let sql = format!("SELECT max({}) FROM {}", ident(column), ident(table));
        let max: Option<i64> = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_one(&mut **tx).await?;
        let next = max.unwrap_or(0).max(floors.get(table).copied().unwrap_or(0));
        // `setval(…, 1, false)` : la prochaine valeur servie est 1.
        sqlx::query("SELECT setval(pg_get_serial_sequence($1, $2), $3, $4)")
            .bind(ident(table))
            .bind(column)
            .bind(next.max(1))
            .bind(next >= 1)
            .execute(&mut **tx)
            .await
            .with_context(|| format!("resetting the identity of {table}.{column}"))?;
    }
    Ok(identities.len())
}

/// Relit dans la transaction le nombre de lignes et la somme de contrôle des
/// clés d'une table copiée.
pub(super) async fn verify(
    tx: &mut Transaction<'_, Postgres>,
    table: &Table,
    target: &[(String, PgType)],
) -> Result<Copied> {
    let columns = key_columns(table);
    let types: Vec<PgType> = columns
        .iter()
        .map(|c| target.iter().find(|(name, _)| name == c).map(|(_, ty)| *ty))
        .collect::<Option<_>>()
        .context("column missing in PostgreSQL")?;
    let list: Vec<String> = columns.iter().map(|c| ident(c)).collect();
    let sql = format!("SELECT {} FROM {}", list.join(", "), ident(&table.name));
    let mut rows = sqlx::query(AssertSqlSafe(sql)).fetch(&mut **tx);
    let mut read = Copied { rows: 0, keys: KeySum::default() };
    while let Some(row) = rows.try_next().await? {
        let mut key = Vec::with_capacity(types.len());
        for (i, ty) in types.iter().enumerate() {
            key.push(Value::from_pg(&row, i, *ty)?);
        }
        read.keys.add(&key);
        read.rows += 1;
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_numbered_and_cast_on_demand() {
        let mut sql = String::new();
        push_placeholders(&mut sql, 2, 2, None);
        assert_eq!(sql, "($1, $2), ($3, $4)");
        let mut sql = String::new();
        push_placeholders(&mut sql, 1, 2, Some(&[PgType::Int8, PgType::Bytea]));
        assert_eq!(sql, "($1::bigint, $2::bytea)");
    }
}
