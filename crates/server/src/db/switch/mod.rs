//! Moteur de base choisi depuis l'interface : `/data/database.json`.
//!
//! `DUMBMONIT_DATABASE_URL` garde la priorité : posée, elle décide seule et
//! l'interface ne propose aucune bascule. Sinon, ce fichier dit quel moteur
//! ouvrir au démarrage (SQLite sans fichier) et garde la bascule demandée
//! depuis l'interface, faite au démarrage suivant ([`prepare`]) par
//! `dumbmonit db copy` et ses vérifications.
//!
//! L'URL PostgreSQL y est chiffrée (AES-256-GCM, clé dérivée du secret
//! d'instance et du sel de la table `instance`, recopié ici puisque la base
//! n'est pas encore ouverte quand il faut lire le fichier). L'API ne la rend
//! jamais.
//!
//! Sauvegardes : ce fichier n'entre ni dans le lot de configuration ni dans
//! les sauvegardes locales, et une restauration n'y touche pas. Il dit où vit
//! la base de *cette* installation, avec un identifiant chiffré pour elle :
//! restauré ailleurs, il ferait ouvrir une base étrangère, ou celle de
//! l'instance d'origine par deux serveurs à la fois. Le moteur reste donc
//! celui de l'installation qui restaure (`tests/it/database_switch_backup.rs`).

pub mod advice;
mod startup;

pub use startup::{Outcome, prepare, record_outcome};

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::Db;
use crate::crypto::Cipher;

/// Nom du fichier, dans le répertoire de données.
pub const FILE: &str = "database.json";

/// Variable qui, posée, choisit la base à la place de ce fichier.
pub const URL_VAR: &str = "DUMBMONIT_DATABASE_URL";

/// Sérialise les lectures-écritures du fichier dans ce processus.
static LOCK: Mutex<()> = Mutex::new(());

/// Moteur de base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Sqlite,
    Postgres,
}

impl Engine {
    /// Moteur d'une base ouverte.
    pub fn of(pool: &Db) -> Self {
        if pool.dialect().is_postgres() { Self::Postgres } else { Self::Sqlite }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres",
        }
    }
}

/// État d'une bascule demandée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingState {
    /// Faite au prochain démarrage.
    Scheduled,
    /// Essayée sans succès : l'ancienne base est toujours en service.
    Failed,
}

/// Bascule demandée depuis l'interface.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub to: Engine,
    /// URL de la cible PostgreSQL, chiffrée (hexadécimal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub state: PendingState,
    #[serde(default)]
    pub error: Option<String>,
    pub requested_at: String,
}

/// Dernière bascule réussie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastSwitch {
    pub from: Engine,
    pub to: Engine,
    pub at: String,
    pub rows: u64,
}

/// Contenu de `database.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DatabaseFile {
    /// Moteur à ouvrir au démarrage.
    #[serde(default)]
    pub engine: Engine,
    /// Sel de la clé de chiffrement (celui de la table `instance`), en hexadécimal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
    /// URL de la base PostgreSQL en service, chiffrée (hexadécimal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub pending: Option<Pending>,
    #[serde(default)]
    pub last_switch: Option<LastSwitch>,
}

/// Chemin du fichier.
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// Vrai quand `DUMBMONIT_DATABASE_URL` choisit la base.
pub fn managed_by_env() -> bool {
    crate::config::env_var(URL_VAR).is_some_and(|url| !url.trim().is_empty())
}

/// Lit le fichier ; absent, rend le choix par défaut (SQLite).
pub fn load(data_dir: &Path) -> Result<DatabaseFile> {
    let path = path(data_dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DatabaseFile::default());
        }
        Err(error) => return Err(error).context(format!("reading {}", path.display())),
    };
    serde_json::from_slice(&bytes).with_context(|| format!("unreadable {}", path.display()))
}

/// Écrit le fichier d'un coup (fichier temporaire puis renommage), lisible
/// par le seul serveur.
pub fn save(data_dir: &Path, file: &DatabaseFile) -> Result<()> {
    use std::io::Write;
    let path = path(data_dir);
    let temporary = data_dir.join(format!("{FILE}.tmp"));
    let bytes = serde_json::to_vec_pretty(file)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out =
        options.open(&temporary).with_context(|| format!("writing {}", temporary.display()))?;
    out.write_all(&bytes)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&temporary, &path).with_context(|| format!("writing {}", path.display()))
}

/// Lit, modifie et réécrit le fichier sous le verrou.
fn update<T>(data_dir: &Path, change: impl FnOnce(&mut DatabaseFile) -> Result<T>) -> Result<T> {
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir)?;
    let out = change(&mut file)?;
    save(data_dir, &file)?;
    Ok(out)
}

/// Chiffre une URL pour le fichier.
pub fn seal(cipher: &Cipher, url: &str) -> Result<String> {
    Ok(hex::encode(cipher.encrypt(url.as_bytes())?))
}

/// Déchiffre une URL du fichier.
pub fn unseal(cipher: &Cipher, sealed: &str) -> Result<String> {
    let bytes = hex::decode(sealed).context("malformed encrypted URL in database.json")?;
    let plain = cipher.decrypt(&bytes).context(
        "cannot decrypt the PostgreSQL URL of database.json: the instance secret is not the one \
         it was written with",
    )?;
    String::from_utf8(plain).context("the PostgreSQL URL of database.json is not text")
}

/// Chiffreur du fichier, tiré du secret d'instance (au démarrage, avant que
/// la base ne soit ouverte).
pub fn file_cipher(file: &DatabaseFile, secret: &str) -> Result<Cipher> {
    let salt = file.salt.as_deref().context("database.json has no key salt")?;
    let salt = hex::decode(salt).context("malformed key salt in database.json")?;
    Cipher::derive(secret, &salt)
}

/// Sel de la clé d'instance, le même dans toute copie de la base.
pub async fn instance_salt(pool: &Db) -> Result<Vec<u8>> {
    let row = super::query("SELECT salt FROM instance WHERE id = 1")
        .fetch_one(pool)
        .await
        .context("reading the instance salt")?;
    let salt: Vec<u8> = row.try_get("salt")?;
    Ok(salt)
}

/// Programme une bascule vers `to` ; `sealed_url` est l'URL PostgreSQL
/// chiffrée avec la clé d'instance (de sel `salt`).
pub fn schedule(
    data_dir: &Path,
    salt: &[u8],
    to: Engine,
    sealed_url: Option<String>,
) -> Result<()> {
    update(data_dir, |file| {
        let salt = hex::encode(salt);
        if file.url.is_some() && file.salt.as_ref().is_some_and(|known| *known != salt) {
            bail!(
                "database.json was written for another instance (different key salt): remove it \
                 and restart"
            );
        }
        file.salt = Some(salt);
        file.pending = Some(Pending {
            to,
            url: sealed_url,
            state: PendingState::Scheduled,
            error: None,
            requested_at: super::now(),
        });
        Ok(())
    })
}

/// Annule la bascule demandée (programmée ou en échec) ; vrai s'il y en avait une.
pub fn cancel(data_dir: &Path) -> Result<bool> {
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load(data_dir)?;
    if file.pending.take().is_none() {
        return Ok(false);
    }
    save(data_dir, &file)?;
    Ok(true)
}

/// URL PostgreSQL retenue par le fichier, pour `db copy --to sqlite:` sans
/// `--from` ; `None` quand le fichier ne choisit pas PostgreSQL.
pub fn persisted_url(data_dir: &Path) -> Result<Option<String>> {
    let file = load(data_dir)?;
    let (Engine::Postgres, Some(sealed)) = (file.engine, file.url.as_deref()) else {
        return Ok(None);
    };
    let secret = read_secret(data_dir)?;
    let cipher = file_cipher(&file, &secret)?;
    unseal(&cipher, sealed).map(Some)
}

/// Secret d'instance : `DUMBMONIT_SECRET`, sinon `secret.key`.
fn read_secret(data_dir: &Path) -> Result<String> {
    let from_env = crate::config::env_var("DUMBMONIT_SECRET")
        .map(|secret| secret.trim().to_string())
        .filter(|secret| !secret.is_empty());
    if let Some(secret) = from_env {
        return Ok(secret);
    }
    let path = data_dir.join("secret.key");
    let secret =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(secret.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "secret-de-test-suffisamment-long";

    #[test]
    fn the_file_round_trips_and_the_url_stays_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()).unwrap().engine, Engine::Sqlite, "sans fichier : SQLite");
        let salt = b"sel-de-test-1234".to_vec();
        let cipher = Cipher::derive(SECRET, &salt).unwrap();
        let url = "postgres://dumbmonit:pw-secret@db:5432/dm";
        schedule(dir.path(), &salt, Engine::Postgres, Some(seal(&cipher, url).unwrap())).unwrap();
        let raw = std::fs::read_to_string(path(dir.path())).unwrap();
        assert!(!raw.contains("pw-secret") && !raw.contains("db:5432"), "{raw}");
        let file = load(dir.path()).unwrap();
        let pending = file.pending.clone().unwrap();
        assert_eq!((pending.to, pending.state), (Engine::Postgres, PendingState::Scheduled));
        let cipher = file_cipher(&file, SECRET).unwrap();
        assert_eq!(unseal(&cipher, pending.url.as_deref().unwrap()).unwrap(), url);
        let other = file_cipher(&file, "un-autre-secret-assez-long").unwrap();
        assert!(unseal(&other, pending.url.as_deref().unwrap()).is_err());
        assert!(cancel(dir.path()).unwrap());
        assert!(!cancel(dir.path()).unwrap());
        assert!(load(dir.path()).unwrap().pending.is_none());
    }

    #[test]
    fn an_unreadable_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), b"{ pas du json").unwrap();
        assert!(load(dir.path()).is_err());
    }
}
