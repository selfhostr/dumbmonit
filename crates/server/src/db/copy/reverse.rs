//! Sens inverse : une base PostgreSQL vers un fichier SQLite neuf
//! (`dumbmonit db copy --to sqlite:/data/dumbmonit.db`).
//!
//! Mêmes garanties que l'aller. La source n'est que lue, dans un instantané
//! cohérent (`REPEATABLE READ`, lecture seule), et seulement si elle est
//! migrée exactement à la version de ce binaire. La cible est un fichier qui
//! n'existait pas : migré par ce binaire, rempli dans une seule transaction
//! SQLite, vérifié (nombre de lignes et somme de contrôle des clés) avant la
//! validation. Un échec supprime le fichier : rien n'est laissé à moitié.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, PgPool, Postgres, Sqlite, SqlitePool, Transaction};

use super::source::{self, Table};
use super::target::{self, Columns, Copied, key_columns};
use super::value::{KeySum, PgType, Value};
use super::{Report, TableReport, describe, ident};

/// Plafond des paramètres d'une requête SQLite (`SQLITE_MAX_VARIABLE_NUMBER`
/// depuis SQLite 3.32).
const MAX_PARAMS: usize = 32_766;

/// Le fichier principal et ceux que SQLite pose à côté.
pub fn sqlite_files(path: &Path) -> [PathBuf; 4] {
    let with = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    [path.to_path_buf(), with("-wal"), with("-shm"), with("-journal")]
}

/// Copie la base PostgreSQL désignée par `options` dans le fichier `path`,
/// qui ne doit pas exister (ou être vide).
pub async fn copy_to_sqlite(
    options: PgConnectOptions,
    path: &Path,
    batch: usize,
) -> Result<Report> {
    let started = Instant::now();
    ensure_new(path)?;
    let source_name = describe(&options);
    let pg = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("connecting to {source_name}"))?;
    let result = copy_into(&pg, path, batch).await;
    pg.close().await;
    match result {
        Ok((version, tables, identities)) => Ok(Report {
            source: source_name,
            target: path.display().to_string(),
            version,
            tables,
            identities,
            elapsed: started.elapsed(),
        }),
        Err(error) => {
            // Le fichier vient d'être créé ici : rien d'autre ne s'en sert.
            for file in sqlite_files(path) {
                let _ = std::fs::remove_file(file);
            }
            Err(error)
        }
    }
}

/// Refuse un fichier qui existe déjà (sauf vide) ou un répertoire absent.
fn ensure_new(path: &Path) -> Result<()> {
    for (i, file) in sqlite_files(path).iter().enumerate() {
        match std::fs::metadata(file) {
            Ok(meta) if i == 0 && meta.is_file() && meta.len() == 0 => {}
            Ok(_) => bail!(
                "{} already exists: copy into a new file (move the old one away first)",
                file.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(format!("checking {}", file.display())),
        }
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && !parent.is_dir()
    {
        bail!("directory {} does not exist", parent.display());
    }
    Ok(())
}

async fn copy_into(
    pg: &PgPool,
    path: &Path,
    batch: usize,
) -> Result<(i64, Vec<TableReport>, usize)> {
    let version = ensure_migrated(pg).await?;
    let columns = target::columns(pg).await?;
    let sqlite = create(path).await?;
    let result = fill(pg, &sqlite, &columns, batch).await;
    sqlite.close().await;
    let (tables, identities) = result?;
    Ok((version, tables, identities))
}

/// Exige les migrations PostgreSQL de ce binaire, toutes et rien qu'elles,
/// et qu'elles s'arrêtent au même numéro que les migrations SQLite.
async fn ensure_migrated(pg: &PgPool) -> Result<i64> {
    let expected: BTreeSet<i64> = crate::db::MIGRATOR_PG.iter().map(|m| m.version).collect();
    let sqlite = super::super::MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0);
    let applied: Vec<(i64, bool)> =
        sqlx::query_as("SELECT version, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pg)
            .await
            .context("not a dumbmonit database (no migration table)")?;
    let latest = source::check_versions(&expected, applied)?;
    if latest != sqlite {
        bail!(
            "this binary's PostgreSQL migrations stop at {latest} and its SQLite ones at \
             {sqlite}: the release is inconsistent"
        );
    }
    Ok(latest)
}

/// Crée le fichier et son schéma. Journal classique plutôt que WAL : le
/// fichier fini se suffit à lui-même, et le serveur repasse en WAL à sa
/// première ouverture.
async fn create(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Delete)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("creating {}", path.display()))?;
    if let Err(error) = super::super::MIGRATOR.run(&pool).await {
        pool.close().await;
        return Err(error).context("creating the SQLite schema");
    }
    Ok(pool)
}

/// Remplit le fichier neuf depuis un instantané de PostgreSQL, puis vérifie.
async fn fill(
    pg: &PgPool,
    sqlite: &SqlitePool,
    columns: &Columns,
    batch: usize,
) -> Result<(Vec<TableReport>, usize)> {
    // L'ordre des tables vient du schéma SQLite, que ce binaire vient de créer.
    let tables = source::tables(sqlite).await?;
    target::ensure_same_schema(&tables, columns)?;
    let autoincrement = autoincrement_tables(sqlite).await?;

    let mut snapshot = pg.begin().await.context("opening a read transaction")?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *snapshot)
        .await
        .context("taking a consistent snapshot of PostgreSQL")?;
    let floors = identity_floors(&mut snapshot).await?;

    let mut tx = sqlite.begin().await?;
    // Clés étrangères vérifiées à la validation : les lignes qui désignent
    // une ligne de la même table entrent telles quelles.
    sqlx::query("PRAGMA defer_foreign_keys = ON").execute(&mut *tx).await?;
    let triggers = drop_triggers(&mut tx).await?;
    // Lignes posées par les migrations : celles de la source les remplacent.
    for table in tables.iter().rev() {
        let sql = format!("DELETE FROM {}", ident(&table.name));
        sqlx::query(AssertSqlSafe(sql)).execute(&mut *tx).await?;
    }
    let mut copied = Vec::with_capacity(tables.len());
    for table in &tables {
        let cols = &columns[&table.name];
        copied.push(copy_table(&mut snapshot, &mut tx, table, cols, batch).await?);
    }
    let identities = raise_sequences(&mut tx, &floors, &autoincrement).await?;
    for sql in triggers {
        sqlx::query(AssertSqlSafe(sql)).execute(&mut *tx).await.context("restoring a trigger")?;
    }
    let orphans: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&mut *tx)
        .await?;
    if orphans > 0 {
        bail!("{orphans} copied row(s) point to rows that do not exist");
    }
    let mut reports = Vec::with_capacity(tables.len());
    for (table, from) in tables.iter().zip(&copied) {
        let read = verify(&mut tx, table, &columns[&table.name]).await?;
        if read.rows != from.rows {
            bail!(
                "{}: {} rows read from PostgreSQL, {} in SQLite",
                table.name,
                from.rows,
                read.rows
            );
        }
        if read.keys != from.keys {
            bail!("{}: primary key checksums differ", table.name);
        }
        reports.push(TableReport {
            name: table.name.clone(),
            rows: from.rows,
            checksum: from.keys.short(),
        });
    }
    tx.commit().await.context("committing the copy")?;
    // Instantané en lecture seule : rien à valider.
    let _ = snapshot.rollback().await;
    Ok((reports, identities))
}

/// Retire les déclencheurs le temps de la copie (ils dériveraient des lignes
/// déjà présentes dans la source) ; rend leur définition pour les recréer.
async fn drop_triggers(tx: &mut Transaction<'_, Sqlite>) -> Result<Vec<String>> {
    let triggers: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND sql IS NOT NULL \
         ORDER BY name",
    )
    .fetch_all(&mut **tx)
    .await?;
    for (name, _) in &triggers {
        let sql = format!("DROP TRIGGER {}", ident(name));
        sqlx::query(AssertSqlSafe(sql)).execute(&mut **tx).await?;
    }
    Ok(triggers.into_iter().map(|(_, sql)| sql).collect())
}

/// Tables déclarées `AUTOINCREMENT`, dont `sqlite_sequence` garde le plancher.
async fn autoincrement_tables(sqlite: &SqlitePool) -> Result<BTreeSet<String>> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND upper(sql) LIKE '%AUTOINCREMENT%'",
    )
    .fetch_all(sqlite)
    .await?;
    Ok(names.into_iter().collect())
}

/// Dernière valeur servie par chaque identité PostgreSQL, par table : un
/// identifiant déjà servi puis supprimé ne doit pas resservir.
async fn identity_floors(pg: &mut Transaction<'_, Postgres>) -> Result<BTreeMap<String, i64>> {
    let rows: Vec<(String, Option<i64>)> = sqlx::query_as(
        "SELECT table_name::text, pg_sequence_last_value(\
           pg_get_serial_sequence(quote_ident(table_name::text), column_name::text)::regclass) \
         FROM information_schema.columns \
         WHERE table_schema = current_schema() AND is_identity = 'YES'",
    )
    .fetch_all(&mut **pg)
    .await
    .context("reading the identity sequences")?;
    let mut floors = BTreeMap::new();
    for (table, last) in rows {
        if let Some(last) = last {
            let floor = floors.entry(table).or_insert(last);
            *floor = (*floor).max(last);
        }
    }
    Ok(floors)
}

/// Porte `sqlite_sequence` au moins au plancher PostgreSQL ; rend le nombre
/// de tables recalées.
async fn raise_sequences(
    tx: &mut Transaction<'_, Sqlite>,
    floors: &BTreeMap<String, i64>,
    autoincrement: &BTreeSet<String>,
) -> Result<usize> {
    let mut raised = 0;
    for (table, floor) in floors {
        if !autoincrement.contains(table) {
            continue;
        }
        let updated = sqlx::query("UPDATE sqlite_sequence SET seq = max(seq, ?) WHERE name = ?")
            .bind(*floor)
            .bind(table)
            .execute(&mut **tx)
            .await?
            .rows_affected();
        if updated == 0 {
            sqlx::query("INSERT INTO sqlite_sequence (name, seq) VALUES (?, ?)")
                .bind(table)
                .bind(*floor)
                .execute(&mut **tx)
                .await?;
        }
        raised += 1;
    }
    Ok(raised)
}

/// Types PostgreSQL des colonnes `names`, dans leur ordre.
fn types_of(names: &[String], target: &[(String, PgType)]) -> Result<Vec<PgType>> {
    names
        .iter()
        .map(|c| target.iter().find(|(name, _)| name == c).map(|(_, ty)| *ty))
        .collect::<Option<_>>()
        .context("column missing in PostgreSQL")
}

/// Copie une table par lots de `batch` lignes au plus ; la somme de
/// contrôle est celle des clés lues dans PostgreSQL.
async fn copy_table(
    pg: &mut Transaction<'_, Postgres>,
    tx: &mut Transaction<'_, Sqlite>,
    table: &Table,
    target: &[(String, PgType)],
    batch: usize,
) -> Result<Copied> {
    let types = types_of(&table.columns, target)?;
    let index = |name: &String| table.columns.iter().position(|c| c == name);
    let key: Vec<usize> = key_columns(table).iter().filter_map(index).collect();
    let column_list: Vec<String> = table.columns.iter().map(|c| ident(c)).collect();
    let column_list = column_list.join(", ");
    let width = table.columns.len().max(1);
    let per_statement = batch.clamp(1, MAX_PARAMS / width);

    // Noms lus dans le schéma et cités : rien d'extérieur n'entre ici.
    let select = format!("SELECT {column_list} FROM {}", ident(&table.name));
    let mut rows = sqlx::query(AssertSqlSafe(select)).fetch(&mut **pg);
    let mut pending: Vec<Vec<Value>> = Vec::with_capacity(per_statement);
    let mut copied = Copied { rows: 0, keys: KeySum::default() };
    while let Some(row) = rows.try_next().await? {
        let mut values = Vec::with_capacity(types.len());
        for (i, ty) in types.iter().enumerate() {
            let value = Value::from_pg(&row, i, *ty).with_context(|| {
                format!("{}.{} (row {})", table.name, table.columns[i], copied.rows + 1)
            })?;
            values.push(value);
        }
        let key_values: Vec<Value> = key.iter().map(|&i| values[i].clone()).collect();
        copied.keys.add(&key_values);
        pending.push(values);
        copied.rows += 1;
        if pending.len() == per_statement {
            insert(tx, &table.name, &column_list, width, std::mem::take(&mut pending)).await?;
        }
    }
    if !pending.is_empty() {
        insert(tx, &table.name, &column_list, width, pending).await?;
    }
    Ok(copied)
}

/// Un `INSERT … VALUES (?, ?), (?, ?)` lié valeur par valeur.
async fn insert(
    tx: &mut Transaction<'_, Sqlite>,
    table: &str,
    column_list: &str,
    width: usize,
    rows: Vec<Vec<Value>>,
) -> Result<()> {
    let row = format!("({})", vec!["?"; width].join(", "));
    let values = vec![row; rows.len()].join(", ");
    let sql = format!("INSERT INTO {} ({column_list}) VALUES {values}", ident(table));
    let mut query = sqlx::query(AssertSqlSafe(sql));
    for row in rows {
        for value in row {
            query = value.bind_sqlite(query);
        }
    }
    query.execute(&mut **tx).await.with_context(|| format!("inserting into {table}"))?;
    Ok(())
}

/// Relit dans la transaction SQLite le nombre de lignes et la somme de
/// contrôle des clés, valeurs ramenées au type de la colonne PostgreSQL
/// (un réel entier peut être rangé en INTEGER par SQLite).
async fn verify(
    tx: &mut Transaction<'_, Sqlite>,
    table: &Table,
    target: &[(String, PgType)],
) -> Result<Copied> {
    let columns = key_columns(table);
    let types = types_of(columns, target)?;
    let list: Vec<String> = columns.iter().map(|c| ident(c)).collect();
    let sql = format!("SELECT {} FROM {}", list.join(", "), ident(&table.name));
    let mut rows = sqlx::query(AssertSqlSafe(sql)).fetch(&mut **tx);
    let mut read = Copied { rows: 0, keys: KeySum::default() };
    while let Some(row) = rows.try_next().await? {
        let mut key = Vec::with_capacity(types.len());
        for (i, ty) in types.iter().enumerate() {
            let value = Value::from_sqlite(&row, i)?
                .convert(*ty)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("{}.{}", table.name, columns[i]))?;
            key.push(value);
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
    fn the_side_files_follow_the_main_file() {
        let files = sqlite_files(Path::new("/data/dumbmonit.db"));
        assert_eq!(files[0], Path::new("/data/dumbmonit.db"));
        assert_eq!(files[1], Path::new("/data/dumbmonit.db-wal"));
        assert_eq!(files[3], Path::new("/data/dumbmonit.db-journal"));
    }

    #[test]
    fn an_existing_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copie.db");
        ensure_new(&path).unwrap();
        std::fs::write(&path, b"").unwrap();
        ensure_new(&path).expect("un fichier vide est accepté");
        std::fs::write(&path, b"SQLite").unwrap();
        let error = ensure_new(&path).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
        assert!(ensure_new(&dir.path().join("absent/copie.db")).is_err());
    }
}
