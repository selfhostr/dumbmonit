pub mod abb_runs;
pub mod activedirectory;
pub mod alert_insights;
pub mod alerts;
mod backend;
pub mod copy;
pub mod lun_links;
pub mod monitor_templates;
pub mod multisite;
pub mod opnsense;
pub mod pbs;
pub mod pdm;
pub mod pmg;
pub mod postgres;
pub mod relay_backlog;
pub mod status_lang;
pub mod status_pages;
pub mod target_channels;
pub mod targets;
pub mod truenas;

use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

pub use backend::{
    Bind, Db, Decodable, Dialect, Executor, Index, Query, QueryAs, QueryResult, QueryScalar, Row,
    Target, Tx, TxConn, postgres_sql, query, query_as, query_scalar, rewrite_placeholders,
};

pub use postgres::DEFAULT_PG_POOL_SIZE;

use crate::config::Config;
use crate::crypto::{self, Cipher};

// Migrations incorporées par `dumbmonit-migrations` (`crates/migrations/sqlite`).
use dumbmonit_migrations::SQLITE as MIGRATOR;

/// Migrations PostgreSQL (`crates/migrations/postgres`) : un schéma de référence
/// au numéro de la dernière migration SQLite de l'époque, puis chaque nouvelle
/// migration écrite une seconde fois, même numéro et même nom.
pub use dumbmonit_migrations::POSTGRES as MIGRATOR_PG;

/// Horodatage tel que stocké en base et rendu par l'API : UTC, sans suffixe.
pub fn timestamp(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// [`timestamp`] de l'instant présent.
///
/// Remplace `datetime` et `strftime` de SQLite appliqués à `'now'` dans ce format : l'heure
/// est calculée en Rust puis liée en paramètre, ce qui garde le SQL portable.
pub fn now() -> String {
    timestamp(Utc::now())
}

/// Horodatage ISO 8601 suffixé `Z` (`%Y-%m-%dT%H:%M:%SZ`), le format des
/// colonnes autrefois remplies par `strftime` avec ce motif et `'now'`.
pub fn timestamp_iso_z(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// [`timestamp_iso_z`] de l'instant présent.
pub fn now_iso_z() -> String {
    timestamp_iso_z(Utc::now())
}

/// Horodatage ISO 8601 sans suffixe (`%Y-%m-%dT%H:%M:%S`), le format des
/// colonnes autrefois remplies par `strftime` avec ce motif et `'now'`.
pub fn timestamp_iso(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// [`timestamp_iso`] de l'instant présent.
pub fn now_iso() -> String {
    timestamp_iso(Utc::now())
}

/// Horodatage ISO 8601 à la milliseconde suffixé `Z`, le format de
/// `strftime` de SQLite avec le motif `%Y-%m-%dT%H:%M:%fZ`.
pub fn timestamp_iso_millis_z(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// [`timestamp_iso_millis_z`] de l'instant présent.
pub fn now_iso_millis_z() -> String {
    timestamp_iso_millis_z(Utc::now())
}

/// Instant présent décalé de `delta` (négatif pour le passé). Sert aux bornes
/// autrefois écrites en SQL avec un modificateur `'-N minutes'`, à formater ensuite avec
/// l'aide qui correspond au format de la colonne comparée.
pub fn shifted(delta: TimeDelta) -> DateTime<Utc> {
    Utc::now() + delta
}

/// Relit un horodatage stocké dans l'un des formats écrits par l'application :
/// `2024-05-01 12:00:00` ou `2024-05-01T12:00:00`, avec ou sans fraction de
/// seconde, avec ou sans `Z`.
pub fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    let raw = raw.strip_suffix('Z').unwrap_or(raw);
    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(raw, format).ok())
        .map(|naive| naive.and_utc())
}

/// Secondes écoulées depuis un horodatage stocké (`None` s'il est absent ou
/// illisible). Remplace la différence de deux `strftime` au motif `'%s'` en SQL.
pub fn seconds_since(raw: Option<&str>) -> Option<i64> {
    raw.and_then(parse_timestamp).map(|at| (Utc::now() - at).num_seconds())
}

/// Violation d'unicité portée par `error` ou l'une de ses causes, quel que soit le
/// moteur : se fie au code d'erreur du pilote plutôt qu'au texte de SQLite
/// (« UNIQUE constraint failed »). Le message rendu nomme la contrainte ou les
/// colonnes en cause, ce qui permet de distinguer deux index uniques.
pub fn unique_violation(
    error: &anyhow::Error,
) -> Option<&(dyn sqlx::error::DatabaseError + 'static)> {
    error.chain().find_map(|cause| {
        let database = cause.downcast_ref::<sqlx::Error>()?.as_database_error()?;
        database.is_unique_violation().then_some(database)
    })
}

/// Vrai si `error` (ou l'une de ses causes) est une violation d'unicité.
pub fn is_unique_violation(error: &anyhow::Error) -> bool {
    unique_violation(error).is_some()
}

/// Connexions ouvertes en parallèle quand rien n'est précisé.
///
/// Chaque connexion coûte un thread `sqlx-sqlite` et son cache de pages (2 Mo) :
/// quatre couvrent une interface ouverte, le planificateur et l'alerting sans
/// jamais se gêner, grâce au mode WAL.
pub const DEFAULT_POOL_SIZE: u32 = 4;

/// Nom courant du fichier de base de données.
pub const DATABASE_FILE: &str = "dumbmonit.db";

/// Ouvre la base, applique les migrations et règle SQLite pour notre profil d'usage.
pub async fn open(path: &Path) -> Result<Db> {
    open_with(path, DEFAULT_POOL_SIZE).await
}

/// Comme [`open`], avec un nombre maximal de connexions choisi par l'appelant
/// (`DUMBMONIT_DB_POOL` côté serveur).
pub async fn open_with(path: &Path, pool_size: u32) -> Result<Db> {
    let pool = connect(path, pool_size).await?;
    MIGRATOR.run(&pool).await.context("application des migrations")?;
    Ok(Db::Sqlite(pool))
}

/// Ouvre la base choisie par la configuration : PostgreSQL si
/// `DUMBMONIT_DATABASE_URL` est posée, le fichier SQLite de `data_dir` sinon.
pub async fn open_configured(config: &Config) -> Result<Db> {
    match &config.database_url {
        Some(url) => postgres::open(url, config.db_pool_size).await,
        None => open_with(&config.database_path(), config.db_pool_size).await,
    }
}

/// Ouvre la base en n'appliquant les migrations que jusqu'à `version` incluse.
///
/// Sert aux tests qui reconstituent une instance ancienne avant de vérifier
/// qu'[`open`] la fait avancer sans perte ; le serveur, lui, n'en a pas l'usage.
pub async fn open_up_to(path: &Path, version: i64) -> Result<Db> {
    let pool = connect(path, DEFAULT_POOL_SIZE).await?;
    MIGRATOR.run_to(version, &pool).await.context("application partielle des migrations")?;
    Ok(Db::Sqlite(pool))
}

async fn connect(path: &Path, pool_size: u32) -> Result<SqlitePool> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating data directory {}", parent.display()))?;
    }

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        // WAL : les lectures de l'interface ne bloquent jamais les écritures du
        // planificateur, ce qui compte dès quelques dizaines de cibles.
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        // NORMAL plutôt que FULL : sur du monitoring, perdre la dernière seconde de
        // métadonnées en cas de coupure brutale est sans conséquence.
        .synchronous(sqlx::sqlite::SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(5))
        // Cache de pages borné à 2 Mo par connexion (valeur négative : en Kio).
        // La base tient en quelques Mo : au-delà, le cache ne ferait que
        // dupliquer le cache de fichiers du noyau dans la mémoire du processus.
        .pragma("cache_size", "-2048")
        // Les tables temporaires (tris, index de requête) restent en mémoire :
        // elles sont minuscules ici, et cela évite des écritures sur le volume.
        .pragma("temp_store", "MEMORY");

    let pool = SqlitePoolOptions::new()
        .max_connections(pool_size.max(1))
        // Une connexion inactive est fermée après cinq minutes : après une rafale
        // (démarrage, chargement de l'interface), le pool retombe à une ou deux
        // connexions et rend leurs threads et leurs caches.
        .idle_timeout(std::time::Duration::from_secs(300))
        .min_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("ouverture de la base {}", path.display()))?;

    Ok(pool)
}

/// Établit le chiffrement de l'instance.
///
/// Au premier démarrage, génère le sel et enregistre le témoin. Ensuite, vérifie que
/// le secret fourni est bien celui d'origine et échoue explicitement sinon.
pub async fn init_cipher(pool: &Db, secret: &str) -> Result<Cipher> {
    let existing = query("SELECT salt, canary FROM instance WHERE id = 1")
        .fetch_optional(pool)
        .await
        .context("reading instance metadata")?;

    match existing {
        Some(row) => {
            let salt: Vec<u8> = row.try_get("salt")?;
            let canary: Vec<u8> = row.try_get("canary")?;
            let cipher = Cipher::derive(secret, &salt)?;
            cipher.verify_canary(&canary)?;
            Ok(cipher)
        }
        None => {
            let salt = crypto::generate_salt();
            let cipher = Cipher::derive(secret, &salt)?;
            let canary = cipher.encrypt_canary()?;
            query("INSERT INTO instance (id, salt, canary) VALUES (1, ?, ?)")
                .bind(&salt)
                .bind(&canary)
                .execute(pool)
                .await
                .context("initialising instance metadata")?;
            Ok(cipher)
        }
    }
}
