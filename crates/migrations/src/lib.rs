//! Migrations du schéma, incorporées au binaire à la compilation.
//!
//! Crate à part : `sqlx::migrate!` relit et incorpore les deux arborescences, ce
//! qu'il n'y a pas lieu de refaire à chaque retouche du serveur. Les chemins des
//! macros sont relatifs au manifeste de cette crate (`crates/migrations`).

use sqlx::migrate::Migrator;

/// Historique SQLite, `sqlite/NNNN_nom.sql`.
pub static SQLITE: Migrator = sqlx::migrate!("./sqlite");

/// Migrations PostgreSQL : un schéma de référence au numéro de la dernière
/// migration SQLite de l'époque, puis chaque nouvelle migration écrite une
/// seconde fois, même numéro et même nom, dans `postgres/`.
pub static POSTGRES: Migrator = sqlx::migrate!("./postgres");
