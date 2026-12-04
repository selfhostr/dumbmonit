//! Côté SQLite : le fichier n'est ouvert qu'en lecture, après avoir vérifié
//! que plus aucun serveur ne s'en sert, et seulement s'il est migré exactement
//! à la version que ce binaire attend. Les tables sont rendues dans l'ordre de
//! leurs clés étrangères.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::ident;
use crate::ha::{HaConfig, Lease};

/// Relations sans clé étrangère côté SQLite, gardées par un déclencheur
/// (`targets.client_id`, ajoutée par `ALTER TABLE` avec une valeur par défaut) :
/// `(table, colonne, table parente, colonne parente)`. Elles comptent dans
/// l'ordre de copie et sont vérifiées comme des clés étrangères.
const TRIGGER_RELATIONS: &[(&str, &str, &str, &str)] = &[("targets", "client_id", "clients", "id")];

/// Une table à copier.
#[derive(Debug, Clone)]
pub(super) struct Table {
    pub name: String,
    /// Colonnes dans l'ordre de déclaration.
    pub columns: Vec<String>,
    /// Colonnes de la clé primaire, dans l'ordre de la clé ; vide sans clé.
    pub primary_key: Vec<String>,
    /// Colonnes qui désignent une ligne de la même table : insérées vides,
    /// puis remplies une fois toutes les lignes présentes.
    pub self_refs: Vec<String>,
    /// Tables dont celle-ci dépend.
    parents: BTreeSet<String>,
}

/// Refuse un fichier encore ouvert par un autre processus.
///
/// Toute connexion SQLite en mode WAL garde un verrou partagé sur le fichier
/// tant qu'elle est ouverte, même inactive : un serveur démarré (ou n'importe
/// quel outil) en tient donc toujours un. La sonde (`F_OFD_GETLK` sous Linux)
/// ne pose aucun verrou et voit aussi ceux des autres conteneurs du même
/// hôte ; elle ne voit pas ceux d'une autre machine à travers un partage
/// réseau.
pub(super) fn ensure_not_in_use(path: &Path) -> Result<()> {
    if !path.is_file() {
        bail!("no database file at {}", path.display());
    }
    #[cfg(unix)]
    if locked(path).with_context(|| format!("checking the locks on {}", path.display()))? {
        bail!(
            "{} is in use by another process: stop the server (and any tool using the \
             database) before copying",
            path.display()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn locked(path: &Path) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path)?;
    // Octets de verrouillage de SQLite (PENDING, RESERVED puis les 510 octets
    // partagés) : un verrou en écriture sur toute la plage est demandé pour
    // voir, sans le prendre, le premier verrou qui s'y opposerait.
    // SAFETY : `flock` est une structure C sans invariant, tout à zéro est valide.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    lock.l_start = 0x4000_0000;
    lock.l_len = 512;
    // Les verrous « open file description » se heurtent aussi aux verrous
    // POSIX du processus lui-même : un pool ouvert par l'appelant compte.
    #[cfg(target_os = "linux")]
    let command = libc::F_OFD_GETLK;
    #[cfg(not(target_os = "linux"))]
    let command = libc::F_GETLK;
    // SAFETY : descripteur ouvert ci-dessus, `lock` vit le temps de l'appel.
    if unsafe { libc::fcntl(file.as_raw_fd(), command, &mut lock) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(lock.l_type != libc::F_UNLCK as libc::c_short)
}

/// Haute disponibilité : la base locale n'est la bonne que sur le serveur qui
/// tient le bail, et celui-ci doit l'avoir rendu par un arrêt propre.
pub(super) fn ensure_ha_allows() -> Result<()> {
    let Some(ha) = HaConfig::from_env().context("invalid high availability settings")? else {
        return Ok(());
    };
    let path = ha.dir.join("lease.json");
    let lease: Lease = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("unreadable HA lease {}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context(format!("reading {}", path.display())),
    };
    if lease.holder != ha.node {
        bail!(
            "the HA lease is held by {}: this node's database is a replica, run the copy on \
             the active node",
            lease.holder
        );
    }
    if !lease.released {
        bail!(
            "this node still holds the HA lease (epoch {}): stop the server cleanly first, \
             a clean stop releases the lease",
            lease.epoch
        );
    }
    Ok(())
}

/// Ouvre le fichier en lecture seule : rien n'y est jamais écrit.
pub(super) async fn open(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(std::time::Duration::from_secs(5));
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("opening {} read-only", path.display()))
}

/// Exige les migrations de ce binaire, toutes et rien qu'elles ; rend la
/// dernière version.
pub(super) async fn ensure_migrated(pool: &SqlitePool) -> Result<i64> {
    let expected: BTreeSet<i64> = super::super::MIGRATOR.iter().map(|m| m.version).collect();
    let applied: Vec<(i64, bool)> =
        sqlx::query_as("SELECT version, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .context("not a dumbmonit database (no migration table)")?;
    check_versions(&expected, applied)
}

/// Compare les migrations appliquées à une base (`(version, succès)`) à
/// celles du binaire : toutes et rien qu'elles. Rend la dernière version.
pub(super) fn check_versions(expected: &BTreeSet<i64>, applied: Vec<(i64, bool)>) -> Result<i64> {
    let latest = *expected.last().context("no embedded migration")?;
    if let Some((version, _)) = applied.iter().find(|(_, success)| !success) {
        bail!("migration {version} failed on this database: start the server to repair it");
    }
    let applied: BTreeSet<i64> = applied.into_iter().map(|(version, _)| version).collect();
    if let Some(newer) = applied.difference(expected).last() {
        bail!(
            "the database was migrated by a newer release (migration {newer}, this binary \
             stops at {latest}): run the copy with the matching release"
        );
    }
    if let Some(missing) = expected.difference(&applied).next() {
        bail!(
            "the database is not fully migrated (migration {missing} missing, this binary \
             expects {latest}): start this release of the server once, stop it, then copy"
        );
    }
    Ok(latest)
}

/// Tables à copier (toutes sauf celles de SQLite et `_sqlx_migrations`),
/// chaque parent avant ses enfants.
pub(super) async fn tables(pool: &SqlitePool) -> Result<Vec<Table>> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(pool)
    .await?;
    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        let columns: Vec<(String, i64)> =
            sqlx::query_as("SELECT name, pk FROM pragma_table_info(?) ORDER BY cid")
                .bind(&name)
                .fetch_all(pool)
                .await?;
        let mut keyed: Vec<(i64, String)> =
            columns.iter().filter(|(_, pk)| *pk > 0).map(|(c, pk)| (*pk, c.clone())).collect();
        keyed.sort();
        let fks: Vec<(String, String)> =
            sqlx::query_as("SELECT \"table\", \"from\" FROM pragma_foreign_key_list(?)")
                .bind(&name)
                .fetch_all(pool)
                .await?;
        let mut table = Table {
            name: name.clone(),
            columns: columns.into_iter().map(|(column, _)| column).collect(),
            primary_key: keyed.into_iter().map(|(_, column)| column).collect(),
            self_refs: Vec::new(),
            parents: BTreeSet::new(),
        };
        let extra = TRIGGER_RELATIONS
            .iter()
            .filter(|(child, ..)| *child == name)
            .map(|(_, from, parent, _)| (parent.to_string(), from.to_string()));
        for (parent, from) in fks.into_iter().chain(extra) {
            if parent == name {
                if !table.self_refs.contains(&from) {
                    table.self_refs.push(from);
                }
            } else {
                table.parents.insert(parent);
            }
        }
        if !table.self_refs.is_empty() && table.primary_key.len() != 1 {
            bail!("table {name} refers to itself without a single-column primary key");
        }
        tables.push(table);
    }
    order(tables)
}

/// Tri topologique stable (ordre alphabétique à égalité).
fn order(tables: Vec<Table>) -> Result<Vec<Table>> {
    let known: BTreeSet<String> = tables.iter().map(|t| t.name.clone()).collect();
    let mut pending: BTreeMap<String, Table> =
        tables.into_iter().map(|t| (t.name.clone(), t)).collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut sorted = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let ready: Vec<String> = pending
            .values()
            .filter(|t| t.parents.iter().all(|p| done.contains(p) || !known.contains(p)))
            .map(|t| t.name.clone())
            .collect();
        if ready.is_empty() {
            let stuck: Vec<&str> = pending.keys().map(String::as_str).collect();
            bail!("foreign-key cycle between tables: {}", stuck.join(", "));
        }
        for name in ready {
            let table = pending.remove(&name).expect("table en attente");
            done.insert(name);
            sorted.push(table);
        }
    }
    Ok(sorted)
}

/// Refuse une base dont des lignes désignent des parents absents : la cible
/// applique ses clés étrangères et rejetterait la copie au milieu.
pub(super) async fn ensure_consistent(pool: &SqlitePool) -> Result<()> {
    let orphans: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT \"table\", parent, count(*) FROM pragma_foreign_key_check \
         GROUP BY \"table\", parent ORDER BY \"table\", parent",
    )
    .fetch_all(pool)
    .await?;
    let mut problems: Vec<String> = orphans
        .into_iter()
        .map(|(table, parent, rows)| format!("{rows} row(s) of {table} without their {parent}"))
        .collect();
    for (table, column, parent, parent_column) in TRIGGER_RELATIONS {
        // Noms des constantes ci-dessus, cités : rien d'extérieur n'entre ici.
        let sql = format!(
            "SELECT count(*) FROM {t} WHERE {c} IS NOT NULL \
             AND {c} NOT IN (SELECT {pc} FROM {p})",
            t = ident(table),
            c = ident(column),
            p = ident(parent),
            pc = ident(parent_column),
        );
        let rows: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(pool).await?;
        if rows > 0 {
            problems.push(format!("{rows} row(s) of {table} without their {parent}"));
        }
    }
    if !problems.is_empty() {
        bail!("the database has dangling references: {}", problems.join("; "));
    }
    Ok(())
}

/// Plancher des identités `AUTOINCREMENT` (`sqlite_sequence`) : un
/// identifiant déjà servi puis supprimé ne doit pas resservir.
pub(super) async fn sequences(pool: &SqlitePool) -> Result<BTreeMap<String, i64>> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'sqlite_sequence')",
    )
    .fetch_one(pool)
    .await?;
    if !exists {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT name, seq FROM sqlite_sequence").fetch_all(pool).await?;
    Ok(rows.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str, parents: &[&str]) -> Table {
        Table {
            name: name.into(),
            columns: vec!["id".into()],
            primary_key: vec!["id".into()],
            self_refs: Vec::new(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn parents_come_first_and_cycles_are_refused() {
        let sorted = order(vec![
            table("a", &["c"]),
            table("b", &[]),
            table("c", &["b"]),
            table("d", &["absente"]),
        ])
        .unwrap();
        let names: Vec<&str> = sorted.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["b", "d", "c", "a"]);
        assert!(order(vec![table("a", &["b"]), table("b", &["a"])]).is_err());
    }
}
