//! Identifiant stable de l'instance (`server_id`).
//!
//! L'application mobile peut suivre plusieurs serveurs : elle range chaque
//! appairage sous cet identifiant, et chaque notification Web Push le porte,
//! pour que l'ouvrir, l'acquitter ou faire taire l'équipement s'adresse au bon
//! serveur — quelle que soit l'adresse par laquelle on le joint.
//!
//! Un UUID v4 tiré au premier besoin et gardé dans la table `settings` (clé
//! [`KEY`]). Il n'a rien de secret. Il voyage dans la sauvegarde : une
//! instance restaurée ailleurs reste le même serveur pour les téléphones.

use anyhow::{Context, Result};

use crate::auth::settings;
use crate::db::{self, Db};

/// Clé du réglage dans la table `settings`.
pub const KEY: &str = "server_id";

/// Vrai pour un UUID écrit en minuscules, tirets compris (`8-4-4-4-12`).
pub fn is_valid(id: &str) -> bool {
    let lower_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.bytes().all(lower_hex))
}

/// Tire un nouvel identifiant : UUID v4 (RFC 9562).
pub fn generate() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// L'identifiant enregistré, s'il y en a un de lisible.
pub async fn stored(pool: &Db) -> Result<Option<String>> {
    let value = settings::get::<String>(pool, KEY).await.unwrap_or(None);
    Ok(value.filter(|id| is_valid(id)))
}

/// L'identifiant de l'instance, tiré et enregistré au premier appel. Deux
/// premiers appels simultanés retombent sur la même valeur : seule la
/// première écriture compte.
pub async fn get_or_create(pool: &Db) -> Result<String> {
    if let Some(id) = stored(pool).await? {
        return Ok(id);
    }
    // Une valeur illisible (écrite à la main) est remplacée.
    if settings::get::<serde_json::Value>(pool, KEY).await.ok().flatten().is_some() {
        settings::delete(pool, KEY).await?;
    }
    let fresh = generate();
    db::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO NOTHING")
        .bind(KEY)
        .bind(serde_json::to_vec(&fresh)?)
        .execute(pool)
        .await
        .context("écriture de l'identifiant d'instance")?;
    stored(pool).await?.context("identifiant d'instance absent après écriture")
}

/// Remplace l'identifiant (restauration d'une sauvegarde). Refuse une valeur
/// qui n'est pas un UUID.
pub async fn set(pool: &Db, id: &str) -> Result<()> {
    anyhow::ensure!(is_valid(id), "server_id must be a lowercase UUID");
    settings::set(pool, KEY, &id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_id_is_a_lowercase_uuid_v4() {
        let id = generate();
        assert!(is_valid(&id), "{id}");
        assert_eq!(&id[14..15], "4", "{id}");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"), "{id}");
        assert_ne!(generate(), id);
    }

    #[test]
    fn only_lowercase_uuids_are_valid() {
        assert!(is_valid("0f8e2c1a-1b2c-4d3e-8f90-123456789abc"));
        for bad in [
            "",
            "0F8E2C1A-1B2C-4D3E-8F90-123456789ABC",
            "0f8e2c1a1b2c4d3e8f90123456789abc",
            "0f8e2c1a-1b2c-4d3e-8f90-123456789abz",
            "0f8e2c1a-1b2c-4d3e-8f90-123456789abc-00",
        ] {
            assert!(!is_valid(bad), "{bad}");
        }
    }
}
