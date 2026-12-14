//! Applications servies par le relais.
//!
//! Un même relais (par exemple `push.kxn.ch`) remet les notifications de
//! plusieurs applications : chacune a ses identifiants APNs (clé `.p8`, équipe,
//! identifiant d'application) et/ou FCM (compte de service), et la forme de
//! charge utile que son extension ou son service sait lire.
//!
//! Les applications viennent d'un fichier TOML (`RELAY_APPS_FILE`) et/ou des
//! anciennes variables d'environnement d'un relais à application unique
//! (voir `config.rs`). Exemple de fichier :
//!
//! ```toml
//! # Application des routes compatibles Plimail (/register, /push/:token).
//! plimail_app = "plimail"
//!
//! [[apps]]
//! id = "dumbmonit"
//! [apps.apns]
//! topic = "io.selfhostr.dumbmonit"
//! key_file = "/run/secrets/dumbmonit/apns.p8"
//! key_id = "ABCDE12345"
//! team_id = "TEAM123456"
//!
//! [[apps]]
//! id = "plimail"
//! [apps.fcm]
//! service_account_file = "/run/secrets/fcm-service-account.json"
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::apns::{ApnsHttp, ApnsSettings};
use crate::fcm::{FcmHttp, PushSender};
use crate::seal::Platform;

/// Identifiant de l'application DumbMonit : celui des adresses scellées qui
/// n'en portent pas (émises avant le relais multi-applications).
pub const DUMBMONIT: &str = "dumbmonit";
/// Identifiant par défaut de l'application des routes Plimail.
pub const PLIMAIL: &str = "plimail";
/// Longueur maximale d'un identifiant d'application.
pub const MAX_APP_ID_LEN: usize = 32;

/// Forme des charges utiles remises à FCM et à APNs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PayloadStyle {
    /// FCM `data = {b, u}`, APNs `dm.enc` (application DumbMonit).
    DumbMonit,
    /// FCM `data = {p}`, APNs `p` en base64url (application Plimail).
    Plimail,
}

impl PayloadStyle {
    /// Forme par défaut d'une application : celle de Plimail pour `plimail`,
    /// celle de DumbMonit pour toutes les autres.
    pub fn default_for(id: &str) -> Self {
        if id == PLIMAIL { Self::Plimail } else { Self::DumbMonit }
    }
}

/// Réglages FCM d'une application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcmSettings {
    pub service_account_file: PathBuf,
    /// Remplace `https://fcm.googleapis.com` (`FCM_URL`, tests).
    pub base_url: Option<String>,
}

/// Réglages d'une application, avant lecture des clés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    pub id: String,
    pub payload: PayloadStyle,
    pub apns: Option<ApnsSettings>,
    pub fcm: Option<FcmSettings>,
}

impl AppSettings {
    /// Vrai si l'application peut remettre au moins sur une plateforme.
    pub fn has_provider(&self) -> bool {
        self.apns.is_some() || self.fcm.is_some()
    }
}

/// Identifiant d'application : 1 à 32 caractères parmi `a-z 0-9 . _ -`.
pub fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_APP_ID_LEN
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// Contenu de `RELAY_APPS_FILE`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppsFile {
    /// Application des routes Plimail ; `plimail` par défaut.
    #[serde(default)]
    pub plimail_app: Option<String>,
    #[serde(default)]
    apps: Vec<AppEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppEntry {
    id: String,
    #[serde(default)]
    payload: Option<PayloadStyle>,
    #[serde(default)]
    apns: Option<ApnsEntry>,
    #[serde(default)]
    fcm: Option<FcmEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApnsEntry {
    topic: String,
    key_file: PathBuf,
    key_id: String,
    team_id: String,
    #[serde(default)]
    sandbox: bool,
    #[serde(default)]
    production_url: Option<String>,
    #[serde(default)]
    sandbox_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FcmEntry {
    service_account_file: PathBuf,
    #[serde(default)]
    base_url: Option<String>,
}

impl AppsFile {
    pub fn parse(raw: &str) -> Result<Self> {
        let file: Self = toml::from_str(raw).context("not a valid apps file")?;
        Ok(file)
    }

    /// Les applications du fichier, vérifiées une à une.
    pub fn apps(&self) -> Result<Vec<AppSettings>> {
        let mut out = Vec::with_capacity(self.apps.len());
        for entry in &self.apps {
            if !valid_app_id(&entry.id) {
                bail!(
                    "app id {:?}: 1 to {MAX_APP_ID_LEN} characters among a-z 0-9 . _ -",
                    entry.id
                );
            }
            let apns = entry.apns.as_ref().map(|apns| ApnsSettings {
                key_path: apns.key_file.clone(),
                key_id: apns.key_id.trim().to_string(),
                team_id: apns.team_id.trim().to_string(),
                sandbox: apns.sandbox,
                topic: apns.topic.trim().to_string(),
                production_url: apns.production_url.clone(),
                sandbox_url: apns.sandbox_url.clone(),
            });
            if let Some(apns) = &apns
                && (apns.key_id.is_empty() || apns.team_id.is_empty() || apns.topic.is_empty())
            {
                bail!("app {}: apns needs topic, key_file, key_id and team_id", entry.id);
            }
            let fcm = entry.fcm.as_ref().map(|fcm| FcmSettings {
                service_account_file: fcm.service_account_file.clone(),
                base_url: fcm.base_url.clone(),
            });
            let payload = entry.payload.unwrap_or_else(|| PayloadStyle::default_for(&entry.id));
            out.push(AppSettings { id: entry.id.clone(), payload, apns, fcm });
        }
        Ok(out)
    }
}

/// Une application prête à remettre.
pub struct App {
    pub id: String,
    pub fcm: Option<Arc<dyn PushSender>>,
    pub apns: Option<Arc<dyn PushSender>>,
}

impl App {
    /// Service de remise de la plateforme, s'il est configuré.
    pub fn sender(&self, platform: Platform) -> Option<&Arc<dyn PushSender>> {
        match platform {
            Platform::Android => self.fcm.as_ref(),
            Platform::Ios => self.apns.as_ref(),
        }
    }
}

/// Les applications du relais, par identifiant.
#[derive(Default)]
pub struct Apps {
    by_id: BTreeMap<String, Arc<App>>,
}

impl Apps {
    /// Lit les clés de chaque application et prépare ses clients.
    pub fn build(settings: &[AppSettings], http: &reqwest::Client) -> Result<Self> {
        let mut apps = Self::default();
        for app in settings {
            let fcm = match &app.fcm {
                None => None,
                Some(fcm) => {
                    let client = FcmHttp::from_file(
                        http.clone(),
                        &fcm.service_account_file,
                        app.payload,
                        fcm.base_url.as_deref(),
                    )
                    .with_context(|| format!("app {}", app.id))?;
                    tracing::info!(app = %app.id, ?client, "FCM configured");
                    Some(Arc::new(client) as Arc<dyn PushSender>)
                }
            };
            let apns = match &app.apns {
                None => None,
                Some(apns) => {
                    let client = ApnsHttp::from_settings(http.clone(), apns, app.payload)
                        .with_context(|| format!("app {}", app.id))?;
                    tracing::info!(app = %app.id, ?client, "APNs configured");
                    Some(Arc::new(client) as Arc<dyn PushSender>)
                }
            };
            apps.insert(App { id: app.id.clone(), fcm, apns });
        }
        Ok(apps)
    }

    /// Ajoute (ou remplace) une application.
    pub fn insert(&mut self, app: App) {
        self.by_id.insert(app.id.clone(), Arc::new(app));
    }

    pub fn get(&self, id: &str) -> Option<&Arc<App>> {
        self.by_id.get(id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.by_id.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
plimail_app = "mail"

[[apps]]
id = "dumbmonit"
[apps.apns]
topic = "io.selfhostr.dumbmonit"
key_file = "/run/secrets/dumbmonit/apns.p8"
key_id = "KEYID12345"
team_id = "TEAMID1234"
sandbox = true

[[apps]]
id = "mail"
payload = "plimail"
[apps.fcm]
service_account_file = "/run/secrets/fcm.json"
base_url = "http://127.0.0.1:9000"
"#;

    #[test]
    fn le_fichier_liste_les_applications_et_leurs_services() {
        let file = AppsFile::parse(FILE).unwrap();
        assert_eq!(file.plimail_app.as_deref(), Some("mail"));
        let apps = file.apps().unwrap();
        assert_eq!(apps.len(), 2);
        let dm = &apps[0];
        assert_eq!(dm.id, "dumbmonit");
        assert_eq!(dm.payload, PayloadStyle::DumbMonit);
        let apns = dm.apns.as_ref().unwrap();
        assert_eq!(apns.topic, "io.selfhostr.dumbmonit");
        assert_eq!(apns.key_path, PathBuf::from("/run/secrets/dumbmonit/apns.p8"));
        assert!(apns.sandbox);
        assert!(dm.fcm.is_none());
        let mail = &apps[1];
        assert_eq!(mail.payload, PayloadStyle::Plimail);
        let fcm = mail.fcm.as_ref().unwrap();
        assert_eq!(fcm.base_url.as_deref(), Some("http://127.0.0.1:9000"));
        assert!(mail.apns.is_none());
    }

    #[test]
    fn la_forme_par_defaut_suit_l_identifiant() {
        let file = AppsFile::parse("[[apps]]\nid = \"plimail\"\n[[apps]]\nid = \"other\"\n");
        let apps = file.unwrap().apps().unwrap();
        assert_eq!(apps[0].payload, PayloadStyle::Plimail);
        assert_eq!(apps[1].payload, PayloadStyle::DumbMonit);
        assert!(!apps[0].has_provider());
    }

    #[test]
    fn un_fichier_incomplet_ou_inconnu_est_refuse() {
        // Clé inconnue (faute de frappe) : refusée plutôt qu'ignorée.
        assert!(AppsFile::parse("[[apps]]\nid = \"a\"\nbundle = \"x\"\n").is_err());
        // APNs sans identifiant d'équipe, puis avec un identifiant vide.
        let partial = "[[apps]]\nid = \"a\"\n[apps.apns]\ntopic = \"t\"\nkey_file = \"k\"\n";
        let partial = format!("{partial}key_id = \"i\"\n");
        assert!(AppsFile::parse(&partial).is_err());
        let empty = format!("{partial}team_id = \" \"\n");
        assert!(AppsFile::parse(&empty).unwrap().apps().is_err());
        let long = "x".repeat(MAX_APP_ID_LEN + 1);
        for bad in ["Upper", "", "with space", long.as_str()] {
            let raw = format!("[[apps]]\nid = {bad:?}\n");
            assert!(AppsFile::parse(&raw).unwrap().apps().is_err(), "{bad:?}");
        }
        assert!(AppsFile::parse("[[apps]]\nid = \"a\"\npayload = \"other\"\n").is_err());
    }

    #[test]
    fn la_plateforme_choisit_le_service() {
        struct Never;
        #[async_trait::async_trait]
        impl PushSender for Never {
            async fn send(
                &self,
                _: &crate::fcm::Outgoing<'_>,
            ) -> Result<(), crate::fcm::SendError> {
                Ok(())
            }
        }
        let app = App { id: "a".into(), fcm: Some(Arc::new(Never)), apns: None };
        assert!(app.sender(Platform::Android).is_some());
        assert!(app.sender(Platform::Ios).is_none());
        let mut apps = Apps::default();
        apps.insert(app);
        assert!(apps.get("a").is_some());
        assert!(apps.get("b").is_none());
        assert_eq!(apps.ids().collect::<Vec<_>>(), ["a"]);
    }
}
