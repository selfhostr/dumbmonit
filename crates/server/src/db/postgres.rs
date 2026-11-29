//! Ouverture d'une base PostgreSQL (`DUMBMONIT_DATABASE_URL`) et vérifications
//! de démarrage. Voir docs/install/postgresql.md.
//!
//! Avant les migrations : version du serveur, encodage `UTF8`, collations ICU
//! disponibles, collation de la base (simple avertissement). Après : collation
//! `nocase` présente et non déterministe. Chaque refus dit quoi corriger.

use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use tracing::{info, warn};

use super::{Db, MIGRATOR_PG};

/// Plus ancienne version de PostgreSQL acceptée, au format de
/// `server_version_num`.
///
/// 15 : la 14 n'est plus maintenue depuis novembre 2026, et rien ici n'exige
/// la 18. La collation `nocase` est non déterministe ; `LIKE` n'y est accepté
/// qu'à partir de PostgreSQL 18, et aucune requête ne s'en sert sur une colonne
/// `nocase` (garde : `tests/it/pg_runtime.rs`).
pub const MIN_SERVER_VERSION: i32 = 150_000;

/// Connexions ouvertes en parallèle quand rien n'est précisé.
pub const DEFAULT_PG_POOL_SIZE: u32 = 10;

/// Variable du fichier qui porte le mot de passe, pour un secret Docker ou
/// Kubernetes plutôt qu'un mot de passe dans l'URL.
pub const PASSWORD_FILE_VAR: &str = "DUMBMONIT_DATABASE_PASSWORD_FILE";

/// Vrai pour une URL `postgres://` ou `postgresql://`.
pub fn is_postgres_url(url: &str) -> bool {
    let url = url.trim();
    url.starts_with("postgres://") || url.starts_with("postgresql://")
}

/// Options de connexion : l'URL (`sslmode` compris), avec le mot de passe de
/// `DUMBMONIT_DATABASE_PASSWORD_FILE` si elle n'en porte pas.
pub fn connect_options(url: &str) -> Result<PgConnectOptions> {
    let url = url.trim();
    if !is_postgres_url(url) {
        bail!("expected a postgres:// URL");
    }
    let mut options = PgConnectOptions::from_str(url).context("invalid PostgreSQL URL")?;
    let has_password = reqwest::Url::parse(url).is_ok_and(|parsed| parsed.password().is_some());
    if !has_password && let Some(file) = crate::config::env_var(PASSWORD_FILE_VAR) {
        let password = std::fs::read_to_string(file.trim())
            .with_context(|| format!("reading {PASSWORD_FILE_VAR} ({file})"))?;
        options = options.password(password.trim_end_matches(['\r', '\n']));
    }
    Ok(options)
}

/// Hôte, port et base visés, sans identifiants : de quoi journaliser.
pub fn describe(options: &PgConnectOptions) -> String {
    format!(
        "postgres://{}:{}/{}",
        options.get_host(),
        options.get_port(),
        options.get_database().unwrap_or("(default)")
    )
}

/// Ouvre la base de `url`, la vérifie et applique les migrations.
pub async fn open(url: &str, pool_size: u32) -> Result<Db> {
    open_with(connect_options(url)?, pool_size).await
}

/// Comme [`open`], avec des options déjà construites.
pub async fn open_with(options: PgConnectOptions, pool_size: u32) -> Result<Db> {
    let target = describe(&options);
    let tls = !matches!(options.get_ssl_mode(), PgSslMode::Disable);
    let pool = PgPoolOptions::new()
        .max_connections(pool_size.max(1))
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(30))
        .idle_timeout(Duration::from_secs(300))
        .connect_with(options)
        .await
        .with_context(|| format!("connecting to {target}"))?;
    let version = check_server(&pool).await?;
    MIGRATOR_PG.run(&pool).await.context(
        "applying the PostgreSQL migrations (a database already migrated by a newer dumbmonit \
         cannot be opened by an older one)",
    )?;
    check_nocase(&pool).await?;
    info!(database = target, version, tls, "PostgreSQL database ready");
    Ok(Db::Postgres(pool))
}

/// Version, encodage, ICU et collation de la base. Rend la version lisible.
async fn check_server(pool: &PgPool) -> Result<String> {
    let (number, version): (String, String) =
        sqlx::query_as("SELECT current_setting('server_version_num'), version()")
            .fetch_one(pool)
            .await
            .context("reading the PostgreSQL server version")?;
    let number: i32 = number.trim().parse().unwrap_or(0);
    let short = format!("{}.{}", number / 10_000, number % 10_000);
    if number < MIN_SERVER_VERSION {
        bail!(
            "PostgreSQL {short} is too old: dumbmonit needs PostgreSQL {} or later ({version})",
            MIN_SERVER_VERSION / 10_000
        );
    }
    let (encoding, provider, collate): (String, String, String) = sqlx::query_as(
        "SELECT pg_encoding_to_char(encoding)::text, datlocprovider::text, datcollate::text \
         FROM pg_database WHERE datname = current_database()",
    )
    .fetch_one(pool)
    .await
    .context("reading the database encoding")?;
    if encoding != "UTF8" {
        bail!(
            "the database uses the {encoding} encoding: dumbmonit needs UTF8 (create it with \
             CREATE DATABASE dumbmonit ENCODING 'UTF8' LOCALE 'C' TEMPLATE template0)"
        );
    }
    if let Some(warning) = collation_warning(&provider, &collate) {
        warn!("{warning}");
    }
    let icu: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_collation WHERE collprovider = 'i'")
        .fetch_one(pool)
        .await
        .context("looking for ICU collations")?;
    if icu == 0 {
        bail!(
            "this PostgreSQL server was built without ICU: dumbmonit needs it for the \
             case-insensitive nocase collation (the official images and distribution packages \
             include it)"
        );
    }
    Ok(short)
}

/// Avertissement si la base ne trie pas le texte octet par octet, comme
/// SQLite : les listes s'afficheraient dans un autre ordre, sans autre gêne.
pub fn collation_warning(provider: &str, collate: &str) -> Option<String> {
    let bytewise = matches!(collate, "C" | "POSIX" | "C.UTF-8" | "C.utf8");
    // `b` : fournisseur intégré (PostgreSQL 17), toujours un ordre par point de code.
    if provider == "b" || (provider == "c" && bytewise) {
        return None;
    }
    Some(format!(
        "the database collation is {collate} (provider {provider}), not C: text sorts in a \
         different order than with SQLite (create the database with LOCALE 'C' to match)"
    ))
}

/// La collation `nocase` créée par la première migration est bien là, et
/// insensible à la casse.
async fn check_nocase(pool: &PgPool) -> Result<()> {
    let deterministic: Option<bool> = sqlx::query_scalar(
        "SELECT collisdeterministic FROM pg_collation \
         WHERE collname = 'nocase' AND pg_collation_is_visible(oid)",
    )
    .fetch_optional(pool)
    .await
    .context("looking for the nocase collation")?;
    match deterministic {
        Some(false) => Ok(()),
        Some(true) => bail!(
            "the nocase collation of this database is case-sensitive: drop it and restart, \
             dumbmonit recreates it (provider icu, deterministic = false)"
        ),
        None => bail!(
            "the nocase collation is missing from the search path: the database was not \
             migrated by dumbmonit"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_collation_c_ne_donne_pas_d_avertissement() {
        assert!(collation_warning("c", "C").is_none());
        assert!(collation_warning("c", "C.UTF-8").is_none());
        assert!(collation_warning("b", "C").is_none());
        assert!(collation_warning("c", "en_US.utf8").is_some());
        assert!(collation_warning("i", "und").is_some());
    }

    #[test]
    fn seules_les_url_postgres_sont_acceptees() {
        assert!(is_postgres_url("postgres://u@h/db"));
        assert!(is_postgres_url(" postgresql://h/db"));
        assert!(!is_postgres_url("sqlite:///data/dumbmonit.db"));
        assert!(connect_options("mysql://h/db").is_err());
        let options = connect_options("postgres://u:p@db.example:6543/dm?sslmode=require").unwrap();
        assert_eq!(describe(&options), "postgres://db.example:6543/dm");
        assert!(matches!(options.get_ssl_mode(), PgSslMode::Require));
    }
}
