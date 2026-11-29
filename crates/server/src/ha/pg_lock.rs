//! Verrou de l'actif sur PostgreSQL.
//!
//! Avec PostgreSQL, les deux serveurs visent la même base : le bail du
//! répertoire partagé ne suffit plus à garantir un seul planificateur, une
//! promotion forcée laissant l'ancien actif tourner jusqu'à son battement
//! suivant. L'actif tient donc en plus un verrou consultatif de session
//! (`pg_try_advisory_lock`) sur une connexion qui lui est réservée. Un serveur
//! qui ne l'obtient pas ne devient pas actif ; un actif qui le perd (connexion
//! coupée, verrou repris ailleurs) s'arrête aussitôt.
//!
//! PostgreSQL libère le verrou quand la session se termine. Un arrêt du
//! processus ferme la connexion et la session avec, mais un hôte coupé net
//! (machine éteinte, réseau tombé) ne prévient personne : sans réglage, la
//! session orpheline survit jusqu'au keepalive TCP du système (deux heures
//! environ) et garde le verrou, le secours attendant tout ce temps. La
//! connexion du verrou règle donc, côté serveur, `idle_session_timeout` et
//! les keepalives TCP, dérivés du battement (voir [`session_settings`]) :
//! une session orpheline meurt en quelques battements.

use std::time::Duration;

use anyhow::{Context, Result, bail};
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

/// Nom des connexions du verrou dans `pg_stat_activity`.
const APPLICATION: &str = "dumbmonit-ha";

/// Verrou de l'actif, tenu tant que sa connexion vit.
pub struct PgLock {
    options: PgConnectOptions,
    beat: Duration,
    conn: PgConnection,
    session: Session,
}

/// Session PostgreSQL qui tient le verrou. Le pid seul peut être réattribué
/// à une autre session après la fin de celle-ci ; avec l'heure de début, il
/// n'en désigne qu'une.
#[derive(Debug, Clone, Copy)]
struct Session {
    pid: i32,
    started_us: i64,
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

/// Réglages de session de la connexion du verrou, dérivés du battement
/// (`beat`, 10 s en service), pour qu'une session orpheline ne garde pas le
/// verrou :
///
/// - `idle_session_timeout` à trois battements (30 s) : PostgreSQL termine
///   une session restée inactive (hors transaction) plus longtemps. L'actif
///   interroge la sienne à chaque battement ([`PgLock::check`]), jamais en
///   transaction : l'écart normal est d'un battement, deux de marge. S'il
///   était tout de même dépassé (processus figé), la session terminée rend
///   le verrou, que `check` reprend sur une nouvelle connexion (`Retaken`).
///   C'est le filet qui ne dépend ni du réseau ni du système de l'hôte, et
///   qui couvre aussi des données restées sans accusé de réception, cas où
///   les keepalives ne partent pas.
/// - keepalives TCP : premier sondage après un battement de silence, puis
///   un par demi-battement, trois sans réponse ferment la connexion (25 s en
///   service). Sans effet sur un socket Unix, où le premier réglage suffit.
///
/// Envoyés par `SET` après la connexion plutôt que dans le paramètre de
/// démarrage `options` : l'URL reste intacte (`sslmode`, `options` et autres
/// paramètres compris) et un pooler en mode session, qui refuse souvent
/// `options`, les transmet. PostgreSQL 15 au minimum : `idle_session_timeout`
/// existe depuis la 14. `AssertSqlSafe` : le texte ne contient que des
/// entiers calculés ici.
fn session_settings(beat: Duration) -> String {
    let idle_ms = (beat.as_millis() * 3).max(1);
    let probe = beat.as_secs().max(1);
    let interval = (beat.as_secs() / 2).max(1);
    format!(
        "SET idle_session_timeout = '{idle_ms}ms'; SET tcp_keepalives_idle = {probe}; \
         SET tcp_keepalives_interval = {interval}; SET tcp_keepalives_count = 3;"
    )
}

impl PgLock {
    /// Tente de prendre le verrou sur une nouvelle connexion : `None` s'il est
    /// tenu par une autre session. `beat` est le battement de l'actif, qui
    /// vérifie le verrou à ce rythme (voir [`session_settings`]).
    pub async fn try_take(options: &PgConnectOptions, beat: Duration) -> Result<Option<Self>> {
        Self::take(options, beat, None).await
    }

    /// Prend le verrou sur une nouvelle connexion, après avoir terminé
    /// `previous`, l'ancienne session de ce même actif, si elle vit encore.
    async fn take(
        options: &PgConnectOptions,
        beat: Duration,
        previous: Option<Session>,
    ) -> Result<Option<Self>> {
        let named = options.clone().application_name(APPLICATION);
        let mut conn = tokio::time::timeout(TIMEOUT, named.connect())
            .await
            .context("PostgreSQL does not answer")?
            .context("connecting to PostgreSQL for the active lock")?;
        // Réglages avant le verrou : jamais tenu par une session sans eux.
        tokio::time::timeout(
            TIMEOUT,
            sqlx::raw_sql(sqlx::AssertSqlSafe(session_settings(beat))).execute(&mut conn),
        )
        .await
        .context("PostgreSQL does not answer")?
        .context("setting up the active lock session")?;
        if let Some(previous) = previous {
            tokio::time::timeout(TIMEOUT, end_session(&mut conn, previous))
                .await
                .context("PostgreSQL does not answer")?
                .context("ending the previous session of the active lock")?;
        }
        let query = sqlx::query_as::<_, (bool, i32, i64)>(
            "SELECT pg_try_advisory_lock($1), pg_backend_pid(),
                    (SELECT (extract(epoch FROM backend_start) * 1000000)::bigint
                       FROM pg_stat_activity WHERE pid = pg_backend_pid())",
        )
        .bind(ACTIVE_LOCK)
        .fetch_one(&mut conn);
        let (taken, pid, started_us) = tokio::time::timeout(TIMEOUT, query)
            .await
            .context("PostgreSQL does not answer")?
            .context("taking the active lock")?;
        if taken {
            let session = Session { pid, started_us };
            Ok(Some(Self { options: options.clone(), beat, conn, session }))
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
        match self.held().await {
            Ok(true) => Check::Held,
            Ok(false) => Check::Lost("this session no longer holds the lock".into()),
            Err(cause) => self.reconnect(&format!("{cause:#}")).await,
        }
    }

    /// Reprend le verrou sur une nouvelle connexion, la vérification ayant
    /// échoué pour `cause`.
    ///
    /// Une requête en échec ou hors délai ne dit pas que la session est
    /// morte : PostgreSQL lent, réseau qui hoquette, elle peut vivre encore et
    /// tenir le verrou, et la nouvelle connexion le trouverait pris, par nous.
    /// Fermer l'ancienne connexion de notre côté ne suffit pas : la fin de
    /// connexion peut ne jamais arriver au serveur, ou après notre tentative.
    /// La nouvelle connexion termine donc d'abord l'ancienne session
    /// (`pg_terminate_backend`) et attend qu'elle ait disparu, verrou rendu.
    /// Elle n'est désignée que par son pid, son heure de début et le nom
    /// `dumbmonit-ha` : jamais la session d'un autre serveur, même si le pid a
    /// été réattribué.
    pub async fn reconnect(&mut self, cause: &str) -> Check {
        match Self::take(&self.options, self.beat, Some(self.session)).await {
            Ok(Some(fresh)) => {
                // L'ancienne connexion, déjà terminée côté serveur, se ferme ici.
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

/// Termine la session `previous` si elle vit encore, et attend sa fin : ses
/// verrous sont rendus avant qu'elle ne quitte `pg_stat_activity`.
async fn end_session(conn: &mut PgConnection, previous: Session) -> Result<()> {
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE pid = $1 AND application_name = $2
           AND (extract(epoch FROM backend_start) * 1000000)::bigint = $3",
    )
    .bind(previous.pid)
    .bind(APPLICATION)
    .bind(previous.started_us)
    .execute(&mut *conn)
    .await?;
    for _ in 0..50 {
        let alive = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                 WHERE pid = $1 AND application_name = $2
                   AND (extract(epoch FROM backend_start) * 1000000)::bigint = $3)",
        )
        .bind(previous.pid)
        .bind(APPLICATION)
        .bind(previous.started_us)
        .fetch_one(&mut *conn)
        .await?;
        if !alive {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("the previous session of the active lock does not end")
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
        match PgLock::try_take(options, beat).await {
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
