//! Configuration, lue dans l'environnement au démarrage.
//!
//! Trois sources se combinent :
//!
//! - `RELAY_APPS_FILE` : fichier TOML des applications (voir `apps.rs`) ;
//! - les variables d'un relais à application unique, celles de DumbMonit
//!   (`APNS_KEY_PATH`, `APNS_TOPIC`, `APNS_SANDBOX`…) comme celles de Plimail
//!   (`APNS_KEY_FILE`, `APNS_BUNDLE_ID`…), avec `APNS_KEY_ID`, `APNS_TEAM_ID`
//!   et `FCM_SERVICE_ACCOUNT_FILE` en commun : elles décrivent une application
//!   de plus, `plimail` si `RELAY_INSTANCES` est là, `dumbmonit` sinon
//!   (`RELAY_ENV_APP` pour en choisir une autre) ;
//! - `RELAY_INSTANCES`, `RELAY_DB`, `PORT`, `TRUST_PROXY` : ceux du relais
//!   Plimail, qui ouvrent les routes compatibles (`/register`, `/push/:token`).
//!
//! Le `relay.env` d'un relais Plimail démarre donc tel quel, et celui d'un
//! relais DumbMonit aussi.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use axum::http::HeaderName;
use reqwest::Url;

use crate::apns::{ApnsSettings, DEFAULT_TOPIC};
use crate::apps::{self, AppSettings, AppsFile, FcmSettings, PayloadStyle};
use crate::plimail;
use crate::plimail::instances::InstanceAuth;
use crate::routes::Limits;
use crate::seal::Sealer;

/// Réglages des routes Plimail.
#[derive(Debug)]
pub struct PlimailSettings {
    /// Application servie (`RELAY_PLIMAIL_APP`, `plimail_app` du fichier,
    /// `plimail` par défaut).
    pub app: String,
    /// `RELAY_DB` : le fichier SQLite du relais Plimail.
    pub db_path: String,
    /// `RELAY_INSTANCES`.
    pub instances: InstanceAuth,
    /// `PLIMAIL_RATE_*`.
    pub limits: plimail::Limits,
}

pub struct Config {
    /// `RELAY_LISTEN`, sinon `0.0.0.0:$PORT`, sinon `0.0.0.0:8080`.
    pub listen: SocketAddr,
    /// `RELAY_PUBLIC_URL` : adresse publique du relais, base des adresses
    /// d'abonnement et audience VAPID attendue.
    pub public_url: Url,
    /// `RELAY_SEAL_KEYS` ; facultatif pour un relais Plimail seul (les routes
    /// `/v1/*` ne sont alors pas servies).
    pub sealer: Option<Sealer>,
    /// Applications, dans l'ordre : celles du fichier, puis celle des variables.
    pub apps: Vec<AppSettings>,
    /// `RELAY_CLIENT_IP_HEADER`, ou `X-Forwarded-For` avec `TRUST_PROXY=true`.
    pub client_ip_header: Option<HeaderName>,
    /// `RELAY_RATE_REGISTER_PER_IP`, `RELAY_RATE_PUSH_PER_IP`,
    /// `RELAY_RATE_PUSH_PER_ENDPOINT` (par minute, 0 = sans limite).
    pub limits: Limits,
    /// Routes Plimail, si `RELAY_INSTANCES` est défini.
    pub plimail: Option<PlimailSettings>,
}

/// Variables d'un relais à application unique : la présence de l'une d'elles
/// décrit une application.
const PROVIDER_VARS: [&str; 7] = [
    "FCM_SERVICE_ACCOUNT_FILE",
    "APNS_KEY_PATH",
    "APNS_KEY_FILE",
    "APNS_KEY_ID",
    "APNS_TEAM_ID",
    "APNS_BUNDLE_ID",
    "APNS_TOPIC",
];

/// Sans clé APNs, aucune de celles-ci n'a de sens : tout ou rien.
const APNS_IDS: [&str; 3] = ["APNS_KEY_ID", "APNS_TEAM_ID", "APNS_BUNDLE_ID"];

const APNS_ALL: &str ="APNs needs all of APNS_TEAM_ID, APNS_KEY_ID, APNS_KEY_FILE (or \
                        APNS_KEY_PATH) and APNS_BUNDLE_ID (or APNS_TOPIC)";

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Lecture depuis une fonction quelconque, pour les tests.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        Self::from_sources(get, |path| {
            let raw = std::fs::read_to_string(path);
            raw.with_context(|| format!("reading RELAY_APPS_FILE {path}"))
        })
    }

    /// `read` lit le fichier des applications.
    pub fn from_sources(
        get: impl Fn(&str) -> Option<String>,
        read: impl Fn(&str) -> Result<String>,
    ) -> Result<Self> {
        let value = |name: &str| get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());

        let listen = match (value("RELAY_LISTEN"), value("PORT")) {
            (Some(raw), _) => {
                raw.parse::<SocketAddr>().with_context(|| format!("RELAY_LISTEN {raw:?}"))?
            }
            (None, Some(port)) => {
                let port = port.parse::<u16>().with_context(|| format!("PORT {port:?}"))?;
                SocketAddr::from(([0, 0, 0, 0], port))
            }
            (None, None) => SocketAddr::from(([0, 0, 0, 0], 8080)),
        };

        let Some(public_url) = value("RELAY_PUBLIC_URL") else {
            bail!("RELAY_PUBLIC_URL is required (for example https://push.example.org)");
        };
        let public_url = Url::parse(&public_url).context("RELAY_PUBLIC_URL is not a valid URL")?;
        if !matches!(public_url.scheme(), "https" | "http")
            || public_url.host_str().is_none()
            || !public_url.username().is_empty()
            || public_url.password().is_some()
            || public_url.query().is_some()
        {
            bail!("RELAY_PUBLIC_URL must be an http(s) URL without credentials or query");
        }

        let instances = value("RELAY_INSTANCES");
        let sealer = match get("RELAY_SEAL_KEYS") {
            Some(keys) => Some(Sealer::parse(&keys).map_err(anyhow::Error::msg)?),
            None if instances.is_some() => None,
            None => bail!("RELAY_SEAL_KEYS is required (kid:base64key, newest first)"),
        };

        let trust_proxy = matches!(value("TRUST_PROXY").as_deref(), Some("true" | "1"));
        let client_ip_header = match value("RELAY_CLIENT_IP_HEADER") {
            Some(name) => Some(
                HeaderName::from_bytes(name.to_ascii_lowercase().as_bytes())
                    .context("RELAY_CLIENT_IP_HEADER is not a valid header name")?,
            ),
            None if trust_proxy => Some(HeaderName::from_static("x-forwarded-for")),
            None => None,
        };

        let rate = |name: &str, default: u32| -> Result<u32> {
            match value(name) {
                None => Ok(default),
                Some(raw) => raw.parse::<u32>().with_context(|| format!("{name} must be a number")),
            }
        };
        let defaults = Limits::default();
        let limits = Limits {
            register_per_ip: rate("RELAY_RATE_REGISTER_PER_IP", defaults.register_per_ip)?,
            push_per_ip: rate("RELAY_RATE_PUSH_PER_IP", defaults.push_per_ip)?,
            push_per_endpoint: rate("RELAY_RATE_PUSH_PER_ENDPOINT", defaults.push_per_endpoint)?,
        };

        // Applications : le fichier, puis les variables d'un relais à
        // application unique.
        let file = match value("RELAY_APPS_FILE") {
            Some(path) => {
                let raw = read(&path)?;
                Some(AppsFile::parse(&raw).with_context(|| format!("RELAY_APPS_FILE {path}"))?)
            }
            None => None,
        };
        let mut apps = match &file {
            Some(file) => file.apps()?,
            None => Vec::new(),
        };
        for (i, app) in apps.iter().enumerate() {
            if apps[..i].iter().any(|other| other.id == app.id) {
                bail!("RELAY_APPS_FILE: app {} is listed twice", app.id);
            }
        }
        if let Some(app) = env_app(&value, instances.is_some(), file.is_some())? {
            if apps.iter().any(|other| other.id == app.id) {
                bail!(
                    "app {} is defined both in RELAY_APPS_FILE and by the APNS_*/FCM_* variables",
                    app.id
                );
            }
            apps.push(app);
        }

        let plimail = match instances {
            None => None,
            Some(spec) => {
                if public_url.path() != "/" {
                    bail!("RELAY_PUBLIC_URL must be an origin, without a path");
                }
                let instances = InstanceAuth::parse(&spec).map_err(anyhow::Error::msg)?;
                let app = value("RELAY_PLIMAIL_APP")
                    .or_else(|| file.as_ref().and_then(|file| file.plimail_app.clone()))
                    .unwrap_or_else(|| apps::PLIMAIL.to_string());
                if !apps.iter().any(|known| known.id == app && known.has_provider()) {
                    bail!(
                        "configure APNs (APNS_*) or FCM (FCM_SERVICE_ACCOUNT_FILE), or both, \
                         for the app {app} served on /register and /push"
                    );
                }
                let defaults = plimail::Limits::default();
                let limits = plimail::Limits {
                    register_per_minute: rate(
                        "PLIMAIL_RATE_REGISTER_PER_MINUTE",
                        defaults.register_per_minute,
                    )?,
                    push_per_instance_per_minute: rate(
                        "PLIMAIL_RATE_PUSH_PER_INSTANCE",
                        defaults.push_per_instance_per_minute,
                    )?,
                    push_per_token_per_minute: rate(
                        "PLIMAIL_RATE_PUSH_PER_TOKEN",
                        defaults.push_per_token_per_minute,
                    )?,
                    push_per_device_per_minute: rate(
                        "PLIMAIL_RATE_PUSH_PER_DEVICE",
                        defaults.push_per_device_per_minute,
                    )?,
                };
                let db_path = value("RELAY_DB").unwrap_or_else(|| "./relay.sqlite".to_string());
                Some(PlimailSettings { app, db_path, instances, limits })
            }
        };

        if apps.is_empty() {
            bail!("no app configured: set RELAY_APPS_FILE or the APNS_*/FCM_* variables");
        }

        Ok(Self { listen, public_url, sealer, apps, client_ip_header, limits, plimail })
    }
}

/// L'application décrite par les variables d'un relais à application unique.
///
/// Sans aucune de ces variables, il n'y en a pas, sauf pour un ancien relais
/// DumbMonit (ni fichier ni `RELAY_INSTANCES`) : son application existe sans
/// service, et ses envois répondent 503.
fn env_app(
    value: &impl Fn(&str) -> Option<String>,
    plimail_mode: bool,
    has_file: bool,
) -> Result<Option<AppSettings>> {
    let any = PROVIDER_VARS.iter().any(|name| value(name).is_some());
    if !any && (plimail_mode || has_file) {
        return Ok(None);
    }
    let default_id = if plimail_mode { apps::PLIMAIL } else { apps::DUMBMONIT };
    let id = value("RELAY_ENV_APP").unwrap_or_else(|| default_id.to_string());
    if !apps::valid_app_id(&id) {
        bail!("RELAY_ENV_APP {id:?}: 1 to 32 characters among a-z 0-9 . _ -");
    }

    let agree = |a: &str, b: &str| -> Result<Option<String>> {
        match (value(a), value(b)) {
            (Some(x), Some(y)) if x != y => bail!("{a} and {b} disagree"),
            (x, y) => Ok(x.or(y)),
        }
    };
    let key_file = agree("APNS_KEY_FILE", "APNS_KEY_PATH")?;
    let topic = agree("APNS_BUNDLE_ID", "APNS_TOPIC")?;
    let apns = match key_file {
        None => {
            if APNS_IDS.iter().any(|name| value(name).is_some()) {
                bail!("{APNS_ALL}");
            }
            None
        }
        Some(path) => {
            let (Some(key_id), Some(team_id)) = (value("APNS_KEY_ID"), value("APNS_TEAM_ID"))
            else {
                bail!("{APNS_ALL}");
            };
            // L'application iOS de DumbMonit a un identifiant connu.
            let topic = topic.or_else(|| (id == apps::DUMBMONIT).then(|| DEFAULT_TOPIC.into()));
            let Some(topic) = topic else {
                bail!("{APNS_ALL}");
            };
            let sandbox = match value("APNS_SANDBOX").as_deref() {
                None => false,
                Some(raw) => match raw.to_ascii_lowercase().as_str() {
                    "1" | "true" | "yes" | "on" => true,
                    "0" | "false" | "no" | "off" => false,
                    _ => bail!("APNS_SANDBOX must be true or false"),
                },
            };
            Some(ApnsSettings {
                key_path: PathBuf::from(path),
                key_id,
                team_id,
                sandbox,
                topic,
                production_url: value("APNS_URL"),
                sandbox_url: value("APNS_SANDBOX_URL"),
            })
        }
    };
    let fcm = value("FCM_SERVICE_ACCOUNT_FILE").map(|path| FcmSettings {
        service_account_file: PathBuf::from(path),
        base_url: value("FCM_URL"),
    });
    let payload = PayloadStyle::default_for(&id);
    Ok(Some(AppSettings { id, payload, apns, fcm }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::plimail::instances::hash_instance_token;

    const APPS_FILE: &str = "/etc/relay/apps.toml";

    fn config_with(vars: &[(&str, &str)], file: &str) -> Result<Config> {
        let vars: HashMap<&str, &str> = vars.iter().copied().collect();
        let file = file.to_string();
        Config::from_sources(
            |name| vars.get(name).map(|value| value.to_string()),
            move |path| {
                assert_eq!(path, APPS_FILE);
                Ok(file.clone())
            },
        )
    }

    fn config(vars: &[(&str, &str)]) -> Result<Config> {
        config_with(vars, "")
    }

    const URL: (&str, &str) = ("RELAY_PUBLIC_URL", "https://push.example.org");
    const KEY: &str = "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const KEYS: (&str, &str) = ("RELAY_SEAL_KEYS", KEY);

    fn instances() -> String {
        format!("home:{}", hex::encode(hash_instance_token(&"a".repeat(40))))
    }

    #[test]
    fn le_minimum_suffit() {
        let config = config(&[URL, KEYS]).unwrap();
        assert_eq!(config.listen.port(), 8080);
        assert_eq!(config.apps.len(), 1);
        let app = &config.apps[0];
        assert_eq!(app.id, "dumbmonit");
        assert_eq!(app.payload, PayloadStyle::DumbMonit);
        assert!(app.fcm.is_none());
        assert!(app.apns.is_none());
        assert!(config.plimail.is_none());
        assert!(config.sealer.is_some());
        assert_eq!(config.limits.register_per_ip, Limits::default().register_per_ip);
    }

    #[test]
    fn apns_se_configure_par_cle_identifiants_et_bac_a_sable() {
        let key = ("APNS_KEY_PATH", "/run/secrets/AuthKey.p8");
        let ids = [key, ("APNS_KEY_ID", "KEYID12345"), ("APNS_TEAM_ID", "TEAMID1234")];
        let vars: Vec<_> = [URL, KEYS].into_iter().chain(ids).collect();
        let apns = config(&vars).unwrap().apps[0].apns.clone().unwrap();
        assert_eq!(apns.key_id, "KEYID12345");
        assert_eq!(apns.team_id, "TEAMID1234");
        assert_eq!(apns.topic, "io.selfhostr.dumbmonit");
        assert!(!apns.sandbox, "production by default");

        let sandbox: Vec<_> = vars.iter().copied().chain([("APNS_SANDBOX", "true")]).collect();
        assert!(config(&sandbox).unwrap().apps[0].apns.as_ref().unwrap().sandbox);
        let bad: Vec<_> = vars.iter().copied().chain([("APNS_SANDBOX", "maybe")]).collect();
        assert!(config(&bad).is_err());
        // La clé sans ses identifiants arrête le démarrage, et l'inverse aussi.
        assert!(config(&[URL, KEYS, key]).is_err());
        assert!(config(&[URL, KEYS, ("APNS_KEY_ID", "KEYID12345")]).is_err());
    }

    #[test]
    fn les_reglages_invalides_arretent_le_demarrage() {
        assert!(config(&[KEYS]).is_err(), "public URL required");
        assert!(config(&[URL]).is_err(), "seal keys required");
        assert!(config(&[("RELAY_PUBLIC_URL", "ftp://push.example.org"), KEYS]).is_err());
        assert!(config(&[("RELAY_PUBLIC_URL", "https://a:b@push.example.org"), KEYS]).is_err());
        assert!(config(&[URL, KEYS, ("RELAY_RATE_PUSH_PER_IP", "many")]).is_err());
        assert!(config(&[URL, KEYS, ("RELAY_CLIENT_IP_HEADER", "bad header")]).is_err());
        assert!(config(&[URL, KEYS, ("PORT", "http")]).is_err());
        let proxied = config(&[URL, KEYS, ("RELAY_CLIENT_IP_HEADER", "X-Forwarded-For")]);
        assert_eq!(proxied.unwrap().client_ip_header.unwrap().as_str(), "x-forwarded-for");
    }

    /// Les noms de variables du `relay.env` de Plimail, tels quels.
    fn plimail_env(instances: &str) -> Vec<(&'static str, String)> {
        vec![
            ("RELAY_PUBLIC_URL", "https://push.kxn.ch".into()),
            ("PORT", "3001".into()),
            ("RELAY_DB", "/data/relay.sqlite".into()),
            ("TRUST_PROXY", "true".into()),
            ("RELAY_INSTANCES", instances.into()),
            ("FCM_SERVICE_ACCOUNT_FILE", "/run/secrets/fcm-service-account.json".into()),
            ("APNS_TEAM_ID", "TEAM123456".into()),
            ("APNS_KEY_ID", "KEY1234567".into()),
            ("APNS_KEY_FILE", "/run/secrets/apns.p8".into()),
            ("APNS_BUNDLE_ID", "sh.plimail.app".into()),
        ]
    }

    fn borrow(vars: &[(&'static str, String)]) -> Vec<(&'static str, &str)> {
        vars.iter().map(|(name, value)| (*name, value.as_str())).collect()
    }

    #[test]
    fn le_relay_env_de_plimail_demarre_tel_quel() {
        let vars = plimail_env(&instances());
        let config = config(&borrow(&vars)).unwrap();
        assert_eq!(config.listen, "0.0.0.0:3001".parse().unwrap());
        assert!(config.sealer.is_none(), "no /v1 routes without RELAY_SEAL_KEYS");
        assert_eq!(config.client_ip_header.unwrap().as_str(), "x-forwarded-for");
        let plimail = config.plimail.unwrap();
        assert_eq!(plimail.app, "plimail");
        assert_eq!(plimail.db_path, "/data/relay.sqlite");
        let token = "a".repeat(40);
        assert_eq!(plimail.instances.check(Some(token.as_str())).as_deref(), Some("home"));
        assert_eq!(plimail.limits, plimail::Limits::default());
        assert_eq!(config.apps.len(), 1);
        let app = &config.apps[0];
        assert_eq!(app.id, "plimail");
        assert_eq!(app.payload, PayloadStyle::Plimail);
        let apns = app.apns.as_ref().unwrap();
        assert_eq!(apns.topic, "sh.plimail.app");
        assert_eq!(apns.key_path, PathBuf::from("/run/secrets/apns.p8"));
        assert!(!apns.sandbox);
        let fcm = app.fcm.as_ref().unwrap();
        let file = PathBuf::from("/run/secrets/fcm-service-account.json");
        assert_eq!(fcm.service_account_file, file);
    }

    #[test]
    fn plimail_refuse_de_demarrer_sans_service_ni_instance_valide() {
        let vars = plimail_env(&instances());
        let only: Vec<_> = borrow(&vars)
            .into_iter()
            .filter(|(name, _)| !name.starts_with("APNS_") && !name.starts_with("FCM_"))
            .collect();
        let error = config(&only).err().unwrap().to_string();
        assert!(error.contains("configure APNs"), "{error}");
        // APNs à moitié configuré, comme Plimail : tout ou rien.
        let partial: Vec<_> = only.iter().copied().chain([("APNS_BUNDLE_ID", "x")]).collect();
        assert!(config(&partial).err().unwrap().to_string().contains("APNs needs all"));
        let vars = plimail_env("home:notahash");
        assert!(config(&borrow(&vars)).err().unwrap().to_string().contains("name:sha256hex"));
        let mut vars = plimail_env(&instances());
        vars[0].1 = "https://push.kxn.ch/relay".into();
        assert!(config(&borrow(&vars)).is_err(), "Plimail needs an origin");
    }

    const BOTH_APPS: &str = r#"
[[apps]]
id = "dumbmonit"
[apps.apns]
topic = "io.selfhostr.dumbmonit"
key_file = "/run/secrets/dumbmonit/apns.p8"
key_id = "DMKEY12345"
team_id = "TEAM123456"
"#;

    /// Bascule de push.kxn.ch : le `relay.env` de Plimail inchangé, plus les
    /// clés de scellement et un fichier qui ajoute DumbMonit.
    #[test]
    fn le_relay_env_de_plimail_plus_un_fichier_sert_les_deux_applications() {
        let vars = plimail_env(&instances());
        let mut vars = borrow(&vars);
        vars.extend([KEYS, ("RELAY_APPS_FILE", APPS_FILE)]);
        let config = config_with(&vars, BOTH_APPS).unwrap();
        assert!(config.sealer.is_some());
        let ids: Vec<&str> = config.apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(ids, ["dumbmonit", "plimail"]);
        assert_eq!(config.apps[0].payload, PayloadStyle::DumbMonit);
        assert_eq!(config.apps[1].payload, PayloadStyle::Plimail);
        assert_eq!(config.plimail.unwrap().app, "plimail");
    }

    #[test]
    fn une_application_definie_deux_fois_est_refusee() {
        let file = "[[apps]]\nid = \"plimail\"\n[apps.fcm]\nservice_account_file = \"/f.json\"\n";
        let vars = plimail_env(&instances());
        let mut vars = borrow(&vars);
        vars.push(("RELAY_APPS_FILE", APPS_FILE));
        let error = config_with(&vars, file).err().unwrap().to_string();
        assert!(error.contains("defined both"), "{error}");
        let twice = format!("{file}{file}");
        let only = [URL, KEYS, ("RELAY_APPS_FILE", APPS_FILE)];
        assert!(config_with(&only, &twice).err().unwrap().to_string().contains("twice"));
    }

    #[test]
    fn le_fichier_seul_suffit_et_choisit_l_application_plimail() {
        let file = format!(
            "plimail_app = \"mail\"\n{BOTH_APPS}\n[[apps]]\nid = \"mail\"\npayload = \"plimail\"\n\
             [apps.fcm]\nservice_account_file = \"/f.json\"\n"
        );
        let instances = instances();
        let vars = [
            URL,
            KEYS,
            ("RELAY_APPS_FILE", APPS_FILE),
            ("RELAY_INSTANCES", instances.as_str()),
        ];
        let config = config_with(&vars, &file).unwrap();
        assert_eq!(config.apps.len(), 2, "no env app without APNS_*/FCM_* variables");
        assert_eq!(config.plimail.unwrap().app, "mail");
        // Un fichier sans application et sans variables : rien à servir.
        let empty = [URL, KEYS, ("RELAY_APPS_FILE", APPS_FILE)];
        assert!(config_with(&empty, "").is_err());
    }

    #[test]
    fn les_variables_peuvent_nommer_leur_application_et_les_passerelles_de_test() {
        let vars = [
            URL,
            KEYS,
            ("RELAY_ENV_APP", "other"),
            ("FCM_SERVICE_ACCOUNT_FILE", "/f.json"),
            ("FCM_URL", "http://127.0.0.1:9000"),
        ];
        let config = config(&vars).unwrap();
        assert_eq!(config.apps[0].id, "other");
        assert_eq!(config.apps[0].payload, PayloadStyle::DumbMonit);
        let fcm = config.apps[0].fcm.as_ref().unwrap();
        assert_eq!(fcm.base_url.as_deref(), Some("http://127.0.0.1:9000"));
        // Les deux noms de la clé APNs doivent dire la même chose.
        let both = [
            URL,
            KEYS,
            ("APNS_KEY_FILE", "/a.p8"),
            ("APNS_KEY_PATH", "/b.p8"),
            ("APNS_KEY_ID", "K"),
            ("APNS_TEAM_ID", "T"),
        ];
        assert!(config(&both).err().unwrap().to_string().contains("disagree"));
        // Une autre application que DumbMonit n'a pas d'identifiant iOS par défaut.
        let no_topic = [
            URL,
            KEYS,
            ("RELAY_ENV_APP", "other"),
            ("APNS_KEY_PATH", "/a.p8"),
            ("APNS_KEY_ID", "K"),
            ("APNS_TEAM_ID", "T"),
        ];
        assert!(config(&no_topic).is_err());
    }
}
