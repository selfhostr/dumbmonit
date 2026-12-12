//! Configuration, lue dans l'environnement au démarrage.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use axum::http::HeaderName;
use reqwest::Url;

use crate::apns::{ApnsSettings, DEFAULT_TOPIC};
use crate::routes::Limits;
use crate::seal::Sealer;

pub struct Config {
    /// `RELAY_LISTEN`, `0.0.0.0:8080` par défaut.
    pub listen: SocketAddr,
    /// `RELAY_PUBLIC_URL` : adresse publique du relais, base des adresses
    /// d'abonnement et audience VAPID attendue.
    pub public_url: Url,
    /// `RELAY_SEAL_KEYS`.
    pub sealer: Sealer,
    /// `FCM_SERVICE_ACCOUNT_FILE` ; sans lui, l'envoi répond 503.
    pub fcm_service_account_file: Option<PathBuf>,
    /// `APNS_KEY_PATH`, `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_SANDBOX` (et
    /// `APNS_TOPIC`) ; sans eux, l'envoi vers un iPhone répond 503.
    pub apns: Option<ApnsSettings>,
    /// `RELAY_CLIENT_IP_HEADER` : en-tête posé par le mandataire inverse.
    pub client_ip_header: Option<HeaderName>,
    /// `RELAY_RATE_REGISTER_PER_IP`, `RELAY_RATE_PUSH_PER_IP`,
    /// `RELAY_RATE_PUSH_PER_ENDPOINT` (par minute, 0 = sans limite).
    pub limits: Limits,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Lecture depuis une fonction quelconque, pour les tests.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let value = |name: &str| get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());

        let raw = value("RELAY_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let listen = raw.parse::<SocketAddr>().with_context(|| format!("RELAY_LISTEN {raw:?}"))?;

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

        let Some(keys) = get("RELAY_SEAL_KEYS") else {
            bail!("RELAY_SEAL_KEYS is required (kid:base64key, newest first)");
        };
        let sealer = Sealer::parse(&keys).map_err(anyhow::Error::msg)?;

        let client_ip_header = value("RELAY_CLIENT_IP_HEADER")
            .map(|name| HeaderName::from_bytes(name.to_ascii_lowercase().as_bytes()))
            .transpose()
            .context("RELAY_CLIENT_IP_HEADER is not a valid header name")?;

        let defaults = Limits::default();
        let rate = |name: &str, default: u32| -> Result<u32> {
            match value(name) {
                None => Ok(default),
                Some(raw) => raw.parse::<u32>().with_context(|| format!("{name} must be a number")),
            }
        };
        let limits = Limits {
            register_per_ip: rate("RELAY_RATE_REGISTER_PER_IP", defaults.register_per_ip)?,
            push_per_ip: rate("RELAY_RATE_PUSH_PER_IP", defaults.push_per_ip)?,
            push_per_endpoint: rate("RELAY_RATE_PUSH_PER_ENDPOINT", defaults.push_per_endpoint)?,
        };

        let apns = match value("APNS_KEY_PATH") {
            None => None,
            Some(path) => {
                let Some(key_id) = value("APNS_KEY_ID") else {
                    bail!("APNS_KEY_ID is required when APNS_KEY_PATH is set");
                };
                let Some(team_id) = value("APNS_TEAM_ID") else {
                    bail!("APNS_TEAM_ID is required when APNS_KEY_PATH is set");
                };
                let sandbox = match value("APNS_SANDBOX").as_deref() {
                    None => false,
                    Some(raw) => match raw.to_ascii_lowercase().as_str() {
                        "1" | "true" | "yes" | "on" => true,
                        "0" | "false" | "no" | "off" => false,
                        _ => bail!("APNS_SANDBOX must be true or false"),
                    },
                };
                let topic = value("APNS_TOPIC").unwrap_or_else(|| DEFAULT_TOPIC.to_string());
                let key_path = PathBuf::from(path);
                Some(ApnsSettings { key_path, key_id, team_id, sandbox, topic })
            }
        };

        Ok(Self {
            listen,
            public_url,
            sealer,
            fcm_service_account_file: value("FCM_SERVICE_ACCOUNT_FILE").map(PathBuf::from),
            apns,
            client_ip_header,
            limits,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<Config> {
        let vars: HashMap<&str, &str> = vars.iter().copied().collect();
        Config::from_lookup(|name| vars.get(name).map(|value| value.to_string()))
    }

    const URL: (&str, &str) = ("RELAY_PUBLIC_URL", "https://push.example.org");
    const KEY: &str = "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const KEYS: (&str, &str) = ("RELAY_SEAL_KEYS", KEY);

    #[test]
    fn le_minimum_suffit() {
        let config = config(&[URL, KEYS]).unwrap();
        assert_eq!(config.listen.port(), 8080);
        assert!(config.fcm_service_account_file.is_none());
        assert!(config.apns.is_none());
        assert_eq!(config.limits.register_per_ip, Limits::default().register_per_ip);
    }

    #[test]
    fn apns_se_configure_par_cle_identifiants_et_bac_a_sable() {
        let key = ("APNS_KEY_PATH", "/run/secrets/AuthKey.p8");
        let ids = [key, ("APNS_KEY_ID", "KEYID12345"), ("APNS_TEAM_ID", "TEAMID1234")];
        let vars: Vec<_> = [URL, KEYS].into_iter().chain(ids).collect();
        let apns = config(&vars).unwrap().apns.unwrap();
        assert_eq!(apns.key_id, "KEYID12345");
        assert_eq!(apns.team_id, "TEAMID1234");
        assert_eq!(apns.topic, "io.selfhostr.dumbmonit");
        assert!(!apns.sandbox, "production by default");

        let sandbox: Vec<_> = vars.iter().copied().chain([("APNS_SANDBOX", "true")]).collect();
        assert!(config(&sandbox).unwrap().apns.unwrap().sandbox);
        let bad: Vec<_> = vars.iter().copied().chain([("APNS_SANDBOX", "maybe")]).collect();
        assert!(config(&bad).is_err());
        // La clé sans ses identifiants arrête le démarrage.
        assert!(config(&[URL, KEYS, key]).is_err());
    }

    #[test]
    fn les_reglages_invalides_arretent_le_demarrage() {
        assert!(config(&[KEYS]).is_err(), "public URL required");
        assert!(config(&[URL]).is_err(), "seal keys required");
        assert!(config(&[("RELAY_PUBLIC_URL", "ftp://push.example.org"), KEYS]).is_err());
        assert!(config(&[("RELAY_PUBLIC_URL", "https://a:b@push.example.org"), KEYS]).is_err());
        assert!(config(&[URL, KEYS, ("RELAY_RATE_PUSH_PER_IP", "many")]).is_err());
        assert!(config(&[URL, KEYS, ("RELAY_CLIENT_IP_HEADER", "bad header")]).is_err());
        let proxied = config(&[URL, KEYS, ("RELAY_CLIENT_IP_HEADER", "X-Forwarded-For")]);
        assert_eq!(proxied.unwrap().client_ip_header.unwrap().as_str(), "x-forwarded-for");
    }
}
