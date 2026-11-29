//! Jetons de réception Telegraf (`dmi_…`, migration 0340).
//!
//! Même traitement que les jetons d'API (`auth/token.rs`) : un aléa de 128
//! bits, montré une seule fois, haché en base (SHA-256), retrouvé par son
//! préfixe public puis comparé en temps constant. Mais un jeton de réception
//! n'ouvre **que** l'écriture de séries Telegraf : son préfixe `dmi_` n'est
//! jamais accepté par le garde de session ni par MCP, et un jeton `dmt_` n'est
//! pas accepté ici. Le révoquer, c'est effacer sa ligne.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::http::{HeaderMap, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use subtle::ConstantTimeEq;

/// Préfixe des jetons de réception : « DumbMonit ingestion ».
pub const TOKEN_PREFIX: &str = "dmi_";
const TOKEN_BYTES: usize = 16;
/// Caractères conservés pour l'affichage et la recherche, préfixe compris.
const DISPLAY_LEN: usize = TOKEN_PREFIX.len() + 8;
/// Jetons de réception au plus : un par hôte serait déjà beaucoup.
pub const MAX_TOKENS: i64 = 200;
/// Longueur maximale d'un nom de jeton.
pub const MAX_NAME_LEN: usize = 80;
/// Requêtes par jeton et par minute. Telegraf vide ses tampons toutes les
/// 10 s par défaut : 600 laissent cent hôtes partager un même jeton.
pub const RATE_LIMIT_PER_MINUTE: u32 = 600;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Délai minimal entre deux mises à jour de `last_used_at`.
const TOUCH_INTERVAL: Duration = Duration::from_secs(60);

/// Un jeton, tel que l'interface le liste (jamais son empreinte).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IngestToken {
    pub id: i64,
    pub name: String,
    /// Début du jeton (`dmi_1a2b3c4d`), pour le reconnaître.
    pub prefix: String,
    pub created_by: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub last_used_ip: Option<String>,
}

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn generate() -> String {
    let bytes: [u8; TOKEN_BYTES] = rand::random();
    format!("{TOKEN_PREFIX}{}", hex::encode(bytes))
}

/// Empreinte stockée : SHA-256 du jeton complet. Pas Argon2 : c'est un aléa de
/// 128 bits tiré par le serveur, pas un mot de passe humain, et l'empreinte est
/// recalculée à chaque requête de Telegraf.
pub fn fingerprint(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn display_prefix(token: &str) -> String {
    token.chars().take(DISPLAY_LEN).collect()
}

fn record(row: &sqlx::sqlite::SqliteRow) -> Result<IngestToken> {
    Ok(IngestToken {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        prefix: row.try_get("prefix")?,
        created_by: row.try_get("created_by")?,
        created_at: row.try_get("created_at")?,
        last_used_at: row.try_get("last_used_at")?,
        last_used_ip: row.try_get("last_used_ip")?,
    })
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<IngestToken>> {
    let rows = sqlx::query(
        "SELECT id, name, prefix, created_by, created_at, last_used_at, last_used_ip
         FROM telegraf_tokens ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("listing the Telegraf tokens")?;
    rows.iter().map(record).collect()
}

pub async fn count(pool: &SqlitePool) -> Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM telegraf_tokens")
        .fetch_one(pool)
        .await
        .context("counting the Telegraf tokens")
}

/// Crée un jeton et renvoie sa forme en clair, la seule fois.
pub async fn create(
    pool: &SqlitePool,
    name: &str,
    created_by: &str,
) -> Result<(IngestToken, String)> {
    let clear = generate();
    let row = sqlx::query(
        "INSERT INTO telegraf_tokens (name, prefix, token_hash, created_by, created_at)
         VALUES (?, ?, ?, ?, ?)
         RETURNING id, name, prefix, created_by, created_at, last_used_at, last_used_ip",
    )
    .bind(name)
    .bind(display_prefix(&clear))
    .bind(fingerprint(&clear))
    .bind(created_by)
    .bind(now_text())
    .fetch_one(pool)
    .await
    .context("creating the Telegraf token")?;
    Ok((record(&row)?, clear))
}

/// Efface un jeton ; renvoie son nom s'il existait.
pub async fn revoke(pool: &SqlitePool, id: i64) -> Result<Option<String>> {
    let name: Option<String> =
        sqlx::query_scalar("DELETE FROM telegraf_tokens WHERE id = ? RETURNING name")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("revoking the Telegraf token")?;
    Ok(name)
}

/// Le jeton présenté par Telegraf, sous l'une des formes qu'il sait envoyer :
/// `Authorization: Bearer …` (`outputs.http`), `Token …` (`outputs.influxdb_v2`)
/// ou `Basic` (`outputs.influxdb`, le jeton en mot de passe).
pub fn presented(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, rest) = value.split_once(' ')?;
    let rest = rest.trim();
    let token = if scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("token") {
        rest.to_string()
    } else if scheme.eq_ignore_ascii_case("basic") {
        let decoded = BASE64.decode(rest).ok()?;
        let decoded = String::from_utf8(decoded).ok()?;
        let (first, second) = decoded.split_once(':').unwrap_or((decoded.as_str(), ""));
        if second.is_empty() { first.to_string() } else { second.to_string() }
    } else {
        return None;
    };
    token.starts_with(TOKEN_PREFIX).then_some(token)
}

/// Le jeton correspondant, ou `None`. L'empreinte est comparée en temps
/// constant à chaque candidat de même préfixe.
pub async fn authenticate(
    pool: &SqlitePool,
    clear: &str,
    ip: Option<IpAddr>,
) -> Result<Option<(i64, String)>> {
    let rows = sqlx::query(
        "SELECT id, name, token_hash, last_used_at, last_used_ip
         FROM telegraf_tokens WHERE prefix = ?",
    )
    .bind(display_prefix(clear))
    .fetch_all(pool)
    .await
    .context("checking the Telegraf token")?;
    let presented = fingerprint(clear);
    for row in &rows {
        let stored: Vec<u8> = row.try_get("token_hash")?;
        if !bool::from(stored.ct_eq(&presented)) {
            continue;
        }
        let id: i64 = row.try_get("id")?;
        let name: String = row.try_get("name")?;
        let last_ip: Option<String> = row.try_get("last_used_ip")?;
        let last_at: Option<String> = row.try_get("last_used_at")?;
        touch(pool, id, last_at.is_some(), last_ip.as_deref(), ip).await;
        return Ok(Some((id, name)));
    }
    Ok(None)
}

static TOUCHED: LazyLock<Mutex<HashMap<i64, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Note la dernière utilisation, au plus une fois par minute, sauf changement
/// d'adresse. Un échec n'empêche pas l'écriture : c'est un indice d'affichage.
async fn touch(pool: &SqlitePool, id: i64, seen: bool, last_ip: Option<&str>, ip: Option<IpAddr>) {
    let ip_text = ip.map(|ip| ip.to_string());
    let now = Instant::now();
    {
        let mut touched = TOUCHED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let recent = touched.get(&id).is_some_and(|at| now.duration_since(*at) < TOUCH_INTERVAL);
        if seen && recent && ip_text.as_deref() == last_ip {
            return;
        }
        touched.insert(id, now);
    }
    let result =
        sqlx::query("UPDATE telegraf_tokens SET last_used_at = ?, last_used_ip = ? WHERE id = ?")
            .bind(now_text())
            .bind(ip_text)
            .bind(id)
            .execute(pool)
            .await;
    if let Err(error) = result {
        tracing::warn!(?error, "Telegraf token: last use not recorded");
    }
}

/// Plafond d'appels par jeton, à fenêtre fixe, en mémoire.
#[derive(Default)]
pub struct RateLimiter {
    windows: HashMap<i64, (Instant, u32)>,
}

impl RateLimiter {
    /// Compte un appel ; en cas de refus, les secondes à attendre.
    pub fn check(&mut self, token: i64, now: Instant, limit: u32) -> Result<(), u64> {
        let entry = self.windows.entry(token).or_insert((now, 0));
        if now.duration_since(entry.0) >= RATE_WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return Err(RATE_WINDOW.saturating_sub(now.duration_since(entry.0)).as_secs() + 1);
        }
        entry.1 += 1;
        if self.windows.len() > 512 {
            self.windows.retain(|_, (start, _)| now.duration_since(*start) < RATE_WINDOW);
        }
        Ok(())
    }
}

static LIMITER: LazyLock<Mutex<RateLimiter>> = LazyLock::new(Mutex::default);

/// Compte un appel du jeton contre le plafond global.
pub fn rate(token: i64) -> Result<(), u64> {
    LIMITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).check(
        token,
        Instant::now(),
        RATE_LIMIT_PER_MINUTE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(value: &str) -> HeaderMap {
        let mut map = HeaderMap::new();
        map.insert(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        map
    }

    #[test]
    fn formes_d_authentification_de_telegraf() {
        let token = "dmi_00112233445566778899aabbccddeeff";
        assert_eq!(presented(&headers(&format!("Bearer {token}"))).as_deref(), Some(token));
        assert_eq!(presented(&headers(&format!("Token {token}"))).as_deref(), Some(token));
        let basic = BASE64.encode(format!("telegraf:{token}"));
        assert_eq!(presented(&headers(&format!("Basic {basic}"))).as_deref(), Some(token));
        // Un jeton d'API n'est pas un jeton de réception.
        assert_eq!(presented(&headers("Bearer dmt_0011")), None);
        assert_eq!(presented(&HeaderMap::new()), None);
    }

    #[test]
    fn plafond_par_jeton() {
        let mut limiter = RateLimiter::default();
        let start = Instant::now();
        assert!(limiter.check(1, start, 2).is_ok());
        assert!(limiter.check(1, start, 2).is_ok());
        assert!(limiter.check(1, start, 2).is_err());
        assert!(limiter.check(2, start, 2).is_ok(), "un autre jeton a sa propre fenêtre");
        assert!(limiter.check(1, start + RATE_WINDOW, 2).is_ok(), "fenêtre suivante");
    }

    #[test]
    fn jetons_distincts_et_prefixes() {
        let (a, b) = (generate(), generate());
        assert_ne!(a, b);
        assert!(a.starts_with(TOKEN_PREFIX) && a.len() == TOKEN_PREFIX.len() + 32);
        assert_eq!(display_prefix(&a).len(), DISPLAY_LEN);
    }
}
