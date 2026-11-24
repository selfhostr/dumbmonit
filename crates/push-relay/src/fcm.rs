//! Remise des messages à Firebase Cloud Messaging (API HTTP v1).
//!
//! Le message Web Push reste chiffré de bout en bout : le relais le transmet
//! tel quel, en base64, dans un message « data » que seule l'application sait
//! déchiffrer (RFC 8291, avec la clé du téléphone). FCM ne voit qu'un blob.
//!
//! L'authentification passe par un compte de service Google : une assertion
//! RS256 signée avec sa clé privée est échangée contre un jeton d'accès OAuth2
//! d'une heure, gardé en mémoire jusqu'à son expiration.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

/// Taille maximale des données d'un message FCM (clés et valeurs comprises).
pub const FCM_DATA_MAX: usize = 4096;
/// Durée de conservation maximale acceptée par FCM (28 jours).
pub const FCM_TTL_MAX_SECS: u64 = 28 * 86_400;
/// Délai proposé au serveur quand FCM ne dit pas quand réessayer.
pub const DEFAULT_RETRY_AFTER_SECS: u64 = 60;

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const ASSERTION_LIFETIME_SECS: u64 = 3600;
/// Un jeton d'accès est renouvelé un peu avant son expiration annoncée.
const TOKEN_MARGIN: Duration = Duration::from_secs(120);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);

/// Un message à remettre.
#[derive(Debug, Clone, Copy)]
pub struct Outgoing<'a> {
    /// Jeton FCM du téléphone.
    pub token: &'a str,
    /// Corps Web Push chiffré (`aes128gcm`), en base64 standard.
    pub body_b64: &'a str,
    /// Urgence Web Push (`very-low`, `low`, `normal`, `high`).
    pub urgency: &'a str,
    /// Durée de conservation, en secondes.
    pub ttl_secs: u64,
}

/// Échec d'une remise, déjà traduit en ce que le relais répond au serveur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// Jeton mort ou inconnu : 410, le serveur oublie l'abonnement.
    Gone,
    /// FCM saturé ou indisponible : 502, réessayer après ce délai (secondes).
    Unavailable { retry_after: u64 },
    /// Message refusé par FCM pour une autre raison que le jeton : 400.
    Rejected,
    /// Le relais n'a pas pu s'authentifier auprès de FCM : 502.
    Internal,
}

/// Ce qui remet un message ; un faux le remplace dans les tests.
#[async_trait]
pub trait PushSender: Send + Sync {
    async fn send(&self, message: &Outgoing<'_>) -> Result<(), SendError>;
}

/// Vrai si un corps de `body_len` octets tient, une fois en base64, dans les
/// données d'un message FCM.
pub fn fits(body_len: usize, urgency: &str) -> bool {
    let encoded = body_len.div_ceil(3) * 4;
    // Clés `b` et `u`, et la valeur de l'urgence.
    encoded + 2 + urgency.len() <= FCM_DATA_MAX
}

/// Corps de la requête `messages:send`.
pub fn message_body(message: &Outgoing<'_>) -> Value {
    let priority = if message.urgency == "high" { "HIGH" } else { "NORMAL" };
    json!({
        "message": {
            "token": message.token,
            "data": { "b": message.body_b64, "u": message.urgency },
            "android": {
                "priority": priority,
                "ttl": format!("{}s", message.ttl_secs.min(FCM_TTL_MAX_SECS)),
            },
        }
    })
}

/// Traduit une réponse d'erreur de FCM.
///
/// Un jeton désinscrit (`UNREGISTERED`, 404), émis pour un autre projet
/// (`SENDER_ID_MISMATCH`) ou invalide (`INVALID_ARGUMENT` portant sur
/// `message.token`) ne servira plus jamais : 410. Quota (429) et pannes (5xx)
/// sont passagers : 502 avec `Retry-After`. Le reste est un refus du message.
pub fn classify(status: u16, body: &str, retry_after: Option<&str>) -> SendError {
    let error = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("error").cloned())
        .unwrap_or(Value::Null);
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    let fcm_code = details.iter().find_map(|d| d.get("errorCode").and_then(Value::as_str));
    let token_field = details.iter().any(violates_token);
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default();
    let delay = retry_after.and_then(|value| value.trim().parse::<u64>().ok());
    let unavailable = SendError::Unavailable {
        retry_after: delay.unwrap_or(DEFAULT_RETRY_AFTER_SECS).clamp(1, 3600),
    };

    match (status, fcm_code) {
        (_, Some("UNREGISTERED" | "SENDER_ID_MISMATCH")) | (404, _) => SendError::Gone,
        (400, _) if token_field || message.contains("registration token") => SendError::Gone,
        (429 | 500..=599, _) => unavailable,
        (_, Some("QUOTA_EXCEEDED" | "UNAVAILABLE" | "INTERNAL")) => unavailable,
        (401 | 403, _) | (_, Some("THIRD_PARTY_AUTH_ERROR")) => SendError::Internal,
        _ => SendError::Rejected,
    }
}

/// Vrai si un détail `google.rpc.BadRequest` désigne le jeton du message.
fn violates_token(detail: &Value) -> bool {
    let Some(violations) = detail.get("fieldViolations").and_then(Value::as_array) else {
        return false;
    };
    let mut fields = violations.iter().filter_map(|v| v.get("field").and_then(Value::as_str));
    fields.any(|field| field.contains("token"))
}

/// Compte de service Google, tel que téléchargé depuis la console Firebase.
#[derive(Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key: String,
    #[serde(default)]
    private_key_id: Option<String>,
    #[serde(default)]
    token_uri: Option<String>,
}

struct AccessToken {
    value: String,
    expires_at: Instant,
}

/// Client FCM réel.
pub struct FcmHttp {
    http: reqwest::Client,
    project_id: String,
    client_email: String,
    key_id: Option<String>,
    key: EncodingKey,
    token_uri: String,
    send_url: String,
    token: Mutex<Option<AccessToken>>,
}

impl std::fmt::Debug for FcmHttp {
    // Ni la clé privée ni le jeton d'accès.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FcmHttp")
            .field("project_id", &self.project_id)
            .field("client_email", &self.client_email)
            .finish_non_exhaustive()
    }
}

impl FcmHttp {
    /// Lit le compte de service (`FCM_SERVICE_ACCOUNT_FILE`).
    pub fn from_file(http: reqwest::Client, path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)
            .with_context(|| format!("reading the FCM service account {}", path.display()))?;
        Self::from_json(http, &raw)
    }

    fn from_json(http: reqwest::Client, raw: &[u8]) -> Result<Self> {
        let account: ServiceAccount =
            serde_json::from_slice(raw).context("the FCM service account is not valid JSON")?;
        if account.project_id.is_empty() || account.client_email.is_empty() {
            bail!("the FCM service account has no project_id or client_email");
        }
        let key = EncodingKey::from_rsa_pem(account.private_key.as_bytes())
            .context("the FCM service account private key is not a valid RSA PEM key")?;
        let token_uri = account.token_uri.unwrap_or_else(|| DEFAULT_TOKEN_URI.to_string());
        if !token_uri.starts_with("https://") {
            bail!("the FCM service account token_uri must be an https:// URL");
        }
        let send_url =
            format!("https://fcm.googleapis.com/v1/projects/{}/messages:send", account.project_id);
        Ok(Self {
            http,
            project_id: account.project_id,
            client_email: account.client_email,
            key_id: account.private_key_id,
            key,
            token_uri,
            send_url,
            token: Mutex::new(None),
        })
    }

    /// Jeton d'accès en cache, renouvelé s'il expire bientôt.
    async fn access_token(&self) -> Result<String, SendError> {
        let mut cached = self.token.lock().await;
        if let Some(token) = cached.as_ref()
            && token.expires_at > Instant::now() + TOKEN_MARGIN
        {
            return Ok(token.value.clone());
        }
        let fresh = self.fetch_token().await.map_err(|error| {
            tracing::error!("cannot obtain an FCM access token: {error:#}");
            SendError::Internal
        })?;
        let value = fresh.value.clone();
        *cached = Some(fresh);
        Ok(value)
    }

    async fn forget_token(&self) {
        *self.token.lock().await = None;
    }

    async fn fetch_token(&self) -> Result<AccessToken> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("system clock before 1970")?
            .as_secs();
        let claims = json!({
            "iss": self.client_email,
            "scope": SCOPE,
            "aud": self.token_uri,
            "iat": now,
            "exp": now + ASSERTION_LIFETIME_SECS,
        });
        let mut header = Header::new(Algorithm::RS256);
        header.kid = self.key_id.clone();
        let assertion =
            jsonwebtoken::encode(&header, &claims, &self.key).context("signing the assertion")?;

        let response = self
            .http
            .post(&self.token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .timeout(SEND_TIMEOUT)
            .send()
            .await
            .map_err(|error| anyhow!("token endpoint unreachable: {}", error.without_url()))?;
        let status = response.status();
        if !status.is_success() {
            // Le corps d'erreur de Google ne contient pas de secret, mais il
            // n'apporte rien de plus que le statut dans un journal.
            bail!("token endpoint answered {status}");
        }
        #[derive(Deserialize)]
        struct TokenResponse {
            access_token: String,
            #[serde(default)]
            expires_in: Option<u64>,
        }
        let body: TokenResponse = response.json().await.context("reading the token response")?;
        let lifetime = Duration::from_secs(body.expires_in.unwrap_or(3600));
        Ok(AccessToken { value: body.access_token, expires_at: Instant::now() + lifetime })
    }

    async fn post(&self, access_token: &str, body: &Value) -> Result<(), (u16, SendError)> {
        let response = self
            .http
            .post(&self.send_url)
            .bearer_auth(access_token)
            .json(body)
            .timeout(SEND_TIMEOUT)
            .send()
            .await
            .map_err(|error| {
                tracing::warn!("FCM unreachable: {}", error.without_url());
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
        Err((status, classify(status, &detail, retry_after.as_deref())))
    }
}

#[async_trait]
impl PushSender for FcmHttp {
    async fn send(&self, message: &Outgoing<'_>) -> Result<(), SendError> {
        let body = message_body(message);
        let token = self.access_token().await?;
        match self.post(&token, &body).await {
            Ok(()) => Ok(()),
            // Jeton d'accès révoqué avant son terme : un seul nouvel essai.
            Err((401, _)) => {
                self.forget_token().await;
                let token = self.access_token().await?;
                self.post(&token, &body).await.map_err(|(status, error)| {
                    tracing::warn!(status, "FCM refused the message after a token refresh");
                    error
                })
            }
            Err((status, error)) => {
                // Le statut et la classe d'erreur seulement : ni jeton ni corps.
                tracing::warn!(status, ?error, "FCM refused the message");
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fcm_error(status: &str, code: Option<&str>, field: Option<&str>) -> String {
        let mut details = Vec::new();
        if let Some(code) = code {
            details.push(json!({
                "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                "errorCode": code,
            }));
        }
        if let Some(field) = field {
            details.push(json!({
                "@type": "type.googleapis.com/google.rpc.BadRequest",
                "fieldViolations": [{ "field": field, "description": "Invalid value" }],
            }));
        }
        let error = json!({ "code": 400, "message": "x", "status": status, "details": details });
        json!({ "error": error }).to_string()
    }

    #[test]
    fn un_jeton_mort_donne_410() {
        let unregistered = fcm_error("NOT_FOUND", Some("UNREGISTERED"), None);
        assert_eq!(classify(404, &unregistered, None), SendError::Gone);
        assert_eq!(classify(404, "", None), SendError::Gone);
        let invalid = fcm_error("INVALID_ARGUMENT", None, Some("message.token"));
        assert_eq!(classify(400, &invalid, None), SendError::Gone);
        let mismatch = fcm_error("PERMISSION_DENIED", Some("SENDER_ID_MISMATCH"), None);
        assert_eq!(classify(403, &mismatch, None), SendError::Gone);
    }

    #[test]
    fn un_argument_invalide_hors_jeton_est_un_refus() {
        let other = fcm_error("INVALID_ARGUMENT", Some("INVALID_ARGUMENT"), Some("message.data"));
        assert_eq!(classify(400, &other, None), SendError::Rejected);
        assert_eq!(classify(400, "not json", None), SendError::Rejected);
    }

    #[test]
    fn quota_et_pannes_donnent_un_delai() {
        let quota = fcm_error("RESOURCE_EXHAUSTED", Some("QUOTA_EXCEEDED"), None);
        assert_eq!(classify(429, &quota, Some("30")), SendError::Unavailable { retry_after: 30 });
        assert_eq!(
            classify(503, "", None),
            SendError::Unavailable { retry_after: DEFAULT_RETRY_AFTER_SECS }
        );
        // Une date HTTP n'est pas lue : délai par défaut.
        let date = Some("Wed, 21 Oct 2026 07:28:00 GMT");
        assert_eq!(
            classify(500, "", date),
            SendError::Unavailable { retry_after: DEFAULT_RETRY_AFTER_SECS }
        );
        assert_eq!(classify(503, "", Some("99999")), SendError::Unavailable { retry_after: 3600 });
    }

    #[test]
    fn nos_identifiants_refuses_sont_une_erreur_interne() {
        assert_eq!(classify(401, "", None), SendError::Internal);
        let third = fcm_error("UNAUTHENTICATED", Some("THIRD_PARTY_AUTH_ERROR"), None);
        assert_eq!(classify(401, &third, None), SendError::Internal);
    }

    #[test]
    fn le_message_porte_le_corps_et_la_priorite() {
        let ttl_secs = 90 * 86_400;
        let message = Outgoing { token: "tok", body_b64: "AAEC", urgency: "high", ttl_secs };
        let body = message_body(&message);
        assert_eq!(body["message"]["token"], "tok");
        assert_eq!(body["message"]["data"]["b"], "AAEC");
        assert_eq!(body["message"]["data"]["u"], "high");
        assert_eq!(body["message"]["android"]["priority"], "HIGH");
        assert_eq!(body["message"]["android"]["ttl"], format!("{FCM_TTL_MAX_SECS}s"));
        let normal = message_body(&Outgoing { urgency: "low", ..message });
        assert_eq!(normal["message"]["android"]["priority"], "NORMAL");
    }

    #[test]
    fn la_taille_tient_compte_du_base64() {
        assert!(fits(3000, "high"));
        assert!(!fits(3100, "high"));
        assert!(!fits(4096, "normal"));
    }

    #[test]
    fn un_compte_de_service_invalide_est_refuse() {
        let http = reqwest::Client::new();
        assert!(FcmHttp::from_json(http.clone(), b"{}").is_err());
        let bad_key = json!({
            "project_id": "p", "client_email": "a@p.iam.gserviceaccount.com",
            "private_key": "not a key",
        });
        assert!(FcmHttp::from_json(http, bad_key.to_string().as_bytes()).is_err());
    }
}
