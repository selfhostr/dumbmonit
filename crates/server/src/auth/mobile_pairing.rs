//! Codes d'appairage de l'application mobile.
//!
//! Depuis une session ouverte, Réglages → Application mobile affiche un QR :
//! `dumbmonit://pair?u=<adresse>&c=<code>&p=<épingle>`. L'application le lit,
//! vérifie l'épingle du certificat, et échange le code contre une clé
//! d'appareil du même compte (`POST /api/auth/mobile/complete` avec
//! `"mode": "token"`) ; l'ancienne application ouvrait `<adresse>/pair?c=<code>`
//! dans sa vue web et recevait un cookie.
//!
//! Le code vaut une session : 128 bits tirés au hasard, valable deux minutes,
//! à usage unique, lié au compte qui l'a demandé. Comme le code de première
//! configuration, il n'existe qu'en mémoire — et seulement son empreinte
//! SHA-256 : un redémarrage les oublie tous, ce qui ne coûte qu'un nouveau QR.
//! Un compte n'a qu'un code à la fois : en demander un autre annule le
//! précédent, si bien que seul le QR affiché à l'écran ouvre quelque chose.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// Durée de validité d'un code.
pub const CODE_TTL: Duration = Duration::from_secs(120);
/// Octets d'entropie d'un code : 128 bits, rendus en base64url (22 caractères).
const CODE_BYTES: usize = 16;
/// Codes en attente au plus, tous comptes confondus : la mémoire reste bornée
/// même si un compte compromis en demande à la chaîne.
const MAX_PENDING: usize = 1_024;
/// Longueur maximale d'un code présenté : au-delà, ce n'en est pas un.
const CODE_MAX_LEN: usize = 64;
/// Longueur maximale de l'adresse du serveur mise dans le lien.
const BASE_URL_MAX: usize = 512;
/// Début du lien que l'application reconnaît.
pub const LINK_BASE: &str = "dumbmonit://pair";

/// Un code en attente : le compte qui l'a demandé, et quand.
#[derive(Debug, Clone, Copy)]
struct Pending {
    user_id: i64,
    issued: Instant,
}

/// Codes en attente, indexés par l'empreinte SHA-256 du code. La table est
/// retrouvée par l'empreinte d'un code présenté : un attaquant ne choisit pas
/// l'empreinte qu'il fait chercher, la durée de la recherche ne lui apprend
/// rien d'un code valide.
#[derive(Debug, Default)]
pub struct PendingPairings {
    codes: HashMap<[u8; 32], Pending>,
}

fn digest(code: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(code.as_bytes()));
    out
}

impl PendingPairings {
    /// Tire un code pour ce compte. Les codes précédents du compte tombent.
    pub fn issue(&mut self, user_id: i64, now: Instant) -> String {
        self.purge(now);
        self.codes.retain(|_, pending| pending.user_id != user_id);
        if self.codes.len() >= MAX_PENDING {
            let oldest =
                self.codes.iter().min_by_key(|(_, pending)| pending.issued).map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.codes.remove(&oldest);
            }
        }
        let code = URL_SAFE_NO_PAD.encode(rand::random::<[u8; CODE_BYTES]>());
        self.codes.insert(digest(&code), Pending { user_id, issued: now });
        code
    }

    /// Consomme un code et rend le compte auquel il est lié. Un code présenté
    /// est retiré dans tous les cas : expiré ou non, il ne sert qu'une fois.
    pub fn redeem(&mut self, code: &str, now: Instant) -> Option<i64> {
        let code = code.trim();
        if code.is_empty() || code.len() > CODE_MAX_LEN {
            return None;
        }
        let pending = self.codes.remove(&digest(code))?;
        (now.saturating_duration_since(pending.issued) < CODE_TTL).then_some(pending.user_id)
    }

    fn purge(&mut self, now: Instant) {
        self.codes.retain(|_, pending| now.saturating_duration_since(pending.issued) < CODE_TTL);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.codes.len()
    }
}

/// Valide l'adresse du serveur telle que le navigateur la voit, et la rend
/// sous sa forme canonique : `schéma://hôte[:port][/chemin]`, sans barre
/// finale. Refusées : tout autre schéma que `http`/`https`, des identifiants,
/// une requête ou un fragment — rien qui n'ait sa place dans l'adresse de base.
pub fn normalize_base_url(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > BASE_URL_MAX {
        return Err("\"base_url\" must be the address of this server, as the browser shows it.");
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "\"base_url\" is not a valid URL.")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("\"base_url\" must start with https:// or http://.");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("\"base_url\" must not carry credentials.");
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("\"base_url\" has no host.");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("\"base_url\" must not carry a query or a fragment.");
    }
    let path = url.path().trim_end_matches('/');
    Ok(format!("{}{path}", url.origin().ascii_serialization()))
}

/// Lien du QR : adresse, code, et épingle de la clé du certificat quand le
/// serveur présente le sien (autosigné), vide sinon.
pub fn link(base_url: &str, code: &str, pin: Option<&str>) -> String {
    let mut url = reqwest::Url::parse(LINK_BASE).expect("adresse fixe et valide");
    url.query_pairs_mut()
        .append_pair("u", base_url)
        .append_pair("c", code)
        .append_pair("p", pin.unwrap_or(""));
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_long_random_and_url_safe() {
        let mut pairings = PendingPairings::default();
        let now = Instant::now();
        let first = pairings.issue(1, now);
        let second = pairings.issue(2, now);
        assert_ne!(first, second);
        assert_eq!(first.len(), 22, "{first}");
        assert!(first.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }

    #[test]
    fn a_code_opens_its_own_account_once() {
        let mut pairings = PendingPairings::default();
        let now = Instant::now();
        let code = pairings.issue(7, now);
        assert_eq!(pairings.redeem(&format!(" {code} "), now + Duration::from_secs(5)), Some(7));
        assert_eq!(pairings.redeem(&code, now + Duration::from_secs(6)), None, "single use");
    }

    #[test]
    fn a_code_expires_after_two_minutes_and_is_dropped() {
        let mut pairings = PendingPairings::default();
        let now = Instant::now();
        let code = pairings.issue(7, now);
        assert_eq!(pairings.redeem(&code, now + CODE_TTL), None);
        // Présenté trop tard, il a quand même été retiré.
        assert_eq!(pairings.len(), 0);

        // Les codes expirés sont purgés à la demande suivante.
        let stale = pairings.issue(8, now);
        let _fresh = pairings.issue(9, now + CODE_TTL + Duration::from_secs(1));
        assert_eq!(pairings.len(), 1);
        assert_eq!(pairings.redeem(&stale, now + CODE_TTL + Duration::from_secs(2)), None);
    }

    #[test]
    fn a_new_code_cancels_the_previous_one_of_the_same_account() {
        let mut pairings = PendingPairings::default();
        let now = Instant::now();
        let old = pairings.issue(7, now);
        let other_account = pairings.issue(8, now);
        let new = pairings.issue(7, now);
        assert_eq!(pairings.redeem(&old, now), None);
        assert_eq!(pairings.redeem(&new, now), Some(7));
        assert_eq!(pairings.redeem(&other_account, now), Some(8));
    }

    #[test]
    fn garbage_never_matches_and_memory_stays_bounded() {
        let mut pairings = PendingPairings::default();
        let now = Instant::now();
        let long = "A".repeat(500);
        for code in ["", "   ", long.as_str(), "not-a-code"] {
            assert_eq!(pairings.redeem(code, now), None, "{code}");
        }
        for user in 0..(MAX_PENDING as i64 + 10) {
            pairings.issue(user, now);
        }
        assert_eq!(pairings.len(), MAX_PENDING);
    }

    #[test]
    fn the_base_url_is_validated_and_made_canonical() {
        for (raw, canonical) in [
            ("https://nas.lan:8080/", "https://nas.lan:8080"),
            (" https://Mon.Example/dm/ ", "https://mon.example/dm"),
            ("https://example.com:443", "https://example.com"),
            ("http://192.168.1.5:8080", "http://192.168.1.5:8080"),
            ("https://[fd00::5]:8080", "https://[fd00::5]:8080"),
        ] {
            assert_eq!(normalize_base_url(raw).as_deref(), Ok(canonical), "{raw}");
        }
        for bad in [
            "",
            "nas.lan",
            "ftp://nas.lan",
            "javascript:alert(1)",
            "dumbmonit://pair",
            "https://admin:secret@nas.lan",
            "https://nas.lan/?next=/",
            "https://nas.lan/#top",
        ] {
            assert!(normalize_base_url(bad).is_err(), "{bad}");
        }
        assert!(normalize_base_url(&format!("https://nas.lan/{}", "a".repeat(600))).is_err());
    }

    #[test]
    fn the_link_carries_the_address_the_code_and_the_pin() {
        let pin = "sha256//AbC+/dEf=";
        let link = link("https://nas.lan:8080/dm", "code_-1", Some(pin));
        assert!(link.starts_with("dumbmonit://pair?"), "{link}");
        let parsed = reqwest::Url::parse(&link).unwrap();
        let pairs: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        assert_eq!(pairs["u"], "https://nas.lan:8080/dm");
        assert_eq!(pairs["c"], "code_-1");
        assert_eq!(pairs["p"], pin);
        // Sans certificat à épingler, le paramètre est là, vide.
        let plain = reqwest::Url::parse(&super::link("https://nas.lan", "c", None)).unwrap();
        let pairs: HashMap<String, String> = plain.query_pairs().into_owned().collect();
        assert_eq!(pairs["p"], "");
    }
}
