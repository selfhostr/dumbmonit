//! Essai d'une base PostgreSQL saisie dans l'interface, avant d'y basculer :
//! connexion, version, encodage, ICU, et base vide (ou seulement migrée par
//! DumbMonit, sans données). Rien n'y est écrit.
//!
//! Les messages ne reprennent jamais l'URL ni le mot de passe ([`redact`]).

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use sqlx::{AssertSqlSafe, Connection, PgConnection};

use super::target::count_unseeded;
use crate::db::postgres::{self, MIN_SERVER_VERSION};

/// Attente maximale de tout l'essai.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Verdict de l'essai, tel que l'API le rend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Probe {
    pub ok: bool,
    /// Version du serveur (`16.4`), dès qu'elle a pu être lue.
    pub server_version: Option<String>,
    pub error: Option<String>,
}

/// Essaie la base de `url`.
pub async fn probe(url: &str) -> Probe {
    let mut version = None;
    let outcome = match tokio::time::timeout(TIMEOUT, run(url, &mut version)).await {
        Ok(outcome) => outcome,
        Err(_) => Err(anyhow!("no answer within {} seconds", TIMEOUT.as_secs())),
    };
    match outcome {
        Ok(()) => Probe { ok: true, server_version: version, error: None },
        Err(error) => Probe {
            ok: false,
            server_version: version,
            error: Some(redact(&format!("{error:#}"), url)),
        },
    }
}

async fn run(url: &str, version: &mut Option<String>) -> Result<()> {
    let options = postgres::connect_options(url)?;
    let name = postgres::describe(&options);
    let mut conn = PgConnection::connect_with(&options)
        .await
        .with_context(|| format!("connecting to {name}"))?;
    let result = check(&mut conn, version).await;
    let _ = conn.close().await;
    result
}

async fn check(conn: &mut PgConnection, version: &mut Option<String>) -> Result<()> {
    let number: String = sqlx::query_scalar("SELECT current_setting('server_version_num')")
        .fetch_one(&mut *conn)
        .await
        .context("reading the PostgreSQL server version")?;
    let number: i32 = number.trim().parse().unwrap_or(0);
    let short = format!("{}.{}", number / 10_000, number % 10_000);
    *version = Some(short.clone());
    if number < MIN_SERVER_VERSION {
        bail!(
            "PostgreSQL {short} is too old: DumbMonit needs PostgreSQL {} or later",
            MIN_SERVER_VERSION / 10_000
        );
    }
    let encoding: String = sqlx::query_scalar(
        "SELECT pg_encoding_to_char(encoding)::text FROM pg_database \
         WHERE datname = current_database()",
    )
    .fetch_one(&mut *conn)
    .await
    .context("reading the database encoding")?;
    if encoding != "UTF8" {
        bail!(
            "the database uses the {encoding} encoding: DumbMonit needs UTF8 (create it with \
             ENCODING 'UTF8' LOCALE 'C' TEMPLATE template0)"
        );
    }
    let icu: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_collation WHERE collprovider = 'i'")
        .fetch_one(&mut *conn)
        .await
        .context("looking for ICU collations")?;
    if icu == 0 {
        bail!("this PostgreSQL server was built without ICU, which DumbMonit needs");
    }
    ensure_empty(conn).await
}

/// Une base neuve, ou migrée par DumbMonit sans rien d'autre que les lignes
/// de ses migrations (une copie interrompue laisse ce schéma vide).
async fn ensure_empty(conn: &mut PgConnection) -> Result<()> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' ORDER BY 1",
    )
    .fetch_all(&mut *conn)
    .await
    .context("reading the database schema")?;
    if tables.is_empty() {
        return Ok(());
    }
    if !tables.iter().any(|t| t == "_sqlx_migrations") {
        bail!(
            "the database already holds {} tables that DumbMonit did not create: use a new, \
             empty database",
            tables.len()
        );
    }
    let mut filled = Vec::new();
    for table in tables.iter().filter(|t| *t != "_sqlx_migrations") {
        let rows: i64 = sqlx::query_scalar(AssertSqlSafe(count_unseeded(table)))
            .fetch_one(&mut *conn)
            .await
            .with_context(|| format!("counting the rows of {table}"))?;
        if rows > 0 {
            filled.push(table.as_str());
        }
    }
    if !filled.is_empty() {
        bail!(
            "the database already holds DumbMonit data ({}): use a new, empty database",
            filled.join(", ")
        );
    }
    Ok(())
}

/// Retire d'un message l'URL et le mot de passe qu'elle porte.
pub fn redact(message: &str, url: &str) -> String {
    let url = url.trim();
    let mut out = message.to_string();
    if !url.is_empty() {
        out = out.replace(url, "(url)");
    }
    if let Ok(parsed) = reqwest::Url::parse(url)
        && let Some(password) = parsed.password().filter(|p| p.len() >= 3)
    {
        out = out.replace(password, "***");
        if let Ok(decoded) = percent_decode(password)
            && decoded.len() >= 3
        {
            out = out.replace(&decoded, "***");
        }
    }
    out
}

/// Décodage `%XX` d'un mot de passe tiré d'une URL.
fn percent_decode(text: &str) -> Result<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])?;
            out.push(u8::from_str_radix(hex, 16)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(String::from_utf8(out)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_reach_the_message() {
        let url = "postgres://dumbmonit:s3cr%40t-pw@db.example:5432/dm";
        let message = format!("connecting to {url}: password s3cr@t-pw refused (s3cr%40t-pw)");
        let clean = redact(&message, url);
        assert!(!clean.contains("s3cr"), "{clean}");
        assert!(clean.contains("(url)"), "{clean}");
        assert_eq!(redact("no secret here", "postgres://h/db"), "no secret here");
        assert_eq!(percent_decode("a%20b").unwrap(), "a b");
    }

    #[tokio::test]
    async fn an_unreachable_server_is_reported_without_the_password() {
        let probe = probe("postgres://u:topsecret@127.0.0.1:1/dm").await;
        assert!(!probe.ok);
        let error = probe.error.expect("message");
        assert!(!error.contains("topsecret"), "{error}");
        let probe = super::probe("mysql://u:topsecret@h/dm").await;
        assert!(!probe.ok);
        assert!(!probe.error.unwrap().contains("topsecret"));
    }
}
