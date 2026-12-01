//! Section `snmp_trap_users` du lot : utilisateurs SNMPv3 du récepteur de
//! traps (migration 0384), leurs mots de passe en clair dans le lot — lui-même
//! chiffré par la phrase de passe — et rechiffrés par la clé de l'instance
//! restaurée. Un utilisateur déjà présent sous le même nom est remplacé.

use anyhow::{Context, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::backup::import::SectionReport;
use crate::crypto::Cipher;
use crate::db::{self, Db};
use crate::logs::trap_users::{self, TrapUserInput};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleTrapUser {
    pub name: String,
    pub auth_protocol: String,
    pub auth_password: String,
    /// Protocole de chiffrement (`aes`, `aes256c`, `des`…) ; absent d'un lot
    /// d'avant 0560 : AES-128.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priv_protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priv_password: Option<String>,
}

pub async fn collect(pool: &Db, cipher: &Cipher) -> Result<Vec<BundleTrapUser>> {
    Ok(trap_users::secrets(pool, cipher)
        .await?
        .into_iter()
        .map(|user| BundleTrapUser {
            name: user.name,
            auth_protocol: user.auth_protocol,
            auth_password: user.auth_password,
            priv_protocol: Some(user.priv_protocol).filter(|_| user.priv_password.is_some()),
            priv_password: user.priv_password,
        })
        .collect())
}

pub(crate) async fn restore(
    tx: &mut db::Tx,
    cipher: &Cipher,
    users: &[BundleTrapUser],
) -> Result<SectionReport> {
    let mut report = SectionReport::new("snmp_trap_users");
    for user in users {
        let what = format!("SNMPv3 user \"{}\"", user.name);
        let input = TrapUserInput {
            name: user.name.clone(),
            auth_protocol: user.auth_protocol.clone(),
            auth_password: Some(user.auth_password.clone()),
            privacy: user.priv_password.is_some(),
            priv_protocol: user.priv_protocol.clone(),
            priv_password: user.priv_password.clone(),
        };
        let input = match input.validated(true) {
            Ok(input) => input,
            Err(why) => {
                report.skipped += 1;
                report.notes.push(format!("{what}: {why}"));
                continue;
            }
        };
        let auth = cipher.encrypt(input.auth_password.as_deref().unwrap_or_default().as_bytes())?;
        let privacy =
            input.priv_password.as_deref().map(|p| cipher.encrypt(p.as_bytes())).transpose()?;
        let protocol = match privacy {
            Some(_) => input.priv_protocol.clone().unwrap_or_else(|| "aes".to_string()),
            None => String::new(),
        };
        let known: Option<i64> = db::query_scalar("SELECT id FROM snmp_trap_users WHERE name = ?")
            .bind(&input.name)
            .fetch_optional(&mut **tx)
            .await
            .context("recherche de l'utilisateur SNMPv3")?;
        tx.savepoint().await?;
        let result = match known {
            Some(id) => {
                db::query(
                    "UPDATE snmp_trap_users
                 SET auth_protocol = ?, auth_enc = ?, priv_protocol = ?, priv_enc = ? WHERE id = ?",
                )
                .bind(&input.auth_protocol)
                .bind(auth)
                .bind(protocol)
                .bind(privacy)
                .bind(id)
                .execute(&mut **tx)
                .await
            }
            None => {
                db::query(
                    "INSERT INTO snmp_trap_users
                     (name, auth_protocol, auth_enc, priv_protocol, priv_enc, created_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&input.name)
                .bind(&input.auth_protocol)
                .bind(auth)
                .bind(protocol)
                .bind(privacy)
                .bind(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true))
                .execute(&mut **tx)
                .await
            }
        };
        match tx.settle(result).await? {
            Ok(_) if known.is_some() => report.updated += 1,
            Ok(_) => report.created += 1,
            Err(error) => report.refused(&what, &error.into()),
        }
    }
    Ok(report)
}
