//! Modèle de sécurité par utilisateur de SNMPv3 (USM), côté réception des
//! traps : clés tirées des mots de passe (RFC 3414, A.2), localisées sur le
//! moteur émetteur, signature HMAC (SHA-1-96, RFC 3414 ; SHA-2, RFC 7860) et
//! déchiffrement AES-128 en mode CFB (RFC 3826).
//!
//! Les utilisateurs sont déclarés côté serveur (`trap_users.rs`) ; la boucle de
//! réception lit l'ensemble courant par [`users`], que chaque modification
//! remplace d'un bloc ([`set_users`]). Le hachage d'un mot de passe (un
//! mégaoctet) est fait une fois, au chargement : par message, il ne reste que
//! la localisation (un hachage court) et le HMAC.

use std::sync::{Arc, LazyLock, RwLock};

use aes::Aes128;
use aes::cipher::{BlockCipherEncrypt, KeyInit as _};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Digest;
use subtle::ConstantTimeEq;

/// Protocole d'authentification d'un utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthProtocol {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

impl AuthProtocol {
    pub const ALL: [AuthProtocol; 5] =
        [Self::Sha1, Self::Sha224, Self::Sha256, Self::Sha384, Self::Sha512];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "sha",
            Self::Sha224 => "sha224",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
        }
    }

    /// `sha` (ou `sha1`), `sha224`, `sha256`, `sha384`, `sha512`, en
    /// minuscules ou majuscules, avec ou sans tiret (`SHA-256`).
    pub fn parse(raw: &str) -> Option<Self> {
        let key: String = raw.trim().to_ascii_lowercase().replace('-', "");
        match key.as_str() {
            "sha" | "sha1" => Some(Self::Sha1),
            "sha224" => Some(Self::Sha224),
            "sha256" => Some(Self::Sha256),
            "sha384" => Some(Self::Sha384),
            "sha512" => Some(Self::Sha512),
            _ => None,
        }
    }

    /// Longueur de la signature transmise (`msgAuthenticationParameters`).
    pub fn mac_len(self) -> usize {
        match self {
            Self::Sha1 => 12,
            Self::Sha224 => 16,
            Self::Sha256 => 24,
            Self::Sha384 => 32,
            Self::Sha512 => 48,
        }
    }

    fn digest(self, parts: &[&[u8]]) -> Vec<u8> {
        macro_rules! run {
            ($hash:ty) => {{
                let mut hasher = <$hash>::new();
                for part in parts {
                    hasher.update(part);
                }
                hasher.finalize().to_vec()
            }};
        }
        match self {
            Self::Sha1 => run!(sha1::Sha1),
            Self::Sha224 => run!(sha2::Sha224),
            Self::Sha256 => run!(sha2::Sha256),
            Self::Sha384 => run!(sha2::Sha384),
            Self::Sha512 => run!(sha2::Sha512),
        }
    }

    fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        macro_rules! run {
            ($hash:ty) => {{
                let mut mac = <Hmac<$hash> as KeyInit>::new_from_slice(key)
                    .expect("HMAC accepts any key length");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }};
        }
        match self {
            Self::Sha1 => run!(sha1::Sha1),
            Self::Sha224 => run!(sha2::Sha224),
            Self::Sha256 => run!(sha2::Sha256),
            Self::Sha384 => run!(sha2::Sha384),
            Self::Sha512 => run!(sha2::Sha512),
        }
    }
}

/// Longueur minimale d'un mot de passe USM (RFC 3414 : huit caractères).
pub const MIN_PASSWORD_LEN: usize = 8;

/// Clé maîtresse d'un mot de passe : le hachage d'un mégaoctet formé du mot de
/// passe répété (RFC 3414, A.2.1 et A.2.2 ; RFC 7860 pour SHA-2).
pub fn password_to_key(protocol: AuthProtocol, password: &[u8]) -> Vec<u8> {
    const EXPANDED: usize = 1_048_576;
    if password.is_empty() {
        return protocol.digest(&[]);
    }
    let mut expanded = Vec::with_capacity(EXPANDED);
    while expanded.len() < EXPANDED {
        let take = (EXPANDED - expanded.len()).min(password.len());
        expanded.extend_from_slice(&password[..take]);
    }
    protocol.digest(&[&expanded])
}

/// Clé localisée sur un moteur : `H(Ku ‖ engineID ‖ Ku)`.
pub fn localize(protocol: AuthProtocol, master: &[u8], engine_id: &[u8]) -> Vec<u8> {
    protocol.digest(&[master, engine_id, master])
}

/// Un utilisateur USM prêt à servir : ses clés maîtresses, pas ses mots de passe.
#[derive(Clone)]
pub struct UsmUser {
    pub name: String,
    pub auth: AuthProtocol,
    auth_master: Vec<u8>,
    /// Clé maîtresse de chiffrement (AES-128) ; `None` : authNoPriv seulement.
    priv_master: Option<Vec<u8>>,
}

impl std::fmt::Debug for UsmUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsmUser")
            .field("name", &self.name)
            .field("auth", &self.auth)
            .field("privacy", &self.priv_master.is_some())
            .finish_non_exhaustive()
    }
}

impl UsmUser {
    /// Tire les clés maîtresses des mots de passe. Le chiffrement, s'il y en
    /// a un, utilise la fonction de hachage de l'authentification (RFC 3826).
    pub fn new(
        name: &str,
        auth: AuthProtocol,
        auth_password: &str,
        priv_password: Option<&str>,
    ) -> Self {
        Self {
            name: name.to_string(),
            auth,
            auth_master: password_to_key(auth, auth_password.as_bytes()),
            priv_master: priv_password.map(|password| password_to_key(auth, password.as_bytes())),
        }
    }

    pub fn has_privacy(&self) -> bool {
        self.priv_master.is_some()
    }
}

/// Vérifie la signature d'un message : HMAC du message entier, la place de la
/// signature remise à zéro, comparé en temps constant aux octets reçus.
pub fn verify(
    user: &UsmUser,
    engine_id: &[u8],
    message: &[u8],
    start: usize,
    end: usize,
) -> bool {
    if start > end || end > message.len() || end - start != user.auth.mac_len() {
        return false;
    }
    let key = localize(user.auth, &user.auth_master, engine_id);
    let mut blanked = message.to_vec();
    blanked[start..end].fill(0);
    let mac = user.auth.hmac(&key, &blanked);
    mac[..user.auth.mac_len()].ct_eq(&message[start..end]).into()
}

/// Déchiffre un `encryptedPDU` en AES-128-CFB (RFC 3826) : clé = les seize
/// premiers octets de la clé de chiffrement localisée, vecteur = `boots`,
/// `time` (big-endian) et les huit octets de `msgPrivacyParameters`.
/// `None` : l'utilisateur n'a pas de chiffrement, ou les paramètres sont faux.
pub fn decrypt(
    user: &UsmUser,
    engine_id: &[u8],
    boots: u32,
    time: u32,
    salt: &[u8],
    encrypted: &[u8],
) -> Option<Vec<u8>> {
    let master = user.priv_master.as_ref()?;
    if salt.len() != 8 {
        return None;
    }
    let key = localize(user.auth, master, engine_id);
    let cipher = Aes128::new_from_slice(key.get(..16)?).ok()?;
    let mut feedback = [0u8; 16];
    feedback[..4].copy_from_slice(&boots.to_be_bytes());
    feedback[4..8].copy_from_slice(&time.to_be_bytes());
    feedback[8..].copy_from_slice(salt);
    let mut plain = Vec::with_capacity(encrypted.len());
    for chunk in encrypted.chunks(16) {
        let mut stream = aes::Block::from(feedback);
        cipher.encrypt_block(&mut stream);
        for (at, byte) in chunk.iter().enumerate() {
            plain.push(byte ^ stream[at]);
        }
        // Le bloc chiffré suivant repart du bloc chiffré reçu ; le dernier,
        // incomplet, ne sert plus.
        if chunk.len() == 16 {
            feedback.copy_from_slice(chunk);
        }
    }
    Some(plain)
}

static USERS: LazyLock<RwLock<Arc<Vec<UsmUser>>>> = LazyLock::new(Default::default);

/// Les utilisateurs courants, pour la boucle de réception.
pub fn users() -> Arc<Vec<UsmUser>> {
    USERS.read().map(|users| users.clone()).unwrap_or_default()
}

/// Remplace l'ensemble des utilisateurs d'un bloc.
pub fn set_users(users: Vec<UsmUser>) {
    if let Ok(mut held) = USERS.write() {
        *held = Arc::new(users);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn keys_follow_the_rfc_3414_test_vectors() {
        // RFC 3414, A.3.2 : mot de passe « maplesyrup », moteur 00…02.
        let engine = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
        let master = password_to_key(AuthProtocol::Sha1, b"maplesyrup");
        assert_eq!(hex(&master), "9fb5cc0381497b3793528939ff788d5d79145211");
        let local = localize(AuthProtocol::Sha1, &master, &engine);
        assert_eq!(hex(&local), "6695febc9288e36282235fc7151f128497b38f3f");
    }

    #[test]
    fn a_signed_message_verifies_and_a_tampered_one_does_not() {
        let user = UsmUser::new("alice", AuthProtocol::Sha256, "correct horse", None);
        let engine = b"\x80\x00\x1f\x88\x04engine";
        let mut message = b"0123456789-signature-goes-here-------------rest".to_vec();
        let (start, end) = (11, 11 + AuthProtocol::Sha256.mac_len());
        message[start..end].fill(0);
        let key = localize(AuthProtocol::Sha256, &user.auth_master, engine);
        let mac = AuthProtocol::Sha256.hmac(&key, &message);
        message[start..end].copy_from_slice(&mac[..24]);
        assert!(verify(&user, engine, &message, start, end));

        let mut tampered = message.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(!verify(&user, engine, &tampered, start, end));
        assert!(!verify(&user, b"other", &message, start, end), "the key is engine-bound");
        assert!(!verify(&user, engine, &message, start, end - 1), "wrong length");
    }

    #[test]
    fn aes_cfb_round_trips_with_the_rfc_3826_vector_layout() {
        let user = UsmUser::new("bob", AuthProtocol::Sha1, "authpassword", Some("privpassword"));
        let engine = b"engine-id";
        let salt = [1, 2, 3, 4, 5, 6, 7, 8];
        let plain = b"a scoped PDU longer than one AES block, to cross the boundary".to_vec();
        // Chiffrement CFB écrit à part, pour vérifier le déchiffrement.
        let key = localize(AuthProtocol::Sha1, user.priv_master.as_ref().unwrap(), engine);
        let cipher = Aes128::new_from_slice(&key[..16]).unwrap();
        let mut feedback = [0u8; 16];
        feedback[..4].copy_from_slice(&7u32.to_be_bytes());
        feedback[4..8].copy_from_slice(&1234u32.to_be_bytes());
        feedback[8..].copy_from_slice(&salt);
        let mut encrypted = Vec::new();
        for chunk in plain.chunks(16) {
            let mut stream = aes::Block::from(feedback);
            cipher.encrypt_block(&mut stream);
            let block: Vec<u8> = chunk.iter().enumerate().map(|(i, b)| b ^ stream[i]).collect();
            if block.len() == 16 {
                feedback.copy_from_slice(&block);
            }
            encrypted.extend(block);
        }
        let back = decrypt(&user, engine, 7, 1234, &salt, &encrypted).unwrap();
        assert_eq!(back, plain);
        assert!(decrypt(&user, engine, 7, 1234, &salt[..4], &encrypted).is_none());
        let no_priv = UsmUser::new("carol", AuthProtocol::Sha1, "authpassword", None);
        assert!(decrypt(&no_priv, engine, 7, 1234, &salt, &encrypted).is_none());
    }

    #[test]
    fn protocols_parse_loosely() {
        assert_eq!(AuthProtocol::parse("SHA-256"), Some(AuthProtocol::Sha256));
        assert_eq!(AuthProtocol::parse("sha"), Some(AuthProtocol::Sha1));
        assert_eq!(AuthProtocol::parse("md5"), None);
        for protocol in AuthProtocol::ALL {
            assert_eq!(AuthProtocol::parse(protocol.as_str()), Some(protocol));
        }
    }
}
