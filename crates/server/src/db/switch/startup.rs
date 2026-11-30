//! Au démarrage, avant d'ouvrir la base : bascule programmée, puis choix du
//! moteur.
//!
//! La bascule copie la base en service vers la cible avec les vérifications
//! de `dumbmonit db copy` (cible neuve, lignes et sommes de contrôle des clés,
//! une seule transaction, source intacte), puis retient la cible. Un échec
//! garde l'ancienne base et inscrit l'erreur dans le fichier, que l'interface
//! affiche. Avant de copier, l'essai est inscrit comme échoué : un arrêt
//! pendant la copie ne relance pas la même copie à chaque démarrage.

use std::path::Path;

use anyhow::{Context, Result};
use sqlx::postgres::PgConnectOptions;
use tracing::{error, info, warn};

use super::{
    DatabaseFile, Engine, LastSwitch, Pending, PendingState, URL_VAR, file_cipher, load,
    managed_by_env, save, unseal,
};
use crate::config::Config;
use crate::db::{Db, copy, postgres};

/// Message inscrit pendant la copie, et laissé si le serveur s'arrête avant
/// la fin.
const INTERRUPTED: &str =
    "the server stopped during the copy; the previous database is still in use";

/// Haute disponibilité : la base locale n'est la bonne que sur le serveur
/// actif, et la copie se fait serveur arrêté.
const HA_REFUSED: &str = "not available with high availability: copy the database with \
                          dumbmonit db copy on the active node instead";

/// Ce que le démarrage a fait d'une bascule programmée, pour le journal d'audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Switched { from: Engine, to: Engine, rows: u64 },
    Failed { to: Engine, error: String },
}

/// Fait la bascule programmée s'il y en a une, puis règle `config` sur le
/// moteur retenu par `database.json` (sauf si `DUMBMONIT_DATABASE_URL` est
/// posée, qui décide seule).
pub async fn prepare(config: &mut Config, secret: &str) -> Result<Option<Outcome>> {
    let dir = config.data_dir.clone();
    if managed_by_env() {
        return Ok(refuse_under_env(&dir));
    }
    let mut file = load(&dir).context(
        "fix /data/database.json, or remove it to start on the SQLite file (the switch made in \
         the web interface is then forgotten)",
    )?;
    let mut outcome = None;
    if let Some(pending) = file.pending.clone().filter(|p| p.state == PendingState::Scheduled) {
        outcome = Some(run(config, secret, &mut file, pending).await);
    }
    if file.engine == Engine::Postgres {
        let sealed = file.url.clone().context("database.json selects PostgreSQL without a URL")?;
        let url = unseal(&file_cipher(&file, secret)?, &sealed)?;
        config.database_url = Some(url);
        if crate::config::env_var("DUMBMONIT_DB_POOL").is_none() {
            config.db_pool_size = crate::db::DEFAULT_PG_POOL_SIZE;
        }
        info!("PostgreSQL database chosen in the web interface (database.json)");
    }
    Ok(outcome)
}

/// `DUMBMONIT_DATABASE_URL` posée : une bascule programmée n'a plus d'objet.
fn refuse_under_env(dir: &Path) -> Option<Outcome> {
    let mut file = match load(dir) {
        Ok(file) => file,
        Err(error) => {
            warn!(error = %format!("{error:#}"), "database.json ignored");
            return None;
        }
    };
    let pending = file.pending.as_mut().filter(|p| p.state == PendingState::Scheduled)?;
    let error = format!(
        "{URL_VAR} is set: the environment chooses the database, so the switch was not made"
    );
    pending.state = PendingState::Failed;
    pending.error = Some(error.clone());
    let to = pending.to;
    if let Err(problem) = save(dir, &file) {
        warn!(error = %format!("{problem:#}"), "cannot update database.json");
    }
    warn!("{error}");
    Some(Outcome::Failed { to, error })
}

/// Fait la bascule et inscrit son issue dans le fichier.
async fn run(config: &Config, secret: &str, file: &mut DatabaseFile, pending: Pending) -> Outcome {
    let from = file.engine;
    let to = pending.to;
    // Le choix n'est retenu qu'une fois inscrit : sinon le démarrage suivant
    // rouvrirait l'ancienne base, et les deux divergeraient.
    let copied = attempt(config, secret, file, &pending).await.and_then(|(rows, url)| {
        let mut switched = file.clone();
        switched.engine = to;
        switched.url = url;
        switched.pending = None;
        switched.last_switch = Some(LastSwitch { from, to, at: crate::db::now(), rows });
        match save(&config.data_dir, &switched) {
            Ok(()) => Ok((rows, switched)),
            Err(problem) => Err(format!("the copy succeeded but {problem:#}")),
        }
    });
    match copied {
        Ok((rows, switched)) => {
            *file = switched;
            info!(from = from.as_str(), to = to.as_str(), rows, "database switched");
            Outcome::Switched { from, to, rows }
        }
        Err(problem) => {
            file.pending = Some(Pending {
                state: PendingState::Failed,
                error: Some(problem.clone()),
                ..pending
            });
            if let Err(error) = save(&config.data_dir, file) {
                error!(error = %format!("{error:#}"), "cannot update database.json");
            }
            error!(error = %problem, "database switch failed, the previous database stays in use");
            Outcome::Failed { to, error: problem }
        }
    }
}

/// La copie elle-même ; rend le nombre de lignes et l'URL chiffrée à retenir.
async fn attempt(
    config: &Config,
    secret: &str,
    file: &DatabaseFile,
    pending: &Pending,
) -> Result<(u64, Option<String>), String> {
    if config.demo {
        return Err("not available in the public demo".into());
    }
    if !matches!(crate::ha::HaConfig::from_env(), Ok(None)) {
        return Err(HA_REFUSED.into());
    }
    if pending.to == file.engine {
        return Err(format!("the server already uses {}", pending.to.as_str()));
    }
    let cipher = file_cipher(file, secret).map_err(|e| format!("{e:#}"))?;
    let mut marked = file.clone();
    marked.pending = Some(Pending {
        state: PendingState::Failed,
        error: Some(INTERRUPTED.into()),
        ..pending.clone()
    });
    save(&config.data_dir, &marked).map_err(|e| format!("{e:#}"))?;

    let sealed = match pending.to {
        Engine::Postgres => pending.url.clone().ok_or("no PostgreSQL URL was recorded")?,
        Engine::Sqlite => file.url.clone().ok_or("database.json holds no PostgreSQL URL")?,
    };
    let url = unseal(&cipher, &sealed).map_err(|e| format!("{e:#}"))?;
    let hide = |error: anyhow::Error| copy::redact(&format!("{error:#}"), &url);
    let options = postgres::connect_options(&url).map_err(hide)?;
    let path = config.database_path();
    match pending.to {
        Engine::Postgres => {
            info!(database = %postgres::describe(&options), "switching to PostgreSQL: copying");
            let report = copy::copy(&path, options, copy::DEFAULT_BATCH).await.map_err(hide)?;
            info!("copy report\n{report}");
            Ok((report.rows(), Some(sealed)))
        }
        Engine::Sqlite => {
            info!(database = %postgres::describe(&options), "switching to SQLite: copying");
            let report = to_sqlite(&path, options).await.map_err(hide)?;
            info!("copy report\n{report}");
            Ok((report.rows(), None))
        }
    }
}

/// Copie vers un fichier neuf à côté, puis le met à la place de l'ancien,
/// gardé sous un autre nom (il date d'avant PostgreSQL : jamais supprimé).
async fn to_sqlite(path: &Path, options: PgConnectOptions) -> Result<copy::Report> {
    let fresh = path.with_extension("db.switching");
    for file in copy::sqlite_files(&fresh) {
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(format!("removing {}", file.display())),
        }
    }
    let report = copy::copy_to_sqlite(options, &fresh, copy::DEFAULT_BATCH).await?;
    if path.exists() {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let aside = path.with_extension(format!("db.before-switch-{stamp}"));
        for (old, kept) in copy::sqlite_files(path).iter().zip(copy::sqlite_files(&aside).iter()) {
            if old.exists() {
                std::fs::rename(old, kept)
                    .with_context(|| format!("moving {} aside", old.display()))?;
            }
        }
        info!(kept = %aside.display(), "previous SQLite file kept");
    }
    let moved = std::fs::rename(&fresh, path);
    moved.with_context(|| format!("moving the copy to {}", path.display()))?;
    Ok(report)
}

/// Inscrit l'issue d'une bascule au journal d'audit, une fois la base ouverte.
pub async fn record_outcome(pool: &Db, outcome: &Outcome) {
    let (action, subject) = match outcome {
        Outcome::Switched { from, to, rows } => {
            ("database.switched", format!("{} → {}, {rows} rows", from.as_str(), to.as_str()))
        }
        Outcome::Failed { to, error } => {
            ("database.switch_failed", format!("to {}: {error}", to.as_str()))
        }
    };
    crate::auth::audit::record(pool, None, action, Some(&subject), None).await;
}
