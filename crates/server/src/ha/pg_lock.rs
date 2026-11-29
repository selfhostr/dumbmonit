//! Verrou de l'actif sur PostgreSQL.
//!
//! Avec PostgreSQL, les deux serveurs visent la même base : le bail du
//! répertoire partagé ne suffit plus à garantir un seul planificateur, une
//! promotion forcée laissant l'ancien actif tourner jusqu'à son battement
//! suivant. L'actif tient donc en plus un verrou consultatif de session
//! (`pg_try_advisory_lock`) sur une connexion qui lui est réservée. Un serveur
//! qui ne l'obtient pas ne devient pas actif ; un actif qui le perd (connexion
//! coupée, verrou repris ailleurs) s'arrête aussitôt. PostgreSQL libère le
//! verrou dès que la session se termine, arrêt brutal compris.

use std::time::Duration;

use anyhow::{Context, Result};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{ConnectOptions, Connection};
use tracing::{info, warn};

use super::Lease;
use super::active::same_hold;
use super::shared::Shared;

/// Clé du verrou, distincte de celles des verrous de transaction
/// (`0x646d_0001`, `0x646d_0002`).
pub const ACTIVE_LOCK: i64 = 0x646d_0003;

/// Délai de connexion et de requête : un serveur muet vaut un verrou perdu.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Verrou de l'actif, tenu tant que sa connexion vit.
pub struct PgLock {
    options: PgConnectOptions,
    conn: PgConnection,
}

/// Issue d'une vérification du verrou.
#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// Toujours tenu, sur la même connexion.
    Held,
    /// La connexion était perdue ; le verrou, resté libre, a été repris.
    Retaken,
    /// Perdu : un autre le tient, ou PostgreSQL ne répond plus.
    Lost(String),
}

impl PgLock {
    /// Tente de prendre le verrou sur une nouvelle connexion : `None` s'il est
    /// tenu par une autre session.
    pub async fn try_take(options: &PgConnectOptions) -> Result<Option<Self>> {
        let named = options.clone().application_name("dumbmonit-ha");
        let mut conn = tokio::time::timeout(TIMEOUT, named.connect())
            .await
            .context("PostgreSQL does not answer")?
            .context("connecting to PostgreSQL for the active lock")?;
        let query = sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock($1)")
            .bind(ACTIVE_LOCK)
            .fetch_one(&mut conn);
        let taken = tokio::time::timeout(TIMEOUT, query)
            .await
            .context("PostgreSQL does not answer")?
            .context("taking the active lock")?;
        if taken {
            Ok(Some(Self { options: options.clone(), conn }))
        } else {
            let _ = conn.close().await;
            Ok(None)
        }
    }

    /// Le verrou est-il toujours tenu par cette session ?
    async fn held(&mut self) -> Result<bool> {
        let query = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_locks
                 WHERE locktype = 'advisory' AND pid = pg_backend_pid() AND granted
                   AND objsubid = 1 AND ((classid::bigint << 32) | objid::bigint) = $1)",
        )
        .bind(ACTIVE_LOCK)
        .fetch_one(&mut self.conn);
        tokio::time::timeout(TIMEOUT, query)
            .await
            .context("PostgreSQL does not answer")?
            .context("checking the active lock")
    }

    /// Vérifie le verrou. Une connexion perdue est rouverte une fois : si le
    /// verrou est resté libre, il est repris ; sinon il est perdu.
    pub async fn check(&mut self) -> Check {
        let cause = match self.held().await {
            Ok(true) => return Check::Held,
            Ok(false) => return Check::Lost("this session no longer holds the lock".into()),
            Err(cause) => format!("{cause:#}"),
        };
        match Self::try_take(&self.options).await {
            Ok(Some(fresh)) => {
                *self = fresh;
                Check::Retaken
            }
            Ok(None) => Check::Lost(format!("{cause}; another server holds the lock now")),
            Err(again) => Check::Lost(format!("{cause}; {again:#}")),
        }
    }

    /// Rend le verrou (arrêt propre) : l'autre serveur peut le prendre
    /// sans attendre la fin du processus.
    pub async fn release(mut self) {
        let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(ACTIVE_LOCK)
            .execute(&mut self.conn)
            .await;
        let _ = self.conn.close().await;
    }
}

/// Attend le verrou de l'actif, en relisant le bail à chaque battement :
/// `None` si le bail est passé à un autre entre-temps. Tant qu'un autre
/// serveur tient le verrou (l'ancien actif, avant qu'il ne voie le bail
/// pris), ce serveur ne devient pas actif.
pub(super) async fn wait(
    options: &PgConnectOptions,
    beat: Duration,
    shared: &Shared,
    lease: &Lease,
) -> Option<PgLock> {
    let mut warned = false;
    loop {
        match PgLock::try_take(options).await {
            Ok(Some(lock)) => {
                if warned {
                    info!("high availability: PostgreSQL active lock taken");
                }
                return Some(lock);
            }
            Ok(None) if !warned => warn!(
                "high availability: another server still holds the PostgreSQL active lock, this \
                 server does not become active until it is released"
            ),
            Err(cause) if !warned => {
                let error = format!("{cause:#}");
                warn!(error, "high availability: cannot take the PostgreSQL active lock, retrying");
            }
            _ => {}
        }
        warned = true;
        tokio::time::sleep(beat).await;
        // Stockage partagé illisible : rien ne dit que le bail a changé, on
        // continue d'attendre sans devenir actif.
        if let Ok(current) = shared.read_lease().await
            && !current.is_some_and(|current| same_hold(&current, lease))
        {
            return None;
        }
    }
}
