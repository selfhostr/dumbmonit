//! `dumbmonit db copy --to postgres://…` : copie d'une base SQLite vers une base
//! PostgreSQL neuve, serveur arrêté (docs/install/postgresql.md).
//!
//! Le fichier SQLite n'est qu'ouvert en lecture et reste le chemin du retour.
//! Toute la copie tient dans une transaction PostgreSQL : un échec, à
//! n'importe quelle étape, ne laisse dans la cible que le schéma migré.

mod source;
mod target;
mod value;

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

/// Lignes par requête d'insertion, sous le plafond des paramètres PostgreSQL.
pub const DEFAULT_BATCH: usize = 500;

const USAGE: &str = "usage: dumbmonit db copy --to postgres://USER[:PASSWORD]@HOST[:PORT]/DATABASE \
                     [--from PATH] [--batch-size N]";

/// Ce que la copie a fait, table par table.
#[derive(Debug, Clone)]
pub struct Report {
    pub source: PathBuf,
    /// Hôte, port et base de la cible, sans identifiants.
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
        writeln!(f, "source    {}", self.source.display())?;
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
    let url = url.trim();
    if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
        bail!("--to expects a postgres:// URL");
    }
    let mut options = PgConnectOptions::from_str(url).context("invalid PostgreSQL URL")?;
    let has_password = reqwest::Url::parse(url).is_ok_and(|parsed| parsed.password().is_some());
    if !has_password && let Some(file) = crate::config::env_var("DUMBMONIT_DATABASE_PASSWORD_FILE")
    {
        let password = std::fs::read_to_string(file.trim())
            .with_context(|| format!("reading DUMBMONIT_DATABASE_PASSWORD_FILE ({file})"))?;
        options = options.password(password.trim_end_matches(['\r', '\n']));
    }
    Ok(options)
}

fn describe(options: &PgConnectOptions) -> String {
    format!(
        "postgres://{}:{}/{}",
        options.get_host(),
        options.get_port(),
        options.get_database().unwrap_or("(default)")
    )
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
            source: path.to_path_buf(),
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
            "--from" => from = value().map(PathBuf::from),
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
    let source = from.unwrap_or_else(|| data_dir().join(super::DATABASE_FILE));
    let options = match target_options(&to) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("db copy: {error:#}");
            return 2;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("db copy: cannot start the async runtime: {error}");
            return 1;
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

fn data_dir() -> PathBuf {
    PathBuf::from(
        crate::config::env_var("DUMBMONIT_DATA_DIR")
            .map(|dir| dir.trim().to_string())
            .unwrap_or_else(|| "/data".into()),
    )
}
