//! Code TOTP d'un identifiant `web_login` (RFC 6238 : HMAC-SHA1, pas de 30 s,
//! 6 chiffres), calculé sur le serveur au moment du passage.
//!
//! La graine ne quitte jamais le serveur : seul le code du moment part vers le
//! conteneur du navigateur, dans une étape marquée secrète. Le calcul est celui
//! du second facteur des comptes DumbMonit ([`crate::auth::totp::code_at`]).

/// Décode une graine base32 (RFC 4648, sans bourrage obligatoire). Espaces et
/// tirets sont ignorés, la casse aussi : c'est ainsi que les applications
/// affichent la graine.
pub fn decode_base32(seed: &str) -> Result<Vec<u8>, String> {
    let mut bits: u64 = 0;
    let mut count = 0u32;
    let mut out = Vec::new();
    for c in seed.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=') {
        let value = match c.to_ascii_uppercase() {
            letter @ 'A'..='Z' => letter as u64 - 'A' as u64,
            digit @ '2'..='7' => digit as u64 - '2' as u64 + 26,
            _ => return Err("the TOTP seed is not base32 (letters A to Z, digits 2 to 7)".into()),
        };
        bits = (bits << 5) | value;
        count += 5;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    if out.is_empty() {
        return Err("the TOTP seed is empty".into());
    }
    Ok(out)
}

/// Code du moment `unix_secs` pour la graine base32 `seed`.
pub fn code_at(seed: &str, unix_secs: u64) -> Result<String, String> {
    let secret = decode_base32(seed)?;
    Ok(crate::auth::totp::code_at(&secret, unix_secs))
}

/// Code de l'instant présent.
pub fn code_now(seed: &str) -> Result<String, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    code_at(seed, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Graine de l'annexe B de la RFC 6238 (« 12345678901234567890 », SHA-1),
    /// en base32.
    const RFC_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn la_graine_de_la_rfc_se_decode() {
        assert_eq!(decode_base32(RFC_SEED).unwrap(), b"12345678901234567890");
        assert_eq!(decode_base32("gezd gnbv-gy3t qojq").unwrap(), b"1234567890");
        assert!(decode_base32("GEZ1").is_err());
        assert!(decode_base32("  ").is_err());
    }

    /// Vecteurs de l'annexe B de la RFC 6238 (SHA-1), réduits aux 6 derniers
    /// chiffres : la troncature modulo 10⁶ du même nombre.
    #[test]
    fn les_vecteurs_de_la_rfc_6238_sont_retrouves() {
        let vecteurs = [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ];
        for (instant, attendu) in vecteurs {
            assert_eq!(code_at(RFC_SEED, instant).unwrap(), attendu, "T = {instant}");
        }
        assert_eq!(code_now(RFC_SEED).unwrap().len(), 6);
    }
}
