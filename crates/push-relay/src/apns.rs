//! Remise des messages à Apple Push Notification service (APNs, HTTP/2).
//!
//! Comme pour FCM, le message Web Push reste chiffré de bout en bout : le relais
//! le glisse tel quel dans la charge utile, sous la clé qu'attend l'application
//! ([`PayloadStyle`]) : `dm.enc` (base64) pour DumbMonit, `p` (base64url) pour
//! Plimail. Le texte visible est générique ; une Notification Service
//! Extension de l'application (`mutable-content`) déchiffre le corps
//! (`aes128gcm`, RFC 8291, avec la clé du téléphone) et remplace ce texte.
//!
//! L'authentification est celle par jeton : un JWT ES256 signé avec la clé
//! `.p8` du compte développeur (identifiant de clé et d'équipe), gardé en cache
//! une quarantaine de minutes (Apple refuse un jeton de plus d'une heure, et
//! un renouvellement plus d'une fois par vingt minutes).

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::apps::PayloadStyle;
use crate::fcm::{Outgoing, PushSender, SendError, secure_or_loopback};

/// Taille maximale de la charge utile d'une notification APNs.
pub const APNS_PAYLOAD_MAX: usize = 4096;
/// Identifiant de l'application iOS DumbMonit, `apns-topic` par défaut.
pub const DEFAULT_TOPIC: &str = "io.selfhostr.dumbmonit";
pub const HOST_PRODUCTION: &str = "https://api.push.apple.com";
pub const HOST_SANDBOX: &str = "https://api.sandbox.push.apple.com";
/// Durée de vie du jeton d'authentification en cache (comme Plimail : 40 min).
const TOKEN_LIFETIME: Duration = Duration::from_secs(40 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// Longueur maximale d'un jeton d'appareil (aujourd'hui 64 caractères hexadécimaux).
pub const MAX_DEVICE_TOKEN_LEN: usize = 200;
/// Titre affiché par une notification Plimail si l'extension échoue.
const PLIMAIL_TITLE: &str = "New mail";

/// Réglages APNs d'une application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApnsSettings {
    /// Clé privée `.p8` (`APNS_KEY_PATH` ou `APNS_KEY_FILE`, `key_file`).
    pub key_path: std::path::PathBuf,
    /// Identifiant de la clé (10 caractères).
    pub key_id: String,
    /// Identifiant d'équipe (10 caractères).
    pub team_id: String,
    /// Passerelle de développement par défaut (`APNS_SANDBOX`). Un
    /// enregistrement Plimail choisit la sienne (`sandbox` à l'inscription).
    pub sandbox: bool,
    /// Identifiant de l'application (`APNS_TOPIC` ou `APNS_BUNDLE_ID`, `topic`).
    pub topic: String,
    /// Remplace `https://api.push.apple.com` (`APNS_URL`, tests).
    pub production_url: Option<String>,
    /// Remplace `https://api.sandbox.push.apple.com` (`APNS_SANDBOX_URL`, tests).
    pub sandbox_url: Option<String>,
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

/// Charge utile envoyée à APNs, selon l'application.
pub fn payload(style: PayloadStyle, body: &[u8]) -> Value {
    match style {
        PayloadStyle::DumbMonit => dumbmonit_payload(&STANDARD.encode(body)),
        PayloadStyle::Plimail => plimail_payload(body),
    }
}

/// Charge utile DumbMonit.
///
/// Le texte d'alerte est générique. `dm.enc` porte le corps Web Push chiffré,
/// `dm.enc_hdr` les en-têtes dont l'extension a besoin pour le déchiffrer. Si
/// le tout dépasse 4 Ko, il part sans `enc` : la notification reste affichée
/// avec son texte générique.
pub fn dumbmonit_payload(body_b64: &str) -> Value {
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

/// Charge utile Plimail, identique à `apnsPayload` (`providers/apns.ts`) : les
/// routes Plimail bornent le corps à 3000 octets, ce qui tient dans 4 Ko.
pub fn plimail_payload(body: &[u8]) -> Value {
    json!({
        "aps": { "alert": { "title": PLIMAIL_TITLE }, "mutable-content": 1 },
        "p": URL_SAFE_NO_PAD.encode(body),
    })
}

/// Priorité APNs : 10 remet tout de suite, 5 tient compte de la batterie.
pub fn priority(urgency: &str) -> &'static str {
    if matches!(urgency, "very-low" | "low") { "5" } else { "10" }
}

/// `apns-expiration` : une date absolue ; un TTL de 0 donne « 0 », qui veut
/// dire « maintenant ou jamais », ce que demande `TTL: 0`.
pub fn expiration(now_secs: u64, ttl_secs: u64) -> String {
    if ttl_secs == 0 { "0".to_string() } else { (now_secs + ttl_secs).to_string() }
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
    let throttled = status == 429 || reason == "TooManyRequests";
    let unavailable = SendError::Unavailable { retry_after: delay, throttled };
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

/// Client APNs réel, pour une application.
pub struct ApnsHttp {
    http: reqwest::Client,
    /// Client HTTP/2 en clair (« prior knowledge ») pour une passerelle
    /// `http://` : les faux APNs des tests. Jamais utilisé avec Apple.
    h2c: Option<reqwest::Client>,
    style: PayloadStyle,
    production: String,
    sandbox: String,
    default_sandbox: bool,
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
            .field("production", &self.production)
            .field("sandbox", &self.sandbox)
            .field("default_sandbox", &self.default_sandbox)
            .field("topic", &self.topic)
            .field("team_id", &self.team_id)
            .field("key_id", &self.key_id)
            .field("style", &self.style)
            .finish_non_exhaustive()
    }
}

impl ApnsHttp {
    /// Lit la clé `.p8`.
    pub fn from_settings(
        http: reqwest::Client,
        settings: &ApnsSettings,
        style: PayloadStyle,
    ) -> Result<Self> {
        let raw = std::fs::read(&settings.key_path).with_context(|| {
            format!("reading the APNs key {}", display_path(&settings.key_path))
        })?;
        Self::new(http, settings, &raw, style)
    }

    fn new(
        http: reqwest::Client,
        settings: &ApnsSettings,
        pem: &[u8],
        style: PayloadStyle,
    ) -> Result<Self> {
        if settings.key_id.is_empty() || settings.team_id.is_empty() || settings.topic.is_empty() {
            bail!("APNs needs a key id, a team id and a topic");
        }
        let key = EncodingKey::from_ec_pem(pem)
            .context("the APNs key is not a valid EC private key in PEM (.p8)")?;
        let production =
            settings.production_url.as_deref().unwrap_or(HOST_PRODUCTION).trim_end_matches('/');
        let sandbox = settings.sandbox_url.as_deref().unwrap_or(HOST_SANDBOX).trim_end_matches('/');
        for base in [production, sandbox] {
            if !secure_or_loopback(base) {
                bail!("the APNs gateway {base:?} must be an https:// URL");
            }
        }
        let cleartext = [production, sandbox].iter().any(|base| base.starts_with("http://"));
        let h2c = if cleartext {
            let client = reqwest::Client::builder()
                .http2_prior_knowledge()
                .connect_timeout(Duration::from_secs(10))
                .build()
                .context("building the cleartext HTTP/2 client")?;
            Some(client)
        } else {
            None
        };
        Ok(Self {
            http,
            h2c,
            style,
            production: production.to_string(),
            sandbox: sandbox.to_string(),
            default_sandbox: settings.sandbox,
            topic: settings.topic.clone(),
            team_id: settings.team_id.clone(),
            key_id: settings.key_id.clone(),
            key,
            token: Mutex::new(None),
        })
    }

    /// Passerelle d'un message : celle de l'enregistrement, sinon celle de
    /// l'application.
    fn base(&self, message: &Outgoing<'_>) -> &str {
        let sandbox = message.sandbox.unwrap_or(self.default_sandbox);
        if sandbox { &self.sandbox } else { &self.production }
    }

    fn client_for(&self, base: &str) -> &reqwest::Client {
        match &self.h2c {
            Some(h2c) if base.starts_with("http://") => h2c,
            _ => &self.http,
        }
    }

    /// Jeton d'authentification en cache, renouvelé après 40 minutes.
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
        let base = self.base(message);
        let mut request = self
            .client_for(base)
            .post(format!("{base}/3/device/{}", message.token))
            .bearer_auth(auth)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", priority(message.urgency))
            .header("apns-expiration", expiration(now, message.ttl_secs));
        if let Some(topic) = message.topic {
            request = request.header("apns-collapse-id", topic);
        }
        let response = request.json(body).timeout(SEND_TIMEOUT).send().await.map_err(|error| {
            tracing::warn!("APNs unreachable: {}", error.without_url());
            (0, SendError::unavailable())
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
            return Err((
                status,
                SendError::Unavailable { retry_after: Some(1), throttled: false },
            ));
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
        let body = payload(self.style, message.body);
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
        let value = payload(PayloadStyle::DumbMonit, &[0, 1, 2]);
        assert_eq!(value["aps"]["alert"]["title"], "DumbMonit");
        assert_eq!(value["aps"]["alert"]["body"], "New alert");
        assert_eq!(value["aps"]["mutable-content"], 1);
        assert_eq!(value["aps"]["sound"], "default");
        assert_eq!(value["dm"]["enc"], "AAEC");
        assert_eq!(value["dm"]["enc_hdr"]["Content-Encoding"], "aes128gcm");
    }

    /// Même charge que `apnsPayload` de Plimail (apns.test.ts).
    #[test]
    fn la_charge_plimail_porte_p_en_base64url() {
        let value = payload(PayloadStyle::Plimail, &[0xfb, 0xff, 0x01]);
        let aps = json!({ "alert": { "title": "New mail" }, "mutable-content": 1 });
        assert_eq!(value, json!({ "aps": aps, "p": "-_8B" }));
        // Le plus gros corps accepté par les routes Plimail tient dans 4 Ko (size.test.ts).
        let largest = payload(PayloadStyle::Plimail, &[0xab; 3000]);
        assert!(largest.to_string().len() <= APNS_PAYLOAD_MAX);
    }

    #[test]
    fn une_charge_trop_grande_part_sans_le_corps_chiffre() {
        // Un corps Web Push de 4096 octets fait ~5460 caractères en base64.
        let big = "A".repeat(5460);
        let value = dumbmonit_payload(&big);
        assert!(value["dm"].get("enc").is_none());
        assert_eq!(value["aps"]["alert"]["body"], "New alert");
        assert!(value.to_string().len() <= APNS_PAYLOAD_MAX);
        // Un corps qui tient garde son `enc` et reste sous la limite.
        let ok = "A".repeat(3000);
        let value = dumbmonit_payload(&ok);
        assert_eq!(value["dm"]["enc"], ok.as_str());
        assert!(value.to_string().len() <= APNS_PAYLOAD_MAX);
    }

    #[test]
    fn la_priorite_suit_l_urgence_et_un_ttl_nul_expire_tout_de_suite() {
        assert_eq!(priority("high"), "10");
        assert_eq!(priority("normal"), "10");
        assert_eq!(priority("low"), "5");
        assert_eq!(priority("very-low"), "5");
        assert_eq!(expiration(1_800_000_000, 3600), "1800003600");
        assert_eq!(expiration(1_800_000_000, 0), "0");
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
        assert_eq!(
            classify(429, busy, Some("30")),
            SendError::Unavailable { retry_after: Some(30), throttled: true }
        );
        assert_eq!(
            classify(503, r#"{"reason":"ServiceUnavailable"}"#, None),
            SendError::unavailable()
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

    fn settings() -> ApnsSettings {
        ApnsSettings {
            key_path: "unused.p8".into(),
            key_id: "KEYID12345".into(),
            team_id: "TEAMID1234".into(),
            sandbox: true,
            topic: DEFAULT_TOPIC.into(),
            production_url: None,
            sandbox_url: None,
        }
    }

    #[test]
    fn une_cle_invalide_ou_des_reglages_vides_sont_refuses() {
        let http = reqwest::Client::new();
        let style = PayloadStyle::DumbMonit;
        assert!(ApnsHttp::new(http.clone(), &settings(), b"not a key", style).is_err());
        let empty = ApnsSettings { team_id: String::new(), ..settings() };
        assert!(ApnsHttp::new(http, &empty, b"not a key", style).is_err());
    }
}
