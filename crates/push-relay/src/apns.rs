//! Remise des messages à Apple Push Notification service (APNs, HTTP/2).
//!
//! Comme pour FCM, le message Web Push reste chiffré de bout en bout : le relais
//! le glisse tel quel, en base64, dans la clé `dm.enc` de la charge utile. Le
//! texte visible (« New alert ») est générique ; une Notification Service
//! Extension de l'application (`mutable-content`) déchiffre `dm.enc`
//! (`aes128gcm`, RFC 8291, avec la clé du téléphone) et remplace ce texte.
//!
//! L'authentification est celle par jeton : un JWT ES256 signé avec la clé
//! `.p8` du compte développeur (identifiant de clé et d'équipe), gardé en cache
//! une cinquantaine de minutes (Apple refuse un jeton de plus d'une heure, et
//! un renouvellement plus d'une fois par vingt minutes).

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::fcm::{DEFAULT_RETRY_AFTER_SECS, Outgoing, PushSender, SendError};

/// Taille maximale de la charge utile d'une notification APNs.
pub const APNS_PAYLOAD_MAX: usize = 4096;
/// Identifiant de l'application iOS, `apns-topic` par défaut.
pub const DEFAULT_TOPIC: &str = "io.selfhostr.dumbmonit";
const HOST_PRODUCTION: &str = "https://api.push.apple.com";
const HOST_SANDBOX: &str = "https://api.sandbox.push.apple.com";
/// Durée de vie du jeton d'authentification en cache.
const TOKEN_LIFETIME: Duration = Duration::from_secs(50 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// Longueur maximale d'un jeton d'appareil (aujourd'hui 64 caractères hexadécimaux).
pub const MAX_DEVICE_TOKEN_LEN: usize = 200;

/// Réglages d'APNs, lus dans l'environnement.
#[derive(Debug, Clone)]
pub struct ApnsSettings {
    /// `APNS_KEY_PATH` : clé privée `.p8`.
    pub key_path: std::path::PathBuf,
    /// `APNS_KEY_ID` : identifiant de la clé (10 caractères).
    pub key_id: String,
    /// `APNS_TEAM_ID` : identifiant d'équipe (10 caractères).
    pub team_id: String,
    /// `APNS_SANDBOX` : serveur de développement d'Apple.
    pub sandbox: bool,
    /// `APNS_TOPIC` : identifiant de l'application.
    pub topic: String,
}

/// Jeton d'appareil plausible : hexadécimal, longueur bornée.
pub fn valid_device_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_DEVICE_TOKEN_LEN
        && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Revendications du jeton d'authentification : l'équipe et l'heure d'émission.
pub fn claims(team_id: &str, issued_at: u64) -> Value {
    json!({ "iss": team_id, "iat": issued_at })
}

/// Charge utile envoyée à APNs.
///
/// Le texte d'alerte est générique. `dm.enc` porte le corps Web Push chiffré,
/// `dm.enc_hdr` les en-têtes dont l'extension a besoin pour le déchiffrer. Si
/// le tout dépasse 4 Ko, il part sans `enc` : la notification reste affichée
/// avec son texte générique.
pub fn payload(body_b64: &str) -> Value {
    let build = |dm: Value| {
        json!({
            "aps": {
                "alert": { "title": "DumbMonit", "body": "New alert" },
                "mutable-content": 1,
                "sound": "default",
            },
            "dm": dm,
        })
    };
    let full = build(json!({ "enc": body_b64, "enc_hdr": { "Content-Encoding": "aes128gcm" } }));
    if full.to_string().len() <= APNS_PAYLOAD_MAX { full } else { build(json!({})) }
}

/// Priorité APNs : 10 remet tout de suite, 5 tient compte de la batterie.
pub fn priority(urgency: &str) -> &'static str {
    if matches!(urgency, "very-low" | "low") { "5" } else { "10" }
}

/// Traduit une réponse d'erreur d'APNs (`{"reason": "..."}`).
///
/// Jeton d'appareil inconnu (`BadDeviceToken`, `Unregistered`, `410`) ou émis
/// pour une autre application (`DeviceTokenNotForTopic`) : il ne servira plus,
/// `Gone`. Quota (429) et pannes (5xx) sont passagers. Un jeton d'authentification
/// refusé (`403`) est un problème du relais, pas du téléphone.
pub fn classify(status: u16, body: &str, retry_after: Option<&str>) -> SendError {
    let reason = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("reason").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let delay = retry_after.and_then(|value| value.trim().parse::<u64>().ok());
    let unavailable = SendError::Unavailable {
        retry_after: delay.unwrap_or(DEFAULT_RETRY_AFTER_SECS).clamp(1, 3600),
    };
    match (status, reason.as_str()) {
        (410, _) | (_, "BadDeviceToken" | "Unregistered" | "DeviceTokenNotForTopic") => {
            SendError::Gone
        }
        (403, _)
        | (_, "InvalidProviderToken" | "ExpiredProviderToken" | "MissingProviderToken") => {
            SendError::Internal
        }
        (429 | 500..=599, _) | (_, "TooManyRequests" | "ServiceUnavailable" | "Shutdown") => {
            unavailable
        }
        _ => SendError::Rejected,
    }
}

struct AuthToken {
    value: String,
    issued: Instant,
}

/// Client APNs réel.
pub struct ApnsHttp {
    http: reqwest::Client,
    base: String,
    topic: String,
    team_id: String,
    key_id: String,
    key: EncodingKey,
    token: Mutex<Option<AuthToken>>,
}

impl std::fmt::Debug for ApnsHttp {
    // Ni la clé privée ni le jeton d'authentification.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsHttp")
            .field("base", &self.base)
            .field("topic", &self.topic)
            .field("team_id", &self.team_id)
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl ApnsHttp {
    /// Lit la clé `.p8` (`APNS_KEY_PATH`).
    pub fn from_settings(http: reqwest::Client, settings: &ApnsSettings) -> Result<Self> {
        let raw = std::fs::read(&settings.key_path).with_context(|| {
            format!("reading the APNs key {}", display_path(&settings.key_path))
        })?;
        Self::new(http, settings, &raw)
    }

    fn new(http: reqwest::Client, settings: &ApnsSettings, pem: &[u8]) -> Result<Self> {
        if settings.key_id.is_empty() || settings.team_id.is_empty() || settings.topic.is_empty() {
            bail!("APNs needs a key id, a team id and a topic");
        }
        let key = EncodingKey::from_ec_pem(pem)
            .context("the APNs key is not a valid EC private key in PEM (.p8)")?;
        let base = if settings.sandbox { HOST_SANDBOX } else { HOST_PRODUCTION };
        Ok(Self {
            http,
            base: base.to_string(),
            topic: settings.topic.clone(),
            team_id: settings.team_id.clone(),
            key_id: settings.key_id.clone(),
            key,
            token: Mutex::new(None),
        })
    }

    /// Jeton d'authentification en cache, renouvelé après ~50 minutes.
    async fn auth_token(&self) -> Result<String, SendError> {
        let mut cached = self.token.lock().await;
        if let Some(token) = cached.as_ref()
            && token.issued.elapsed() < TOKEN_LIFETIME
        {
            return Ok(token.value.clone());
        }
        let value = self.sign().map_err(|error| {
            tracing::error!("cannot sign the APNs token: {error:#}");
            SendError::Internal
        })?;
        *cached = Some(AuthToken { value: value.clone(), issued: Instant::now() });
        Ok(value)
    }

    async fn forget_token(&self) {
        *self.token.lock().await = None;
    }

    fn sign(&self) -> Result<String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock before 1970")?
            .as_secs();
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.key_id.clone());
        jsonwebtoken::encode(&header, &claims(&self.team_id, now), &self.key)
            .context("signing the APNs token")
    }

    async fn post(
        &self,
        auth: &str,
        message: &Outgoing<'_>,
        body: &Value,
    ) -> Result<(), (u16, SendError)> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        // `apns-expiration` est une date absolue ; 0 voudrait dire « ne pas conserver ».
        let expiration = now + message.ttl_secs;
        let response = self
            .http
            .post(format!("{}/3/device/{}", self.base, message.token))
            .bearer_auth(auth)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", priority(message.urgency))
            .header("apns-expiration", expiration.to_string())
            .json(body)
            .timeout(SEND_TIMEOUT)
            .send()
            .await
            .map_err(|error| {
                tracing::warn!("APNs unreachable: {}", error.without_url());
                (0, SendError::Unavailable { retry_after: DEFAULT_RETRY_AFTER_SECS })
            })?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            return Ok(());
        }
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let detail = response.text().await.unwrap_or_default();
        // Un jeton d'authentification expiré se renouvelle, il ne dit rien du téléphone.
        if status == 403 && detail.contains("ExpiredProviderToken") {
            return Err((status, SendError::Unavailable { retry_after: 1 }));
        }
        Err((status, classify(status, &detail, retry_after.as_deref())))
    }
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

#[async_trait]
impl PushSender for ApnsHttp {
    async fn send(&self, message: &Outgoing<'_>) -> Result<(), SendError> {
        let body = payload(message.body_b64);
        let auth = self.auth_token().await?;
        match self.post(&auth, message, &body).await {
            Ok(()) => Ok(()),
            // Jeton d'authentification expiré avant notre horloge : un seul nouvel essai.
            Err((403, SendError::Unavailable { .. })) => {
                self.forget_token().await;
                let auth = self.auth_token().await?;
                self.post(&auth, message, &body).await.map_err(|(status, error)| {
                    tracing::warn!(status, ?error, "APNs refused the message after a refresh");
                    error
                })
            }
            Err((status, error)) => {
                // Le statut et la classe d'erreur seulement : ni jeton ni corps.
                tracing::warn!(status, ?error, "APNs refused the message");
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_revendications_sont_l_equipe_et_l_heure() {
        let claims = claims("TEAM123456", 1_800_000_000);
        assert_eq!(claims, json!({ "iss": "TEAM123456", "iat": 1_800_000_000u64 }));
    }

    #[test]
    fn la_charge_utile_porte_le_texte_generique_et_le_corps_chiffre() {
        let value = payload("AAEC");
        assert_eq!(value["aps"]["alert"]["title"], "DumbMonit");
        assert_eq!(value["aps"]["alert"]["body"], "New alert");
        assert_eq!(value["aps"]["mutable-content"], 1);
        assert_eq!(value["aps"]["sound"], "default");
        assert_eq!(value["dm"]["enc"], "AAEC");
        assert_eq!(value["dm"]["enc_hdr"]["Content-Encoding"], "aes128gcm");
    }

    #[test]
    fn une_charge_trop_grande_part_sans_le_corps_chiffre() {
        // Un corps Web Push de 4096 octets fait ~5460 caractères en base64.
        let big = "A".repeat(5460);
        let value = payload(&big);
        assert!(value["dm"].get("enc").is_none());
        assert_eq!(value["aps"]["alert"]["body"], "New alert");
        assert!(value.to_string().len() <= APNS_PAYLOAD_MAX);
        // Un corps qui tient garde son `enc` et reste sous la limite.
        let ok = "A".repeat(3000);
        let value = payload(&ok);
        assert_eq!(value["dm"]["enc"], ok.as_str());
        assert!(value.to_string().len() <= APNS_PAYLOAD_MAX);
    }

    #[test]
    fn la_priorite_suit_l_urgence() {
        assert_eq!(priority("high"), "10");
        assert_eq!(priority("normal"), "10");
        assert_eq!(priority("low"), "5");
        assert_eq!(priority("very-low"), "5");
    }

    #[test]
    fn un_jeton_mort_donne_gone() {
        let bad = r#"{"reason":"BadDeviceToken"}"#;
        assert_eq!(classify(400, bad, None), SendError::Gone);
        assert_eq!(classify(410, r#"{"reason":"Unregistered"}"#, None), SendError::Gone);
        assert_eq!(classify(410, "", None), SendError::Gone);
        let topic = r#"{"reason":"DeviceTokenNotForTopic"}"#;
        assert_eq!(classify(400, topic, None), SendError::Gone);
    }

    #[test]
    fn nos_identifiants_refuses_sont_une_erreur_interne() {
        let invalid = r#"{"reason":"InvalidProviderToken"}"#;
        assert_eq!(classify(403, invalid, None), SendError::Internal);
        assert_eq!(classify(403, "", None), SendError::Internal);
    }

    #[test]
    fn quota_et_pannes_donnent_un_delai_le_reste_est_un_refus() {
        let busy = r#"{"reason":"TooManyRequests"}"#;
        assert_eq!(classify(429, busy, Some("30")), SendError::Unavailable { retry_after: 30 });
        assert_eq!(
            classify(503, r#"{"reason":"ServiceUnavailable"}"#, None),
            SendError::Unavailable { retry_after: DEFAULT_RETRY_AFTER_SECS }
        );
        assert_eq!(classify(413, r#"{"reason":"PayloadTooLarge"}"#, None), SendError::Rejected);
        assert_eq!(classify(400, r#"{"reason":"BadTopic"}"#, None), SendError::Rejected);
        assert_eq!(classify(400, "not json", None), SendError::Rejected);
    }

    #[test]
    fn les_jetons_d_appareil_sont_hexadecimaux() {
        assert!(valid_device_token(&"ab12".repeat(16)));
        assert!(!valid_device_token(""));
        assert!(!valid_device_token("not hex"));
        assert!(!valid_device_token(&"a".repeat(MAX_DEVICE_TOKEN_LEN + 1)));
    }

    #[test]
    fn une_cle_invalide_ou_des_reglages_vides_sont_refuses() {
        let settings = ApnsSettings {
            key_path: "unused.p8".into(),
            key_id: "KEYID12345".into(),
            team_id: "TEAMID1234".into(),
            sandbox: true,
            topic: DEFAULT_TOPIC.into(),
        };
        let http = reqwest::Client::new();
        assert!(ApnsHttp::new(http.clone(), &settings, b"not a key").is_err());
        let empty = ApnsSettings { team_id: String::new(), ..settings };
        assert!(ApnsHttp::new(http, &empty, b"not a key").is_err());
    }
}
