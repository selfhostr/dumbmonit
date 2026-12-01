//! Variables globales réutilisables : `{$SNMP_COMMUNITY}`, `{$SITE}`…
//!
//! Écrites telles quelles dans les réglages d'un moniteur ou d'un paquet
//! (adresse, options, identifiants), elles sont remplacées par leur valeur au
//! moment de sonder ([`Resolver::apply`]) : changer une variable change d'un
//! coup tous les moniteurs qui la citent, sans les rouvrir. La syntaxe est celle
//! des macros Zabbix, que l'import de modèles Zabbix lit déjà.
//!
//! La valeur est toujours chiffrée par la clé d'instance (migration 0382). Une
//! variable **secrète** n'est jamais renvoyée par l'API (`has_value` seulement)
//! et ne se développe que là où un secret a sa place : les identifiants du
//! moniteur et les options dont le nom dit un secret (`password`, `token`,
//! `api_key`…). Ailleurs — l'adresse, une option ordinaire, que l'on recopie
//! en étiquette sur chaque série — elle reste écrite `{$NOM}`, et la sonde le
//! dira plutôt que de répandre le secret dans la base de séries.
//!
//! Une référence à une variable inconnue reste telle quelle : la sonde échoue
//! alors avec un message qui la cite, ce qui vaut mieux qu'une valeur vide.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use chrono::{SecondsFormat, Utc};
use dumbmonit_proto::{Credential, Target};
use serde::Serialize;

use crate::crypto::Cipher;
use crate::db::{self, Db};

/// Longueur maximale d'un nom de variable.
pub const MAX_NAME_LEN: usize = 64;
/// Longueur maximale d'une valeur (un certificat tient, un roman non).
pub const MAX_VALUE_LEN: usize = 8_192;
/// Longueur maximale d'une description.
pub const MAX_DESCRIPTION_LEN: usize = 300;
/// Variables au plus sur une instance.
pub const MAX_VARIABLES: i64 = 500;

/// Une variable telle que l'API la montre : jamais la valeur d'un secret.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VariableView {
    pub id: i64,
    pub name: String,
    /// `{$NOM}`, prêt à recopier.
    pub reference: String,
    pub description: String,
    pub secret: bool,
    /// La valeur, pour une variable ordinaire ; `None` pour un secret.
    pub value: Option<String>,
    pub has_value: bool,
    pub updated_at: String,
}

/// Une variable déchiffrée, pour le serveur seulement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub secret: bool,
    pub value: String,
    pub updated_at: String,
}

impl Variable {
    pub fn view(&self) -> VariableView {
        VariableView {
            id: self.id,
            name: self.name.clone(),
            reference: reference(&self.name),
            description: self.description.clone(),
            secret: self.secret,
            value: (!self.secret).then(|| self.value.clone()),
            has_value: !self.value.is_empty(),
            updated_at: self.updated_at.clone(),
        }
    }
}

/// `SNMP_COMMUNITY` → `{$SNMP_COMMUNITY}`.
pub fn reference(name: &str) -> String {
    format!("{{${name}}}")
}

/// Un nom accepté : une majuscule d'abord, puis majuscules, chiffres, `_` ou
/// `.` — la forme des macros Zabbix. Les accolades et le `$` sont tolérés en
/// saisie (`{$SITE}`) et retirés.
pub fn normalise_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches("{$").trim_end_matches('}').trim();
    if name.is_empty() {
        return Err("The variable needs a name.".into());
    }
    if name.len() > MAX_NAME_LEN {
        return Err(format!("A variable name has at most {MAX_NAME_LEN} characters."));
    }
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_uppercase());
    let valid = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '.';
    if !first_ok || !chars.all(valid) {
        return Err(format!(
            "\"{name}\" is not a valid name: use capital letters, digits, `_` and `.`, \
             starting with a letter (SNMP_COMMUNITY)."
        ));
    }
    Ok(name.to_string())
}

/// Les noms cités dans un texte, dans l'ordre, sans doublon.
pub fn references(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{$") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if normalise_name(name).is_ok_and(|n| n == name) && !found.iter().any(|f| f == name) {
            found.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    found
}

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn decode(row: &db::Row, cipher: &Cipher) -> Result<Variable> {
    let encrypted: Vec<u8> = row.try_get("value_enc")?;
    let value =
        String::from_utf8(cipher.decrypt(&encrypted)?).context("valeur de variable illisible")?;
    Ok(Variable {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        secret: row.try_get::<i64, _>("secret")? != 0,
        value,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Toutes les variables, déchiffrées, par nom.
pub async fn list(pool: &Db, cipher: &Cipher) -> Result<Vec<Variable>> {
    let rows = db::query(
        "SELECT id, name, description, secret, value_enc, updated_at
         FROM global_variables ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des variables globales")?;
    rows.iter().map(|row| decode(row, cipher)).collect()
}

pub async fn get(pool: &Db, cipher: &Cipher, id: i64) -> Result<Option<Variable>> {
    let row = db::query(
        "SELECT id, name, description, secret, value_enc, updated_at
         FROM global_variables WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("lecture d'une variable globale")?;
    row.as_ref().map(|row| decode(row, cipher)).transpose()
}

/// Ce qu'un formulaire envoie. `value: None` à la mise à jour garde la valeur
/// enregistrée — c'est ce qui permet de renommer un secret sans le ressaisir.
#[derive(Debug, Clone, Default)]
pub struct VariableInput {
    pub name: String,
    pub description: String,
    pub secret: bool,
    pub value: Option<String>,
}

impl VariableInput {
    /// Vérifie et normalise la saisie.
    pub fn validated(mut self) -> Result<Self, String> {
        self.name = normalise_name(&self.name)?;
        self.description = self.description.trim().to_string();
        if self.description.chars().count() > MAX_DESCRIPTION_LEN {
            return Err(format!("A description has at most {MAX_DESCRIPTION_LEN} characters."));
        }
        if let Some(value) = &self.value {
            if value.len() > MAX_VALUE_LEN {
                return Err(format!("A value has at most {MAX_VALUE_LEN} bytes."));
            }
            if value.contains("{$") {
                return Err("A value cannot cite another variable.".into());
            }
        }
        Ok(self)
    }
}

/// Crée une variable ; la valeur est requise.
pub async fn create(pool: &Db, cipher: &Cipher, input: &VariableInput) -> Result<i64> {
    let Some(value) = &input.value else { bail!("a new variable needs a value") };
    let count: i64 = db::query_scalar("SELECT COUNT(*) FROM global_variables")
        .fetch_one(pool)
        .await
        .context("comptage des variables")?;
    if count >= MAX_VARIABLES {
        bail!("at most {MAX_VARIABLES} variables");
    }
    let id: i64 = db::query_scalar(
        "INSERT INTO global_variables (name, description, secret, value_enc, updated_at)
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.name)
    .bind(&input.description)
    .bind(i64::from(input.secret))
    .bind(cipher.encrypt(value.as_bytes())?)
    .bind(now_text())
    .fetch_one(pool)
    .await
    .context("création de la variable globale")?;
    Ok(id)
}

/// Met à jour une variable ; `false` si elle n'existe pas.
pub async fn update(pool: &Db, cipher: &Cipher, id: i64, input: &VariableInput) -> Result<bool> {
    let updated =
        match &input.value {
            Some(value) => {
                db::query(
                    "UPDATE global_variables
             SET name = ?, description = ?, secret = ?, value_enc = ?, updated_at = ?
             WHERE id = ?",
                )
                .bind(&input.name)
                .bind(&input.description)
                .bind(i64::from(input.secret))
                .bind(cipher.encrypt(value.as_bytes())?)
                .bind(now_text())
                .bind(id)
                .execute(pool)
                .await
            }
            None => db::query(
                "UPDATE global_variables SET name = ?, description = ?, secret = ?, updated_at = ?
             WHERE id = ?",
            )
            .bind(&input.name)
            .bind(&input.description)
            .bind(i64::from(input.secret))
            .bind(now_text())
            .bind(id)
            .execute(pool)
            .await,
        }
        .context("mise à jour de la variable globale")?;
    Ok(updated.rows_affected() > 0)
}

/// Efface une variable ; renvoie son nom si elle existait.
pub async fn delete(pool: &Db, id: i64) -> Result<Option<String>> {
    let name: Option<String> =
        db::query_scalar("DELETE FROM global_variables WHERE id = ? RETURNING name")
            .bind(id)
            .fetch_optional(pool)
            .await
            .context("suppression de la variable globale")?;
    Ok(name)
}

/// Les valeurs prêtes à remplacer les références.
#[derive(Debug, Clone, Default)]
pub struct Resolver {
    plain: HashMap<String, String>,
    secret: HashMap<String, String>,
}

impl Resolver {
    pub fn new(variables: &[Variable]) -> Self {
        let mut resolver = Self::default();
        for variable in variables {
            let map = if variable.secret { &mut resolver.secret } else { &mut resolver.plain };
            map.insert(variable.name.clone(), variable.value.clone());
        }
        resolver
    }

    /// Les variables de l'instance. Une base illisible (clé changée) ne doit
    /// pas arrêter la surveillance : sans variables, les références restent
    /// telles quelles et la sonde le dit.
    pub async fn load(pool: &Db, cipher: &Cipher) -> Self {
        match list(pool, cipher).await {
            Ok(variables) => Self::new(&variables),
            Err(error) => {
                tracing::warn!(?error, "global variables unreadable, references left as is");
                Self::default()
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.plain.is_empty() && self.secret.is_empty()
    }

    /// Remplace les références connues ; `secrets` dit si les variables
    /// secrètes ont leur place dans ce texte.
    pub fn expand(&self, text: &str, secrets: bool) -> String {
        if !text.contains("{$") {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("{$") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let Some(end) = after.find('}') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let name = &after[..end];
            let secret = if secrets { self.secret.get(name) } else { None };
            let value = self.plain.get(name).or(secret);
            match value {
                Some(value) => out.push_str(value),
                None => out.push_str(&rest[start..start + 2 + end + 1]),
            }
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }

    /// Développe les références d'un moniteur, juste avant de le sonder.
    pub fn apply(&self, target: &mut Target) {
        if self.is_empty() {
            return;
        }
        target.address = self.expand(&target.address, false);
        for (key, value) in target.tags.iter_mut() {
            if value.contains("{$") {
                *value = self.expand(value, dumbmonit_proto::looks_secret(key));
            }
        }
        target.credential = self.credential(&target.credential);
    }

    /// Les identifiants, champ texte par champ texte : la forme sérialisée est
    /// parcourue plutôt que chaque variante, si bien qu'un type d'identifiant
    /// ajouté demain est couvert sans y penser.
    fn credential(&self, credential: &Credential) -> Credential {
        let Ok(mut value) = serde_json::to_value(credential) else {
            return credential.clone();
        };
        if !expand_json(self, &mut value) {
            return credential.clone();
        }
        serde_json::from_value(value).unwrap_or_else(|_| credential.clone())
    }
}

/// Développe les chaînes d'un arbre JSON ; vrai si quelque chose a changé.
fn expand_json(resolver: &Resolver, value: &mut serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) if text.contains("{$") => {
            let expanded = resolver.expand(text, true);
            let changed = expanded != *text;
            *text = expanded;
            changed
        }
        serde_json::Value::Array(items) => {
            // Chaque élément est développé : pas de court-circuit.
            items
                .iter_mut()
                .map(|item| expand_json(resolver, item))
                .filter(|changed| *changed)
                .count()
                > 0
        }
        serde_json::Value::Object(map) => map
            .iter_mut()
            .filter(|(key, _)| key.as_str() != "kind" && key.as_str() != "type")
            .fold(false, |changed, (_, item)| expand_json(resolver, item) || changed),
        _ => false,
    }
}

/// Développe les références de moniteurs chargés pour être sondés.
pub async fn apply_all(pool: &Db, cipher: &Cipher, targets: &mut [Target]) {
    let mentions = targets.iter().any(|target| {
        target.address.contains("{$")
            || target.tags.values().any(|value| value.contains("{$"))
            || serde_json::to_string(&target.credential).is_ok_and(|text| text.contains("{$"))
    });
    if !mentions {
        return;
    }
    let resolver = Resolver::load(pool, cipher).await;
    for target in targets {
        resolver.apply(target);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn variable(name: &str, value: &str, secret: bool) -> Variable {
        Variable {
            id: 1,
            name: name.into(),
            description: String::new(),
            secret,
            value: value.into(),
            updated_at: String::new(),
        }
    }

    fn target(address: &str, tags: &[(&str, &str)], credential: Credential) -> Target {
        Target {
            id: 1,
            name: "sw".into(),
            address: address.into(),
            kind: "snmp".into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            credential,
            group_name: String::new(),
            position: 0,
        }
    }

    #[test]
    fn names_follow_the_zabbix_macro_form() {
        assert_eq!(normalise_name("{$SNMP_COMMUNITY}").unwrap(), "SNMP_COMMUNITY");
        assert_eq!(normalise_name(" SITE.NAME ").unwrap(), "SITE.NAME");
        assert!(normalise_name("snmp").is_err());
        assert!(normalise_name("1ABC").is_err());
        assert!(normalise_name("A B").is_err());
        assert!(normalise_name("").is_err());
        assert_eq!(references("{$A} and {$B} and {$A} and {$bad} {$"), vec!["A", "B"]);
    }

    #[test]
    fn a_secret_only_lands_where_a_secret_belongs() {
        let resolver = Resolver::new(&[
            variable("COMMUNITY", "s3cret", true),
            variable("SITE", "paris", false),
        ]);
        let mut sw = target(
            "{$SITE}-core.lan",
            &[("location", "{$SITE} / {$COMMUNITY}"), ("api_token", "{$COMMUNITY}")],
            Credential::SnmpCommunity { community: "{$COMMUNITY}".into() },
        );
        resolver.apply(&mut sw);
        assert_eq!(sw.address, "paris-core.lan");
        assert_eq!(sw.tags["location"], "paris / {$COMMUNITY}", "copied to labels");
        assert_eq!(sw.tags["api_token"], "s3cret");
        assert_eq!(sw.credential, Credential::SnmpCommunity { community: "s3cret".into() });
    }

    #[test]
    fn unknown_references_and_plain_text_are_left_alone() {
        let resolver = Resolver::new(&[variable("SITE", "paris", false)]);
        assert_eq!(resolver.expand("{$NOPE}-{$SITE}", true), "{$NOPE}-paris");
        assert_eq!(resolver.expand("no macro here", true), "no macro here");
        assert_eq!(resolver.expand("open {$SITE", true), "open {$SITE");
        let mut untouched = target(
            "10.0.0.1",
            &[],
            Credential::UsernamePassword { username: "admin".into(), password: "pw".into() },
        );
        resolver.apply(&mut untouched);
        assert_eq!(untouched.address, "10.0.0.1");
    }

    #[test]
    fn a_value_cannot_cite_another_variable() {
        let input = VariableInput {
            name: "A".into(),
            value: Some("{$B}".into()),
            ..VariableInput::default()
        };
        assert!(input.validated().is_err());
        let ok =
            VariableInput { name: "{$A}".into(), value: Some("x".into()), ..Default::default() };
        assert_eq!(ok.validated().unwrap().name, "A");
    }
}
