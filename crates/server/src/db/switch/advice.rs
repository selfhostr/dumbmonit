//! Faut-il conseiller PostgreSQL ? SQLite reste le bon choix de la plupart
//! des installations ; le conseil ne vient qu'avec une raison mesurée, dite
//! par un code stable que l'interface traduit.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use super::Engine;

/// Taille du fichier SQLite (journal WAL compris) au-delà de laquelle
/// PostgreSQL est conseillé : 2 Gio.
pub const SQLITE_SIZE_THRESHOLD: u64 = 2 * 1024 * 1024 * 1024;

/// Nombre de moniteurs au-delà duquel PostgreSQL est conseillé.
pub const MONITORS_THRESHOLD: u64 = 500;

/// Attentes de verrou SQLite abandonnées (`SQLITE_BUSY`, `database is
/// locked`, après le délai d'attente de cinq secondes) depuis le démarrage, à
/// partir desquelles PostgreSQL est conseillé.
pub const LOCK_WAITS_THRESHOLD: u64 = 50;

/// Fichier SQLite plus gros que [`SQLITE_SIZE_THRESHOLD`].
pub const REASON_DATABASE_SIZE: &str = "database_size";
/// Plus de [`MONITORS_THRESHOLD`] moniteurs.
pub const REASON_MONITOR_COUNT: &str = "monitor_count";
/// Au moins [`LOCK_WAITS_THRESHOLD`] attentes de verrou abandonnées.
pub const REASON_LOCK_CONTENTION: &str = "lock_contention";
/// Haute disponibilité configurée : avec PostgreSQL, plus de réplique du
/// fichier, les deux serveurs visent la même base.
pub const REASON_HIGH_AVAILABILITY: &str = "high_availability";

static LOCK_WAITS: AtomicU64 = AtomicU64::new(0);

/// Compte `error` s'il dit qu'un verrou SQLite n'a pas pu être pris.
pub fn note_error(error: &sqlx::Error) {
    if is_lock_wait(error) {
        LOCK_WAITS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Attentes de verrou abandonnées depuis le démarrage.
pub fn lock_waits() -> u64 {
    LOCK_WAITS.load(Ordering::Relaxed)
}

/// `SQLITE_BUSY` et `SQLITE_LOCKED` : le texte de SQLite plutôt que le code,
/// que les deux moteurs ne rendent pas sous la même forme.
fn is_lock_wait(error: &sqlx::Error) -> bool {
    let Some(database) = error.as_database_error() else { return false };
    let message = database.message();
    ["database is locked", "database table is locked", "database schema is locked"]
        .iter()
        .any(|needle| message.contains(needle))
}

/// Ce qui est mesuré.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub engine: Engine,
    pub sqlite_size_bytes: Option<u64>,
    pub monitors: u64,
    pub lock_waits: u64,
    pub high_availability: bool,
}

/// Le conseil, tel que l'API le rend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    pub suggest_postgres: bool,
    pub reasons: Vec<&'static str>,
}

/// Conseille PostgreSQL à une installation SQLite qui a au moins une raison
/// mesurée de passer ; jamais à une installation déjà sur PostgreSQL.
pub fn recommend(inputs: &Inputs) -> Recommendation {
    let mut reasons = Vec::new();
    if inputs.engine == Engine::Sqlite {
        if inputs.sqlite_size_bytes.is_some_and(|size| size > SQLITE_SIZE_THRESHOLD) {
            reasons.push(REASON_DATABASE_SIZE);
        }
        if inputs.monitors > MONITORS_THRESHOLD {
            reasons.push(REASON_MONITOR_COUNT);
        }
        if inputs.lock_waits >= LOCK_WAITS_THRESHOLD {
            reasons.push(REASON_LOCK_CONTENTION);
        }
        if inputs.high_availability {
            reasons.push(REASON_HIGH_AVAILABILITY);
        }
    }
    Recommendation { suggest_postgres: !reasons.is_empty(), reasons }
}

/// Taille du fichier SQLite et de son journal WAL ; `None` sans fichier.
pub fn sqlite_size(path: &Path) -> Option<u64> {
    let main = std::fs::metadata(path).ok()?.len();
    let wal = super::super::copy::sqlite_files(path)[1].clone();
    Some(main + std::fs::metadata(wal).map(|meta| meta.len()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_is_advised_only_for_a_measured_reason() {
        let quiet = Inputs { sqlite_size_bytes: Some(10 << 20), monitors: 40, ..Inputs::default() };
        assert_eq!(recommend(&quiet), Recommendation { suggest_postgres: false, reasons: vec![] });

        let busy = Inputs {
            sqlite_size_bytes: Some(SQLITE_SIZE_THRESHOLD + 1),
            monitors: MONITORS_THRESHOLD + 1,
            lock_waits: LOCK_WAITS_THRESHOLD,
            high_availability: true,
            ..Inputs::default()
        };
        let advice = recommend(&busy);
        assert!(advice.suggest_postgres);
        assert_eq!(
            advice.reasons,
            [
                REASON_DATABASE_SIZE,
                REASON_MONITOR_COUNT,
                REASON_LOCK_CONTENTION,
                REASON_HIGH_AVAILABILITY,
            ]
        );

        let on_postgres = Inputs { engine: Engine::Postgres, ..busy };
        assert!(!recommend(&on_postgres).suggest_postgres, "déjà sur PostgreSQL");
        let at_limit = Inputs { monitors: MONITORS_THRESHOLD, ..Inputs::default() };
        assert!(!recommend(&at_limit).suggest_postgres, "500 moniteurs : pas encore");
    }

    #[test]
    fn only_lock_errors_are_counted() {
        let before = lock_waits();
        note_error(&sqlx::Error::RowNotFound);
        note_error(&sqlx::Error::PoolTimedOut);
        assert_eq!(lock_waits(), before);
    }

    #[test]
    fn the_size_counts_the_write_ahead_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dumbmonit.db");
        assert_eq!(sqlite_size(&path), None);
        std::fs::write(&path, [0u8; 100]).unwrap();
        std::fs::write(dir.path().join("dumbmonit.db-wal"), [0u8; 20]).unwrap();
        assert_eq!(sqlite_size(&path), Some(120));
    }
}
