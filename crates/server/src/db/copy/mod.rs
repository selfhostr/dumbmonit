//! `dumbmonit db copy` : copie de la base d'un moteur à l'autre, serveur
//! arrêté (docs/install/postgresql.md).
//!
//! * `--to postgres://…` : du fichier SQLite vers une base PostgreSQL neuve.
//!   Le fichier n'est qu'ouvert en lecture et reste le chemin du retour.
//!   Toute la copie tient dans une transaction PostgreSQL : un échec, à
//!   n'importe quelle étape, ne laisse dans la cible que le schéma migré.
//! * `--to sqlite:/data/dumbmonit.db` : d'une base PostgreSQL vers un fichier
//!   SQLite neuf ([`reverse`]), avec les mêmes vérifications.
//!
//! La bascule demandée depuis l'interface ([`super::switch`]) passe par ces
//! mêmes fonctions au démarrage suivant.

mod probe;
mod reverse;
mod source;
mod target;
mod value;

pub use probe::{Probe, probe, redact};
pub use reverse::{copy_to_sqlite, sqlite_files};

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

/// Lignes par requête d'insertion, sous le plafond des paramètres PostgreSQL.
pub const DEFAULT_BATCH: usize = 500;

const USAGE: &str = "usage: dumbmonit db copy --to postgres://USER[:PASSWORD]@HOST[:PORT]/DATABASE \
                     [--from PATH] [--batch-size N]\n       \
                     dumbmonit db copy --to sqlite:PATH [--from postgres://…] [--batch-size N]";

/// Ce que la copie a fait, table par table.
#[derive(Debug, Clone)]
pub struct Report {
    /// Fichier SQLite, ou hôte, port et base PostgreSQL sans identifiants.
    pub source: String,
    /// Hôte, port et base de la cible sans identifiants, ou fichier SQLite.
    pub target: String,
    /// Dernière migration, la même des deux côtés.
    pub version: i64,
    pub tables: Vec<TableReport>,
    /// Identités recalées.
    pub identities: usize,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableReport {
    pub name: String,
    pub rows: u64,
    /// Début de la somme de contrôle des clés primaires, la même des deux côtés.
    pub checksum: String,
}

impl Report {
    pub fn rows(&self) -> u64 {
        self.tables.iter().map(|t| t.rows).sum()
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "source    {}", self.source)?;
        writeln!(f, "target    {}", self.target)?;
        writeln!(f, "schema    migration {}", self.version)?;
        let width = self.tables.iter().map(|t| t.name.len()).max().unwrap_or(5).max(5);
        writeln!(f, "{:<width$}  {:>10}  key checksum", "table", "rows")?;
        for table in &self.tables {
            writeln!(f, "{:<width$}  {:>10}  {}", table.name, table.rows, table.checksum)?;
        }
        writeln!(
            f,
            "copied {} rows in {} tables, {} identities reset, in {:.1} s; \
             row counts and key checksums match",
            self.rows(),
            self.tables.len(),
            self.identities,
            self.elapsed.as_secs_f64()
        )
    }
}

/// Identifiant cité pour SQLite comme pour PostgreSQL (`user` est réservé
/// côté PostgreSQL, par exemple).
pub(crate) fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Options de connexion à la cible : l'URL, avec le mot de passe de
/// `DUMBMONIT_DATABASE_PASSWORD_FILE` si elle n'en porte pas.
pub fn target_options(url: &str) -> Result<PgConnectOptions> {
    if !super::postgres::is_postgres_url(url) {
        bail!("--to expects a postgres:// URL");
    }
    super::postgres::connect_options(url)
}

/// Chemin d'une URL `sqlite:PATH` (`sqlite:/data/dumbmonit.db` ou
/// `sqlite:///data/dumbmonit.db`) ; `None` pour toute autre URL.
pub fn sqlite_path(url: &str) -> Option<PathBuf> {
    let rest = url.trim().strip_prefix("sqlite:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    (!rest.is_empty()).then(|| PathBuf::from(rest))
}

fn describe(options: &PgConnectOptions) -> String {
    super::postgres::describe(options)
}

/// Copie `source` vers la base PostgreSQL désignée par `options`.
pub async fn copy(source: &Path, options: PgConnectOptions, batch: usize) -> Result<Report> {
    let started = Instant::now();
    source::ensure_not_in_use(source)?;
    source::ensure_ha_allows()?;
    let sqlite = source::open(source).await?;
    let result = copy_from(&sqlite, source, options, batch, started).await;
    sqlite.close().await;
    result
}

async fn copy_from(
    sqlite: &sqlx::SqlitePool,
    path: &Path,
    options: PgConnectOptions,
    batch: usize,
    started: Instant,
) -> Result<Report> {
    let version = source::ensure_migrated(sqlite).await?;
    let tables = source::tables(sqlite).await?;
    source::ensure_consistent(sqlite).await?;
    let floors = source::sequences(sqlite).await?;

    let target_name = describe(&options);
    let pg = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("connecting to {target_name}"))?;
    let result = async {
        target::migrate(&pg, version).await?;
        let columns = target::columns(&pg).await?;
        target::ensure_same_schema(&tables, &columns)?;
        target::ensure_empty(&pg, &tables).await?;

        let mut tx = pg.begin().await?;
        target::begin(&mut tx, &tables).await?;
        let mut reports = Vec::with_capacity(tables.len());
        let mut copied = Vec::with_capacity(tables.len());
        for table in &tables {
            let cols = &columns[&table.name];
            copied.push(target::copy_table(sqlite, &mut tx, table, cols, batch).await?);
        }
        let identities = target::reset_identities(&mut tx, &floors).await?;
        target::finish(&mut tx, &tables).await?;
        for (table, from) in tables.iter().zip(&copied) {
            let read = target::verify(&mut tx, table, &columns[&table.name]).await?;
            if read.rows != from.rows {
                bail!(
                    "{}: {} rows read from SQLite, {} in PostgreSQL",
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
        // Statistiques du planificateur, absentes d'une base tout juste remplie.
        sqlx::query("ANALYZE").execute(&pg).await.context("analysing the copied tables")?;
        Ok(Report {
            source: path.display().to_string(),
            target: target_name.clone(),
            version,
            tables: reports,
            identities,
            elapsed: started.elapsed(),
        })
    }
    .await;
    pg.close().await;
    result
}

/// Point d'entrée de `dumbmonit db …` ; rend le code de sortie.
pub fn cli(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("copy") {
        eprintln!("{USAGE}");
        return 2;
    }
    let mut to = None;
    let mut from = None;
    let mut batch = DEFAULT_BATCH;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || inline.clone().or_else(|| rest.next().cloned());
        match flag {
            "--to" => to = value(),
            "--from" => from = value(),
            "--batch-size" => match value().and_then(|v| v.parse::<usize>().ok()) {
                Some(n) if n > 0 => batch = n,
                _ => {
                    eprintln!("--batch-size expects a positive number\n{USAGE}");
                    return 2;
                }
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            other => {
                eprintln!("unknown argument {other}\n{USAGE}");
                return 2;
            }
        }
    }
    let Some(to) = to else {
        eprintln!("{USAGE}");
        return 2;
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("db copy: cannot start the async runtime: {error}");
            return 1;
        }
    };
    if let Some(target) = sqlite_path(&to) {
        return cli_to_sqlite(&runtime, from, &target, batch);
    }
    let source = from.map_or_else(|| data_dir().join(super::DATABASE_FILE), PathBuf::from);
    let options = match target_options(&to) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("db copy: {error:#} (or sqlite:PATH to copy back to SQLite)");
            return 2;
        }
    };
    println!("copying {} to {} …", source.display(), describe(&options));
    match runtime.block_on(copy(&source, options, batch)) {
        Ok(report) => {
            print!("{report}");
            println!("the SQLite file was left untouched");
            0
        }
        Err(error) => {
            eprintln!("db copy failed, no data was committed to the target: {error:#}");
            1
        }
    }
}

/// `--to sqlite:PATH` : la source est `--from`, sinon la base en service
/// (`DUMBMONIT_DATABASE_URL`, puis le choix fait dans l'interface).
fn cli_to_sqlite(
    runtime: &tokio::runtime::Runtime,
    from: Option<String>,
    target: &Path,
    batch: usize,
) -> i32 {
    let url = match from {
        Some(url) => Some(url),
        None => match crate::config::env_var("DUMBMONIT_DATABASE_URL") {
            Some(url) => Some(url),
            None => match super::switch::persisted_url(&data_dir()) {
                Ok(url) => url,
                Err(error) => {
                    eprintln!("db copy: {error:#}");
                    return 2;
                }
            },
        },
    };
    let Some(url) = url.filter(|url| !url.trim().is_empty()) else {
        eprintln!("db copy: nothing to copy from: pass --from postgres://…\n{USAGE}");
        return 2;
    };
    let options = match super::postgres::connect_options(&url) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("db copy: --from: {}", redact(&format!("{error:#}"), &url));
            return 2;
        }
    };
    println!("copying {} to {} …", describe(&options), target.display());
    match runtime.block_on(copy_to_sqlite(options, target, batch)) {
        Ok(report) => {
            print!("{report}");
            println!("the PostgreSQL database was left untouched");
            0
        }
        Err(error) => {
            let error = redact(&format!("{error:#}"), &url);
            eprintln!("db copy failed, the SQLite file was not created: {error}");
            1
        }
    }
}

fn data_dir() -> PathBuf {
    PathBuf::from(
        crate::config::env_var("DUMBMONIT_DATA_DIR")
            .map(|dir| dir.trim().to_string())
            .unwrap_or_else(|| "/data".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_targets_are_recognised() {
        let expected = Some(PathBuf::from("/data/dumbmonit.db"));
        assert_eq!(sqlite_path("sqlite:/data/dumbmonit.db"), expected);
        assert_eq!(sqlite_path("sqlite:///data/dumbmonit.db"), expected);
        assert_eq!(sqlite_path("sqlite:"), None);
        assert_eq!(sqlite_path("postgres://h/db"), None);
    }
}
