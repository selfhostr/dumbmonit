//! Utilisateurs SNMPv3 du récepteur de traps (migration 0384).
//!
//! Déclarés par un administrateur : un nom, un protocole d'authentification
//! (SHA ou SHA-2) et son mot de passe, et facultativement un protocole de
//! chiffrement (AES-128, AES-192, AES-256, DES ; migration 0560) et son mot de
//! passe. Les mots de passe sont chiffrés par la clé d'instance, jamais
//! renvoyés ; à chaque modification, l'ensemble est relu et remis à la boucle
//! de réception sous forme de clés ([`super::usm::set_users`]).
//!
//! L'identifiant de moteur du récepteur, sur lequel les « inform » SNMPv3 se
//! localisent, est tiré ici de la clé d'instance ([`engine_id`]).

use anyhow::{Context, Result};
use chrono::{SecondsFormat, Utc};
use serde::Serialize;

use super::usm::{self, AuthProtocol, MIN_PASSWORD_LEN, PrivProtocol, UsmUser};
use crate::crypto::Cipher;
use crate::db::{self, Db};

/// Utilisateurs au plus.
pub const MAX_USERS: usize = 100;
/// Longueur maximale d'un nom d'utilisateur (RFC 3414 : 32 octets).
pub const MAX_NAME_LEN: usize = 32;
/// Longueur maximale d'un mot de passe.
pub const MAX_PASSWORD_LEN: usize = 256;

/// Un utilisateur tel que l'API le montre : jamais ses mots de passe.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TrapUserView {
    pub id: i64,
    pub name: String,
    /// `sha`, `sha224`, `sha256`, `sha384` ou `sha512`.
    pub auth_protocol: String,
    /// `aes` (AES-128), `aes192`, `aes192c`, `aes256`, `aes256c` (`c` :
    /// extension de clé de Reeder, celle de Cisco), `des`, ou vide :
    /// authentification seule (authNoPriv).
    pub priv_protocol: String,
    pub created_at: String,
}

/// Ce qu'un formulaire envoie. À la mise à jour, un mot de passe absent garde
/// celui enregistré ; `privacy: false` retire le chiffrement.
#[derive(Debug, Clone, Default)]
pub struct TrapUserInput {
    pub name: String,
    pub auth_protocol: String,
    pub auth_password: Option<String>,
    pub privacy: bool,
    /// Protocole de chiffrement ; absent : AES-128. Normalisé par
    /// [`TrapUserInput::validated`] (`aes`, `aes256c`…), vidé sans chiffrement.
    pub priv_protocol: Option<String>,
    pub priv_password: Option<String>,
}

impl TrapUserInput {
    /// Vérifie la saisie ; `creating` exige les mots de passe.
    pub fn validated(mut self, creating: bool) -> Result<Self, String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() || self.name.len() > MAX_NAME_LEN {
            return Err(format!("The user name must be 1 to {MAX_NAME_LEN} bytes."));
        }
        if self.name.chars().any(char::is_control) {
            return Err("The user name cannot hold control characters.".into());
        }
        let protocol = AuthProtocol::parse(&self.auth_protocol).ok_or_else(|| {
            format!(
                "\"{}\" is not an authentication protocol: use sha, sha224, sha256, sha384 \
                 or sha512.",
                self.auth_protocol
            )
        })?;
        self.auth_protocol = protocol.as_str().to_string();
        for (password, what) in
            [(&self.auth_password, "authentication"), (&self.priv_password, "privacy")]
        {
            if let Some(password) = password
                && (password.len() < MIN_PASSWORD_LEN || password.len() > MAX_PASSWORD_LEN)
            {
                return Err(format!(
                    "The {what} password must be {MIN_PASSWORD_LEN} to {MAX_PASSWORD_LEN} \
                     characters (RFC 3414)."
                ));
            }
        }
        if creating && self.auth_password.is_none() {
            return Err("A new user needs an authentication password.".into());
        }
        if !self.privacy {
            self.priv_password = None;
            self.priv_protocol = None;
            return Ok(self);
        }
        let raw = self.priv_protocol.as_deref().map(str::trim).filter(|raw| !raw.is_empty());
        let privacy = match raw {
            None => PrivProtocol::Aes128,
            Some(raw) => PrivProtocol::parse(raw).ok_or_else(|| {
                format!(
                    "\"{raw}\" is not a privacy protocol: use aes, aes192, aes192c, aes256, \
                     aes256c or des."
                )
            })?,
        };
        self.priv_protocol = Some(privacy.as_str().to_string());
        Ok(self)
    }
}

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn view(row: &db::Row) -> Result<TrapUserView> {
    Ok(TrapUserView {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        auth_protocol: row.try_get("auth_protocol")?,
        priv_protocol: row.try_get("priv_protocol")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn list(pool: &Db) -> Result<Vec<TrapUserView>> {
    let rows = db::query(
        "SELECT id, name, auth_protocol, priv_protocol, created_at
         FROM snmp_trap_users ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des utilisateurs SNMPv3")?;
    rows.iter().map(view).collect()
}

/// Un utilisateur avec ses mots de passe déchiffrés, pour le serveur seul.
#[derive(Clone)]
pub struct TrapUserSecret {
    pub name: String,
    pub auth_protocol: String,
    pub auth_password: String,
    /// Protocole de chiffrement (`aes`, `aes256c`…), vide sans chiffrement.
    pub priv_protocol: String,
    pub priv_password: Option<String>,
}

/// Tous les utilisateurs, mots de passe en clair : pour la réception et la
/// sauvegarde seulement.
pub async fn secrets(pool: &Db, cipher: &Cipher) -> Result<Vec<TrapUserSecret>> {
    let rows = db::query(
        "SELECT name, auth_protocol, auth_enc, priv_protocol, priv_enc
         FROM snmp_trap_users ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des utilisateurs SNMPv3")?;
    let open = |bytes: &[u8]| -> Result<String> {
        String::from_utf8(cipher.decrypt(bytes)?).context("mot de passe illisible")
    };
    rows.iter()
        .map(|row| {
            let auth: Vec<u8> = row.try_get("auth_enc")?;
            let privacy: String = row.try_get("priv_protocol")?;
            let priv_enc: Option<Vec<u8>> = row.try_get("priv_enc")?;
            let priv_password = match (privacy.as_str(), priv_enc) {
                ("", _) | (_, None) => None,
                (_, Some(bytes)) => Some(open(&bytes)?),
            };
            Ok(TrapUserSecret {
                name: row.try_get("name")?,
                auth_protocol: row.try_get("auth_protocol")?,
                auth_password: open(&auth)?,
                priv_protocol: if priv_password.is_some() { privacy } else { String::new() },
                priv_password,
            })
        })
        .collect()
}

pub async fn count(pool: &Db) -> Result<usize> {
    let count: i64 = db::query_scalar("SELECT COUNT(*) FROM snmp_trap_users")
        .fetch_one(pool)
        .await
        .context("comptage des utilisateurs SNMPv3")?;
    Ok(usize::try_from(count).unwrap_or_default())
}

pub async fn name_taken(pool: &Db, name: &str, except: Option<i64>) -> Result<bool> {
    let found: Option<i64> = db::query_scalar("SELECT id FROM snmp_trap_users WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await
        .context("recherche d'un utilisateur SNMPv3")?;
    Ok(found.is_some_and(|id| Some(id) != except))
}

/// Crée un utilisateur déjà validé.
pub async fn create(pool: &Db, cipher: &Cipher, input: &TrapUserInput) -> Result<i64> {
    let auth = input.auth_password.as_deref().unwrap_or_default();
    let privacy = input.priv_password.as_deref();
    let id: i64 = db::query_scalar(
        "INSERT INTO snmp_trap_users
             (name, auth_protocol, auth_enc, priv_protocol, priv_enc, created_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.name)
    .bind(&input.auth_protocol)
    .bind(cipher.encrypt(auth.as_bytes())?)
    .bind(match privacy {
        Some(_) => input.priv_protocol.as_deref().unwrap_or(PrivProtocol::Aes128.as_str()),
        None => "",
    })
    .bind(privacy.map(|password| cipher.encrypt(password.as_bytes())).transpose()?)
    .bind(now_text())
    .fetch_one(pool)
    .await
    .context("création de l'utilisateur SNMPv3")?;
    Ok(id)
}

/// Met à jour un utilisateur déjà validé ; `false` s'il n'existe pas. Un mot
/// de passe absent garde celui enregistré, même sous un autre protocole de
/// chiffrement (la clé se tire du même mot de passe). Demander le chiffrement
/// sans mot de passe ni chiffrement déjà en place est refusé par l'appelant.
pub async fn update(pool: &Db, cipher: &Cipher, id: i64, input: &TrapUserInput) -> Result<bool> {
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    let updated = db::query("UPDATE snmp_trap_users SET name = ?, auth_protocol = ? WHERE id = ?")
        .bind(&input.name)
        .bind(&input.auth_protocol)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("mise à jour de l'utilisateur SNMPv3")?
        .rows_affected();
    if updated == 0 {
        return Ok(false);
    }
    if let Some(password) = &input.auth_password {
        db::query("UPDATE snmp_trap_users SET auth_enc = ? WHERE id = ?")
            .bind(cipher.encrypt(password.as_bytes())?)
            .bind(id)
            .execute(&mut *tx)
            .await
            .context("mot de passe d'authentification")?;
    }
    let protocol = input.priv_protocol.as_deref().unwrap_or(PrivProtocol::Aes128.as_str());
    match (&input.priv_password, input.privacy) {
        (Some(password), _) => {
            db::query("UPDATE snmp_trap_users SET priv_protocol = ?, priv_enc = ? WHERE id = ?")
                .bind(protocol)
                .bind(cipher.encrypt(password.as_bytes())?)
                .bind(id)
                .execute(&mut *tx)
                .await
                .context("mot de passe de chiffrement")?;
        }
        (None, false) => {
            db::query(
                "UPDATE snmp_trap_users SET priv_protocol = '', priv_enc = NULL WHERE id = ?",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .context("retrait du chiffrement")?;
        }
        (None, true) => {
            // Le mot de passe en place, sous le protocole choisi.
            db::query(
                "UPDATE snmp_trap_users SET priv_protocol = ?
                 WHERE id = ? AND priv_protocol <> '' AND priv_enc IS NOT NULL",
            )
            .bind(protocol)
            .bind(id)
            .execute(&mut *tx)
            .await
            .context("protocole de chiffrement")?;
        }
    }
    tx.commit().await.context("validation de l'utilisateur SNMPv3")?;
    Ok(true)
}

/// Le chiffrement est-il déjà en place pour cet utilisateur ?
pub async fn has_privacy(pool: &Db, id: i64) -> Result<bool> {
    let privacy: Option<String> =
        db::query_scalar("SELECT priv_protocol FROM snmp_trap_users WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("lecture d'un utilisateur SNMPv3")?;
    Ok(privacy.is_some_and(|privacy| !privacy.is_empty()))
}

/// Efface un utilisateur ; renvoie son nom s'il existait.
pub async fn delete(pool: &Db, id: i64) -> Result<Option<String>> {
    let name: Option<String> =
        db::query_scalar("DELETE FROM snmp_trap_users WHERE id = ? RETURNING name")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("suppression de l'utilisateur SNMPv3")?;
    Ok(name)
}

/// Relit les utilisateurs et les remet à la boucle de réception. Une base
/// illisible laisse l'ensemble précédent en place.
pub async fn reload(pool: &Db, cipher: &Cipher) {
    let loaded = match secrets(pool, cipher).await {
        Ok(loaded) => loaded,
        Err(error) => {
            tracing::warn!(?error, "SNMPv3 trap users unreadable");
            return;
        }
    };
    // Un mégaoctet haché par mot de passe : hors de la boucle asynchrone.
    let users = tokio::task::spawn_blocking(move || {
        loaded
            .iter()
            .filter_map(|user| {
                let protocol = AuthProtocol::parse(&user.auth_protocol)?;
                let privacy = match user.priv_password.as_deref() {
                    None => None,
                    // Un protocole illisible écarte l'utilisateur plutôt que
                    // d'accepter ses traps sous un autre chiffrement.
                    Some(password) => Some((PrivProtocol::parse(&user.priv_protocol)?, password)),
                };
                Some(UsmUser::new(&user.name, protocol, &user.auth_password, privacy))
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    usm::set_users(users);
}

/// Variable d'environnement qui impose l'identifiant de moteur du récepteur
/// (hexadécimal, 5 à 32 octets).
pub const ENGINE_ID_ENV: &str = "DUMBMONIT_TRAPS_ENGINE_ID";

/// Identifiant de moteur SNMP du récepteur, sur lequel les « inform » v3 se
/// localisent : celui de [`ENGINE_ID_ENV`] s'il est valable, sinon tiré de la
/// clé d'instance — stable d'un démarrage à l'autre, propre à l'instance.
pub fn engine_id(cipher: &Cipher) -> Vec<u8> {
    if let Ok(raw) = std::env::var(ENGINE_ID_ENV)
        && !raw.trim().is_empty()
    {
        match usm::parse_engine_id(&raw) {
            Some(id) => return id,
            None => tracing::warn!(
                "{ENGINE_ID_ENV} is not a valid SNMP engine ID (5 to 32 bytes in hex): ignored"
            ),
        }
    }
    usm::engine_id_from_seed(&cipher.subkey(b"dumbmonit snmp engine id"))
}

/// Charge les utilisateurs au démarrage, et fixe l'identifiant de moteur du
/// récepteur.
pub fn spawn_load(state: crate::state::AppState) {
    usm::set_local_engine_id(engine_id(&state.cipher));
    tokio::spawn(async move {
        reload(&state.pool, &state.cipher).await;
    });
}
