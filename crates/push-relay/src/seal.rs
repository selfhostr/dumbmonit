//! Scellement des adresses d'abonnement.
//!
//! Le relais n'a pas de base de données : tout ce qu'il doit savoir d'un
//! abonnement (le jeton FCM du téléphone et la clé VAPID du serveur DumbMonit
//! autorisé à y écrire) voyage dans l'adresse elle-même, chiffrée et
//! authentifiée par AES-256-GCM. Le serveur DumbMonit stocke cette adresse
//! comme n'importe quel abonnement Web Push, sans pouvoir en lire le contenu.
//!
//! Format (base64url sans remplissage) :
//! `version (1) ‖ longueur de l'identifiant (1) ‖ identifiant de clé ‖ nonce (12)
//! ‖ chiffré et étiquette GCM`.
//!
//! L'identifiant de clé est en clair : c'est ce qui permet la rotation. La
//! première clé de `RELAY_SEAL_KEYS` scelle les nouveaux abonnements ; les
//! suivantes ne servent plus qu'à ouvrir les adresses déjà distribuées. Le
//! modifier ne sert à rien : une autre clé ne passe pas la vérification GCM.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
/// Longueur maximale d'un identifiant de clé.
pub const MAX_KID_LEN: usize = 16;
/// Longueur maximale d'une adresse scellée acceptée en entrée : au-delà, ce
/// n'est pas une adresse émise par ce relais, inutile de la décoder.
pub const MAX_SEALED_LEN: usize = 1500;

/// Plateforme du téléphone : elle décide du service de remise (FCM ou APNs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    /// Jeton FCM. Valeur par défaut : les adresses émises avant l'arrivée
    /// d'iOS ne portent pas de plateforme et restent valables.
    #[default]
    Android,
    /// Jeton d'appareil APNs (hexadécimal).
    Ios,
}

impl Platform {
    fn is_android(&self) -> bool {
        *self == Platform::Android
    }
}

/// Contenu d'un abonnement : le jeton du téléphone (FCM ou APNs), sa
/// plateforme, la clé publique VAPID du serveur et l'application.
///
/// Texte clair scellé : `{"t": "<jeton>", "v": "<clé VAPID>", "p": "ios",
/// "a": "dumbmonit"}` ; `p` est absent pour Android. `a` manque dans les
/// adresses émises avant le relais multi-applications : elles sont celles de
/// DumbMonit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    #[serde(rename = "t")]
    pub token: String,
    #[serde(rename = "v")]
    pub vapid: String,
    #[serde(rename = "p", default, skip_serializing_if = "Platform::is_android")]
    pub platform: Platform,
    #[serde(rename = "a", default = "dumbmonit_app")]
    pub app: String,
}

fn dumbmonit_app() -> String {
    crate::apps::DUMBMONIT.to_string()
}

/// Jeu de clés de scellement, la plus récente en premier.
pub struct Sealer {
    keys: Vec<(String, Aes256Gcm)>,
}

impl std::fmt::Debug for Sealer {
    // Les clés n'apparaissent jamais, pas même dans une trace de débogage.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kids: Vec<&str> = self.keys.iter().map(|(kid, _)| kid.as_str()).collect();
        f.debug_struct("Sealer").field("kids", &kids).finish_non_exhaustive()
    }
}

impl Sealer {
    /// Lit `RELAY_SEAL_KEYS` : `kid1:clé-base64,kid2:clé-base64`, la plus
    /// récente en premier. Chaque clé fait 32 octets (base64 standard ou
    /// base64url, avec ou sans remplissage).
    pub fn parse(value: &str) -> Result<Self, String> {
        let mut keys: Vec<(String, Aes256Gcm)> = Vec::new();
        for entry in value.split(',').map(str::trim).filter(|entry| !entry.is_empty()) {
            let Some((kid, encoded)) = entry.split_once(':') else {
                return Err("RELAY_SEAL_KEYS entries must look like kid:base64key".into());
            };
            let kid = kid.trim();
            if !valid_kid(kid) {
                return Err(format!(
                    "RELAY_SEAL_KEYS: key id must be 1 to {MAX_KID_LEN} characters among \
                     A-Z a-z 0-9 . _ -"
                ));
            }
            if keys.iter().any(|(known, _)| known == kid) {
                return Err(format!("RELAY_SEAL_KEYS: key id {kid:?} is listed twice"));
            }
            let bytes = decode_any(encoded.trim())
                .ok_or_else(|| format!("RELAY_SEAL_KEYS: key {kid:?} is not valid base64"))?;
            let bytes: [u8; 32] = bytes.try_into().map_err(|bytes: Vec<u8>| {
                format!("RELAY_SEAL_KEYS: key {kid:?} must be 32 bytes, got {}", bytes.len())
            })?;
            let key = Key::<Aes256Gcm>::from(bytes);
            keys.push((kid.to_string(), Aes256Gcm::new(&key)));
        }
        if keys.is_empty() {
            return Err("RELAY_SEAL_KEYS is empty: at least one kid:base64key is required".into());
        }
        Ok(Self { keys })
    }

    /// Identifiant de la clé qui scelle les nouveaux abonnements.
    pub fn current_kid(&self) -> &str {
        &self.keys[0].0
    }

    /// Scelle un abonnement avec la clé la plus récente.
    pub fn seal(&self, subscription: &Subscription) -> String {
        let (kid, cipher) = &self.keys[0];
        let plaintext = serde_json::to_vec(subscription).expect("serializing two strings");
        let nonce_bytes: [u8; NONCE_LEN] = rand::random();
        let nonce = Nonce::from(nonce_bytes);
        let ciphertext =
            cipher.encrypt(&nonce, plaintext.as_slice()).expect("AES-GCM encryption in memory");

        let mut out = Vec::with_capacity(2 + kid.len() + NONCE_LEN + ciphertext.len());
        out.push(VERSION);
        out.push(kid.len() as u8);
        out.extend_from_slice(kid.as_bytes());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        URL_SAFE_NO_PAD.encode(out)
    }

    /// Ouvre une adresse scellée. `None` pour tout ce qui n'a pas été émis par
    /// l'une des clés connues : version inconnue, clé retirée, donnée modifiée.
    pub fn unseal(&self, sealed: &str) -> Option<Subscription> {
        if sealed.is_empty() || sealed.len() > MAX_SEALED_LEN {
            return None;
        }
        let raw = URL_SAFE_NO_PAD.decode(sealed).ok()?;
        let (&version, rest) = raw.split_first()?;
        if version != VERSION {
            return None;
        }
        let (&kid_len, rest) = rest.split_first()?;
        let kid_len = usize::from(kid_len);
        if !(1..=MAX_KID_LEN).contains(&kid_len) || rest.len() < kid_len + NONCE_LEN + TAG_LEN {
            return None;
        }
        let (kid, rest) = rest.split_at(kid_len);
        let (nonce_bytes, ciphertext) = rest.split_at(NONCE_LEN);
        let kid = std::str::from_utf8(kid).ok()?;
        let (_, cipher) = self.keys.iter().find(|(known, _)| known == kid)?;
        let nonce = Nonce::try_from(nonce_bytes).ok()?;
        let plaintext = cipher.decrypt(&nonce, ciphertext).ok()?;
        serde_json::from_slice(&plaintext).ok()
    }
}

fn valid_kid(kid: &str) -> bool {
    !kid.is_empty()
        && kid.len() <= MAX_KID_LEN
        && kid.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Décode du base64 sous ses quatre variantes courantes : une clé générée par
/// `openssl rand -base64 32` arrive en standard avec remplissage.
pub fn decode_any(value: &str) -> Option<Vec<u8>> {
    [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD]
        .into_iter()
        .find_map(|engine| engine.decode(value).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> String {
        STANDARD.encode([byte; 32])
    }

    fn subscription() -> Subscription {
        Subscription {
            token: "fcm-token:APA91b_x-y".into(),
            vapid: "BPublicKey".into(),
            platform: Platform::Android,
            app: "dumbmonit".into(),
        }
    }

    #[test]
    fn un_abonnement_scelle_se_rouvre_a_l_identique() {
        let sealer = Sealer::parse(&format!("k1:{}", key(1))).unwrap();
        let sealed = sealer.seal(&subscription());
        assert!(sealed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert!(!sealed.contains("fcm-token"), "the token never appears in clear");
        assert_eq!(sealer.unseal(&sealed), Some(subscription()));
        // Nonce aléatoire : deux scellés du même abonnement diffèrent.
        assert_ne!(sealed, sealer.seal(&subscription()));
    }

    #[test]
    fn la_plateforme_voyage_dans_l_adresse_et_android_reste_le_defaut() {
        let sealer = Sealer::parse(&format!("k1:{}", key(1))).unwrap();
        let ios = Subscription { platform: Platform::Ios, ..subscription() };
        assert_eq!(sealer.unseal(&sealer.seal(&ios)), Some(ios.clone()));
        // Une adresse d'avant iOS (sans `p`) se lit comme Android.
        let old: Subscription = serde_json::from_str(r#"{"t":"tok","v":"BKey"}"#).unwrap();
        assert_eq!(old.platform, Platform::Android);
        assert!(!serde_json::to_string(&subscription()).unwrap().contains(r#""p""#));
        assert!(serde_json::to_string(&ios).unwrap().contains(r#""p":"ios""#));
    }

    #[test]
    fn l_application_voyage_dans_l_adresse_et_dumbmonit_reste_le_defaut() {
        let sealer = Sealer::parse(&format!("k1:{}", key(1))).unwrap();
        let mail = Subscription { app: "plimail".into(), ..subscription() };
        assert_eq!(sealer.unseal(&sealer.seal(&mail)), Some(mail.clone()));
        assert!(serde_json::to_string(&mail).unwrap().contains(r#""a":"plimail""#));
        // Une adresse d'avant le relais multi-applications (sans `a`) est DumbMonit.
        let old = r#"{"t":"tok","v":"BKey","p":"ios"}"#;
        let old: Subscription = serde_json::from_str(old).unwrap();
        assert_eq!(old.app, "dumbmonit");
        assert_eq!(old.platform, Platform::Ios);
        // Scellée par l'ancien relais avec la même clé : elle s'ouvre toujours.
        let legacy = serde_json::to_vec(&serde_json::json!({ "t": "tok", "v": "BKey" })).unwrap();
        let (kid, cipher) = &sealer.keys[0];
        let nonce_bytes = [7u8; NONCE_LEN];
        let ciphertext = cipher.encrypt(&Nonce::from(nonce_bytes), legacy.as_slice()).unwrap();
        let mut raw = vec![VERSION, kid.len() as u8];
        raw.extend_from_slice(kid.as_bytes());
        raw.extend_from_slice(&nonce_bytes);
        raw.extend_from_slice(&ciphertext);
        let opened = sealer.unseal(&URL_SAFE_NO_PAD.encode(raw)).unwrap();
        assert_eq!(opened.app, "dumbmonit");
        assert_eq!(opened.token, "tok");
    }

    #[test]
    fn la_rotation_garde_les_anciennes_adresses_lisibles() {
        let old = Sealer::parse(&format!("k1:{}", key(1))).unwrap();
        let sealed_before = old.seal(&subscription());

        let rotated = Sealer::parse(&format!("k2:{}, k1:{}", key(2), key(1))).unwrap();
        assert_eq!(rotated.current_kid(), "k2");
        assert_eq!(rotated.unseal(&sealed_before), Some(subscription()), "old key still opens");
        let sealed_after = rotated.seal(&subscription());
        assert_eq!(old.unseal(&sealed_after), None, "new seals use the newest key");

        // La clé retirée : ses adresses ne s'ouvrent plus.
        let retired = Sealer::parse(&format!("k2:{}", key(2))).unwrap();
        assert_eq!(retired.unseal(&sealed_before), None);
        assert_eq!(retired.unseal(&sealed_after), Some(subscription()));
    }

    #[test]
    fn un_identifiant_de_cle_falsifie_ou_une_donnee_modifiee_sont_refuses() {
        let sealer = Sealer::parse(&format!("k1:{},k2:{}", key(1), key(2))).unwrap();
        let sealed = sealer.seal(&subscription());
        let mut raw = URL_SAFE_NO_PAD.decode(sealed).unwrap();
        // k1 → k2 : l'autre clé ne passe pas l'étiquette GCM.
        raw[3] = b'2';
        assert_eq!(sealer.unseal(&URL_SAFE_NO_PAD.encode(&raw)), None);
        raw[3] = b'1';
        let last = raw.len() - 1;
        raw[last] ^= 1;
        assert_eq!(sealer.unseal(&URL_SAFE_NO_PAD.encode(raw)), None);
        assert_eq!(sealer.unseal(""), None);
        assert_eq!(sealer.unseal("not base64 !"), None);
        assert_eq!(sealer.unseal(&"A".repeat(MAX_SEALED_LEN + 1)), None);
    }

    #[test]
    fn les_cles_mal_formees_sont_refusees_au_demarrage() {
        assert!(Sealer::parse("").is_err());
        assert!(Sealer::parse("nokey").is_err());
        assert!(Sealer::parse(&format!("bad kid:{}", key(1))).is_err());
        assert!(Sealer::parse(&format!("{}:{}", "k".repeat(MAX_KID_LEN + 1), key(1))).is_err());
        assert!(Sealer::parse(&format!("k1:{}", STANDARD.encode([1u8; 16]))).is_err());
        assert!(Sealer::parse(&format!("k1:{},k1:{}", key(1), key(2))).is_err());
        // base64url sans remplissage accepté aussi.
        assert!(Sealer::parse(&format!("k1:{}", URL_SAFE_NO_PAD.encode([9u8; 32]))).is_ok());
    }

    #[test]
    fn la_trace_de_debogage_ne_montre_que_les_identifiants() {
        let sealer = Sealer::parse(&format!("k1:{}", key(7))).unwrap();
        let debug = format!("{sealer:?}");
        assert!(debug.contains("k1"));
        assert!(!debug.contains(&key(7)));
    }
}
