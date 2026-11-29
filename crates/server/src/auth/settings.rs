//! Réglages persistants : la table `settings`, un JSON par clé.
//!
//! Deux façons d'écrire : en clair pour ce qui peut se lire avec `sqlite3`, et
//! chiffré avec le secret d'instance pour ce qui ne doit jamais traîner — le
//! secret client OIDC vaut un mot de passe.

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::crypto::Cipher;
use crate::db::{self, Db};

async fn read_raw(pool: &Db, key: &str) -> Result<Option<Vec<u8>>> {
    let row = db::query("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await
        .with_context(|| format!("lecture du réglage {key}"))?;
    row.map(|row| row.try_get::<Vec<u8>, _>("value").map_err(Into::into)).transpose()
}

async fn write_raw(pool: &Db, key: &str, value: &[u8]) -> Result<()> {
    db::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value,
             updated_at = ?",
    )
    .bind(key)
    .bind(value)
    .bind(crate::db::now_iso_z())
    .execute(pool)
    .await
    .with_context(|| format!("écriture du réglage {key}"))?;
    Ok(())
}

/// Lit un réglage en clair. `None` s'il n'a jamais été écrit.
pub async fn get<T: DeserializeOwned>(pool: &Db, key: &str) -> Result<Option<T>> {
    match read_raw(pool, key).await? {
        Some(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).with_context(|| format!("réglage {key} illisible"))?,
        )),
        None => Ok(None),
    }
}

pub async fn set<T: Serialize>(pool: &Db, key: &str, value: &T) -> Result<()> {
    write_raw(pool, key, &serde_json::to_vec(value)?).await
}

/// Lit un réglage chiffré, déchiffré à la volée.
pub async fn get_secret(pool: &Db, cipher: &Cipher, key: &str) -> Result<Option<String>> {
    match read_raw(pool, key).await? {
        Some(bytes) => {
            let plain = cipher.decrypt(&bytes).with_context(|| format!("réglage {key}"))?;
            Ok(Some(String::from_utf8(plain).context("réglage chiffré non textuel")?))
        }
        None => Ok(None),
    }
}

pub async fn set_secret(pool: &Db, cipher: &Cipher, key: &str, value: &str) -> Result<()> {
    write_raw(pool, key, &cipher.encrypt(value.as_bytes())?).await
}

pub async fn delete(pool: &Db, key: &str) -> Result<()> {
    db::query("DELETE FROM settings WHERE key = ?")
        .bind(key)
        .execute(pool)
        .await
        .with_context(|| format!("suppression du réglage {key}"))?;
    Ok(())
}
