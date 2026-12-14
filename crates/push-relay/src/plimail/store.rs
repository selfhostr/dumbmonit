//! Enregistrements des routes Plimail, dans le fichier SQLite du relais
//! Plimail (`RELAY_DB`), ouvert tel quel : même table, mêmes colonnes, mêmes
//! jetons. Les téléphones déjà inscrits n'ont pas à se réinscrire.
//!
//! Le schéma est celui de `apps/push-relay/src/store.ts`, recréé à
//! l'identique s'il manque (base neuve) ; aucune migration.

use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

/// Schéma de Plimail, mot pour mot.
const SCHEMA: &str = "
      CREATE TABLE IF NOT EXISTS registrations (
        token        TEXT PRIMARY KEY,
        platform     TEXT NOT NULL CHECK (platform IN ('apns', 'fcm')),
        device_token TEXT NOT NULL,
        server_key   TEXT NOT NULL,
        sandbox      INTEGER NOT NULL DEFAULT 0,
        created_at   INTEGER NOT NULL,
        UNIQUE (platform, device_token, server_key)
      );
";

/// Plateforme, sous le nom qu'utilise Plimail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlimailPlatform {
    Apns,
    Fcm,
}

impl PlimailPlatform {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "apns" => Some(Self::Apns),
            "fcm" => Some(Self::Fcm),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Apns => "apns",
            Self::Fcm => "fcm",
        }
    }
}

/// Tout ce que le relais sait d'un appareil : ni utilisateur, ni instance,
/// ni courrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// Jeton de l'adresse (`/push/<token>`), 24 octets aléatoires en base64url.
    pub token: String,
    pub platform: PlimailPlatform,
    pub device_token: String,
    /// Clé publique VAPID de l'instance (base64url), telle qu'enregistrée.
    pub server_key: String,
    /// APNs seulement : passerelle de développement.
    pub sandbox: bool,
}

type Row = (String, String, String, String, i64);

fn to_registration(row: Row) -> Option<Registration> {
    let (token, platform, device_token, server_key, sandbox) = row;
    let platform = PlimailPlatform::parse(&platform)?;
    Some(Registration { token, platform, device_token, server_key, sandbox: sandbox == 1 })
}

const BY_KEYS: &str = "SELECT token, platform, device_token, server_key, sandbox \
                       FROM registrations \
                       WHERE platform = ? AND device_token = ? AND server_key = ?";
const BY_TOKEN: &str = "SELECT token, platform, device_token, server_key, sandbox \
                        FROM registrations WHERE token = ?";

pub struct Store {
    pool: SqlitePool,
}

impl Store {
    /// Ouvre (ou crée) la base. `:memory:` donne une base en mémoire (tests).
    pub async fn open(path: &str) -> Result<Self> {
        let (options, connections) = if path == ":memory:" {
            (SqliteConnectOptions::from_str("sqlite::memory:")?, 1)
        } else {
            let options = SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal);
            (options, 4)
        };
        let options = options.busy_timeout(Duration::from_secs(5));
        // Une base en mémoire disparaît avec sa connexion : elle ne se ferme jamais.
        let pool = SqlitePoolOptions::new()
            .max_connections(connections)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await
            .with_context(|| format!("opening RELAY_DB {path}"))?;
        sqlx::raw_sql(SCHEMA)
            .execute(&pool)
            .await
            .with_context(|| format!("preparing RELAY_DB {path}"))?;
        Ok(Self { pool })
    }

    /// Idempotent : le même appareil qui réinscrit la même clé d'instance
    /// retrouve la même adresse (seul `sandbox` est mis à jour).
    pub async fn register(
        &self,
        platform: PlimailPlatform,
        device_token: &str,
        server_key: &str,
        sandbox: bool,
        now_ms: i64,
    ) -> Result<Registration> {
        // Deux essais : une inscription concurrente du même appareil peut
        // gagner la contrainte d'unicité entre la lecture et l'insertion.
        for _ in 0..2 {
            if let Some(existing) = self.find(platform, device_token, server_key).await? {
                if existing.sandbox != sandbox {
                    sqlx::query("UPDATE registrations SET sandbox = ? WHERE token = ?")
                        .bind(i64::from(sandbox))
                        .bind(&existing.token)
                        .execute(&self.pool)
                        .await?;
                }
                return Ok(Registration { sandbox, ..existing });
            }
            let token = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 24]>());
            let inserted = sqlx::query(
                "INSERT INTO registrations (token, platform, device_token, server_key, sandbox, \
                 created_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&token)
            .bind(platform.as_str())
            .bind(device_token)
            .bind(server_key)
            .bind(i64::from(sandbox))
            .bind(now_ms)
            .execute(&self.pool)
            .await;
            match inserted {
                Ok(_) => {
                    let device_token = device_token.to_string();
                    let server_key = server_key.to_string();
                    return Ok(Registration { token, platform, device_token, server_key, sandbox });
                }
                Err(error)
                    if error.as_database_error().is_some_and(|e| e.is_unique_violation()) =>
                {
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
        }
        anyhow::bail!("registration kept conflicting")
    }

    async fn find(
        &self,
        platform: PlimailPlatform,
        device_token: &str,
        server_key: &str,
    ) -> Result<Option<Registration>> {
        let row: Option<Row> = sqlx::query_as(BY_KEYS)
            .bind(platform.as_str())
            .bind(device_token)
            .bind(server_key)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.and_then(to_registration))
    }

    pub async fn get(&self, token: &str) -> Result<Option<Registration>> {
        let row: Option<Row> =
            sqlx::query_as(BY_TOKEN).bind(token).fetch_optional(&self.pool).await?;
        Ok(row.and_then(to_registration))
    }

    pub async fn delete(&self, token: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM registrations WHERE token = ?")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "BKey";

    #[tokio::test]
    async fn une_reinscription_rend_la_meme_adresse_et_met_a_jour_le_bac_a_sable() {
        let store = Store::open(":memory:").await.unwrap();
        let first = store.register(PlimailPlatform::Apns, "ab", KEY, false, 1).await.unwrap();
        assert_eq!(first.token.len(), 32);
        assert!(first.token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)));
        let again = store.register(PlimailPlatform::Apns, "ab", KEY, true, 2).await.unwrap();
        assert_eq!(again.token, first.token);
        assert!(again.sandbox);
        assert!(store.get(&first.token).await.unwrap().unwrap().sandbox);
        // Une autre clé d'instance : une autre adresse pour le même appareil.
        let other = store.register(PlimailPlatform::Apns, "ab", "BOther", false, 3).await.unwrap();
        assert_ne!(other.token, first.token);
        // La même chaîne sur l'autre plateforme : un autre appareil.
        let fcm = store.register(PlimailPlatform::Fcm, "ab", KEY, false, 4).await.unwrap();
        assert_ne!(fcm.token, first.token);
    }

    #[tokio::test]
    async fn supprimer_efface_l_adresse() {
        let store = Store::open(":memory:").await.unwrap();
        let reg = store.register(PlimailPlatform::Fcm, "device", KEY, false, 1).await.unwrap();
        assert_eq!(store.get(&reg.token).await.unwrap(), Some(reg.clone()));
        assert!(store.delete(&reg.token).await.unwrap());
        assert!(!store.delete(&reg.token).await.unwrap());
        assert_eq!(store.get(&reg.token).await.unwrap(), None);
    }

    /// Une base écrite par le relais Plimail (Node) se lit telle quelle.
    #[tokio::test]
    async fn une_base_de_plimail_se_lit_telle_quelle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("relay.sqlite");
        let path = path.to_str().unwrap();
        {
            let store = Store::open(path).await.unwrap();
            // Ligne telle que l'écrit store.ts.
            sqlx::query(
                "INSERT INTO registrations (token, platform, device_token, server_key, sandbox, \
                 created_at) VALUES ('tok-from-node-000000000000000000', 'apns', 'cd', 'BK', 1, 5)",
            )
            .execute(&store.pool)
            .await
            .unwrap();
            store.close().await;
        }
        let store = Store::open(path).await.unwrap();
        let reg = store.get("tok-from-node-000000000000000000").await.unwrap().unwrap();
        assert_eq!(reg.platform, PlimailPlatform::Apns);
        assert_eq!(reg.device_token, "cd");
        assert_eq!(reg.server_key, "BK");
        assert!(reg.sandbox);
        let same = store.register(PlimailPlatform::Apns, "cd", "BK", true, 9).await.unwrap();
        assert_eq!(same.token, "tok-from-node-000000000000000000");
    }
}
