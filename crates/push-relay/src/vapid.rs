//! Vérification de l'identité VAPID (RFC 8292) des serveurs qui envoient.
//!
//! Un abonnement scellé contient la clé publique VAPID du serveur DumbMonit
//! qui l'a enregistré. Seul ce serveur peut y écrire : l'en-tête
//! `Authorization: vapid t=<JWT>, k=<clé>` doit présenter exactement cette clé,
//! et le jeton doit être signé par elle (ES256), destiné à ce relais (`aud`)
//! et valable au plus 24 heures.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde_json::Value;

/// Durée de validité maximale d'un jeton VAPID (RFC 8292 §2).
pub const MAX_LIFETIME_SECS: i64 = 86_400;
/// Tolérance accordée aux horloges un peu en avance sur la nôtre.
pub const CLOCK_SKEW_SECS: i64 = 60;
/// Longueur maximale de l'en-tête : un jeton ES256 et une clé tiennent en 400.
const MAX_HEADER_LEN: usize = 2048;

/// Raison d'un refus. Aucune ne cite le jeton ni la clé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VapidError {
    /// En-tête absent, schéma inconnu, jeton ou clé illisibles.
    Malformed,
    /// La clé présentée n'est pas celle de l'abonnement (403).
    KeyMismatch,
    /// Signature fausse.
    BadSignature,
    /// Jeton destiné à un autre service.
    WrongAudience,
    /// Jeton expiré.
    Expired,
    /// Expiration à plus de 24 heures.
    TooLong,
}

impl VapidError {
    /// Motif court pour la réponse HTTP.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Malformed => "missing or malformed VAPID authorization",
            Self::KeyMismatch => "VAPID key does not match this subscription",
            Self::BadSignature => "invalid VAPID signature",
            Self::WrongAudience => "VAPID audience is not this relay",
            Self::Expired => "VAPID token expired",
            Self::TooLong => "VAPID token expires more than 24 hours ahead",
        }
    }
}

/// Sépare `vapid t=<jeton>, k=<clé>` (paramètres dans n'importe quel ordre).
pub fn parse_authorization(value: &str) -> Option<(&str, &str)> {
    if value.len() > MAX_HEADER_LEN {
        return None;
    }
    let value = value.trim();
    let (scheme, params) = value.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("vapid") {
        return None;
    }
    let (mut token, mut key) = (None, None);
    for param in params.split(',') {
        let (name, raw) = param.trim().split_once('=')?;
        let raw = raw.trim().trim_matches('"');
        match name.trim().to_ascii_lowercase().as_str() {
            "t" => token = Some(raw),
            "k" => key = Some(raw),
            _ => {}
        }
    }
    Some((token.filter(|t| !t.is_empty())?, key.filter(|k| !k.is_empty())?))
}

/// Décode une clé publique en base64url, remplissage toléré.
fn decode_key(value: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value.trim_end_matches('=')).ok()
}

/// Vérifie l'en-tête `Authorization` d'un envoi vers un abonnement dont la clé
/// VAPID scellée est `sealed_vapid`. `audience` est l'origine publique du
/// relais (`https://push.example.org`), `now` l'heure en secondes Unix.
pub fn verify(
    authorization: &str,
    sealed_vapid: &str,
    audience: &str,
    now: i64,
) -> Result<(), VapidError> {
    let (token, key) = parse_authorization(authorization).ok_or(VapidError::Malformed)?;

    // Comparaison des octets, pas du texte : un remplissage `=` en plus ou en
    // moins ne change pas la clé.
    let presented = decode_key(key).ok_or(VapidError::Malformed)?;
    let expected = decode_key(sealed_vapid).ok_or(VapidError::Malformed)?;
    if presented != expected {
        return Err(VapidError::KeyMismatch);
    }
    let verifying = VerifyingKey::from_sec1_bytes(&expected).map_err(|_| VapidError::Malformed)?;

    let parts: Vec<&str> = token.split('.').collect();
    let [header, claims, signature] = parts.as_slice() else {
        return Err(VapidError::Malformed);
    };
    let header: Value = decode_json(header).ok_or(VapidError::Malformed)?;
    if header.get("alg").and_then(Value::as_str) != Some("ES256") {
        return Err(VapidError::Malformed);
    }
    // ES256 dans un JWT : r ‖ s sur 64 octets (RFC 7515), pas du DER.
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| VapidError::Malformed)?;
    let signature = Signature::from_slice(&signature).map_err(|_| VapidError::Malformed)?;
    let signing_input = &token[..token.rfind('.').ok_or(VapidError::Malformed)?];
    verifying.verify(signing_input.as_bytes(), &signature).map_err(|_| VapidError::BadSignature)?;

    // Les revendications ne sont lues qu'une fois la signature vérifiée.
    let claims: Value = decode_json(claims).ok_or(VapidError::Malformed)?;
    let aud = claims.get("aud").and_then(Value::as_str).ok_or(VapidError::WrongAudience)?;
    if aud.trim_end_matches('/') != audience.trim_end_matches('/') {
        return Err(VapidError::WrongAudience);
    }
    let exp = claims.get("exp").and_then(Value::as_i64).ok_or(VapidError::Malformed)?;
    if exp <= now {
        return Err(VapidError::Expired);
    }
    if exp > now + MAX_LIFETIME_SECS + CLOCK_SKEW_SECS {
        return Err(VapidError::TooLong);
    }
    Ok(())
}

fn decode_json(part: &str) -> Option<Value> {
    let bytes = URL_SAFE_NO_PAD.decode(part).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Outils de test partagés avec les tests des routes : signe un jeton VAPID
/// comme le fait le serveur DumbMonit (`notify/webpush/vapid.rs`).
#[cfg(test)]
pub(crate) mod testing {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::{Signature, SigningKey};
    use serde_json::json;

    pub fn signing_key(seed: u8) -> SigningKey {
        SigningKey::from_slice(&[seed; 32]).expect("valid scalar")
    }

    pub fn public_key(key: &SigningKey) -> String {
        URL_SAFE_NO_PAD.encode(key.verifying_key().to_encoded_point(false).as_bytes())
    }

    pub fn authorization(key: &SigningKey, aud: &str, exp: i64) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = json!({ "aud": aud, "exp": exp, "sub": "mailto:ops@example.com" });
        let claims = URL_SAFE_NO_PAD.encode(claims.to_string());
        let input = format!("{header}.{claims}");
        let signature: Signature = key.sign(input.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(signature.to_bytes());
        format!("vapid t={input}.{signature}, k={}", public_key(key))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const AUD: &str = "https://push.example.org";
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn un_jeton_valide_est_accepte() {
        let key = signing_key(3);
        let header = authorization(&key, AUD, NOW + 12 * 3600);
        assert_eq!(verify(&header, &public_key(&key), AUD, NOW), Ok(()));
        // Barre oblique finale et remplissage tolérés.
        let padded = format!("{}=", public_key(&key));
        assert_eq!(verify(&header, &padded, "https://push.example.org/", NOW), Ok(()));
    }

    #[test]
    fn une_autre_audience_est_refusee() {
        let key = signing_key(3);
        let header = authorization(&key, "https://fcm.googleapis.com", NOW + 3600);
        assert_eq!(verify(&header, &public_key(&key), AUD, NOW), Err(VapidError::WrongAudience));
    }

    #[test]
    fn un_jeton_expire_ou_trop_long_est_refuse() {
        let key = signing_key(3);
        let expired = authorization(&key, AUD, NOW - 1);
        assert_eq!(verify(&expired, &public_key(&key), AUD, NOW), Err(VapidError::Expired));
        let too_long = authorization(&key, AUD, NOW + MAX_LIFETIME_SECS + 3600);
        assert_eq!(verify(&too_long, &public_key(&key), AUD, NOW), Err(VapidError::TooLong));
        let exactly_24h = authorization(&key, AUD, NOW + MAX_LIFETIME_SECS);
        assert_eq!(verify(&exactly_24h, &public_key(&key), AUD, NOW), Ok(()));
    }

    #[test]
    fn une_autre_cle_est_refusee() {
        let server = signing_key(3);
        let intruder = signing_key(4);
        // L'intrus présente sa propre clé : ce n'est pas celle de l'abonnement.
        let header = authorization(&intruder, AUD, NOW + 3600);
        assert_eq!(verify(&header, &public_key(&server), AUD, NOW), Err(VapidError::KeyMismatch));
        // L'intrus présente la clé du serveur mais signe avec la sienne.
        let forged = header.replace(&public_key(&intruder), &public_key(&server));
        assert_eq!(verify(&forged, &public_key(&server), AUD, NOW), Err(VapidError::BadSignature));
    }

    #[test]
    fn les_en_tetes_mal_formes_sont_refuses() {
        let key = signing_key(3);
        let vapid = public_key(&key);
        let two_parts = format!("vapid t=a.b, k={vapid}");
        let not_json = format!("vapid t=a.b.c, k={vapid}");
        let fixed = ["", "Bearer abc", "vapid t=, k=x", "vapid k=abc"];
        for header in fixed.into_iter().chain([two_parts.as_str(), not_json.as_str()]) {
            assert_eq!(verify(header, &vapid, AUD, NOW), Err(VapidError::Malformed), "{header}");
        }
        let good = authorization(&key, AUD, NOW + 3600);
        let (token, k) = parse_authorization(&good).unwrap();
        // Ordre des paramètres et casse du schéma indifférents.
        let reordered = format!("VAPID k={k},t={token}");
        assert_eq!(verify(&reordered, &vapid, AUD, NOW), Ok(()));
    }
}
