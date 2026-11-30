//! `database.json` (moteur choisi dans l'interface, URL PostgreSQL chiffrée)
//! reste hors des sauvegardes : il dit où vit la base de *cette*
//! installation. Restauré sur une autre, il lui ferait ouvrir une base
//! étrangère, ou celle de l'instance d'origine par deux serveurs à la fois.
//!
//! Donc : le lot de configuration n'en porte rien, une restauration ne crée
//! ni ne modifie le fichier (le moteur reste celui de l'installation qui
//! restaure), et une sauvegarde locale ne copie que la base et le secret.

use std::time::Duration;

use dumbmonit_server::backup::local::{self, Settings};
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::db::switch::{self, Engine};

use crate::common;

const SECRET: &str = "secret-de-test-suffisamment-long";
const URL: &str = "postgres://dumbmonit:topsecret@db.example:5432/dumbmonit";

/// Une installation dont l'interface a choisi PostgreSQL ; rend la base, le
/// contenu exact de `database.json` et l'URL chiffrée.
async fn with_choice(dir: &tempfile::TempDir) -> (common::TestDb, Vec<u8>, String) {
    let pool = common::open_db(&dir.path().join(db::DATABASE_FILE)).await;
    let cipher = db::init_cipher(&pool, SECRET).await.expect("clé");
    let salt = switch::instance_salt(&pool).await.unwrap();
    let sealed = switch::seal(&cipher, URL).unwrap();
    switch::schedule(dir.path(), &salt, Engine::Postgres, Some(sealed.clone())).unwrap();
    let written = std::fs::read(switch::path(dir.path())).unwrap();
    (pool, written, sealed)
}

#[tokio::test]
async fn the_engine_choice_never_travels_with_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (pool, written, sealed) = with_choice(&dir).await;
    let cipher = db::init_cipher(&pool, SECRET).await.unwrap();

    let lot = collect(&pool, &cipher, ExportOptions::default()).await.expect("export");
    let text = serde_json::to_string(&lot).unwrap();
    for needle in ["topsecret", "db.example", sealed.as_str(), switch::FILE] {
        assert!(!text.contains(needle), "le lot porte {needle}");
    }

    // Restauré sur une autre installation : pas de choix de moteur créé.
    let other = tempfile::tempdir().unwrap();
    let target = common::open_db(&other.path().join(db::DATABASE_FILE)).await;
    let target_cipher = db::init_cipher(&target, SECRET).await.unwrap();
    restore(&target, &target_cipher, &lot, true).await.expect("restauration");
    assert!(!switch::path(other.path()).exists());
    assert_eq!(switch::load(other.path()).unwrap().engine, Engine::Sqlite);

    // Restauré sur place : le fichier reste tel quel, octet pour octet.
    restore(&pool, &cipher, &lot, true).await.expect("restauration sur place");
    assert_eq!(std::fs::read(switch::path(dir.path())).unwrap(), written);
}

#[tokio::test]
async fn a_local_backup_copies_only_the_database_and_the_secret() {
    if common::sqlite_only("les sauvegardes locales copient le fichier SQLite") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (pool, _, _) = with_choice(&dir).await;
    let secret = dir.path().join("secret.key");
    std::fs::write(&secret, SECRET).unwrap();
    let settings = Settings {
        enabled: true,
        directory: dir.path().join("backups"),
        interval: Duration::from_secs(86_400),
        keep: 3,
        database: dir.path().join(db::DATABASE_FILE),
        secret_file: Some(secret),
    };
    let record = local::run_once(&pool, &settings).await;
    assert!(record.ok, "{:?}", record.error);
    let names: Vec<String> = std::fs::read_dir(&settings.directory)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // Une copie de la base et une de la clé secrète, rien d'autre.
    assert!(names.iter().any(|name| local::is_backup_name(name)), "{names:?}");
    assert!(
        names.iter().all(|name| name.starts_with("dumbmonit-")
            && (name.ends_with(".db") || name.ends_with(".key"))),
        "{names:?}"
    );
    assert!(!names.iter().any(|name| name.contains("database")), "{names:?}");
}
