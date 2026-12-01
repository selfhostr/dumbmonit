//! Modèle de sécurité par utilisateur de SNMPv3 (USM), côté réception des
//! traps et des « inform » : clés tirées des mots de passe (RFC 3414, A.2),
//! localisées sur le moteur qui fait autorité, signature HMAC (SHA-1-96,
//! RFC 3414 ; SHA-2, RFC 7860) et chiffrement :
//!
//! - AES-128 en mode CFB (RFC 3826) ;
//! - AES-192 et AES-256 en mode CFB (draft-blumenthal-aes-usm-04), avec les
//!   deux extensions de clé répandues, au choix par utilisateur comme chez
//!   net-snmp : celle du brouillon de Blumenthal (`aes192`, `aes256` :
//!   `Kul ‖ H(Kul)`) et celle de Reeder, dite « 3DES » ou Cisco (`aes192c`,
//!   `aes256c` : la dérivation du mot de passe enchaînée sur la clé
//!   précédente, draft-reeder-snmpv3-usm-3desede-00) ;
//! - DES-CBC (RFC 3414, § 8), ancien, pour les équipements qui n'ont rien
//!   d'autre.
//!
//! Les utilisateurs sont déclarés côté serveur (`trap_users.rs`) ; la boucle de
//! réception lit l'ensemble courant par [`users`], que chaque modification
//! remplace d'un bloc ([`set_users`]). Le hachage d'un mot de passe (un
//! mégaoctet) est fait une fois, au chargement : par message, il ne reste que
//! la localisation (un hachage court) et le HMAC. L'extension de Reeder
//! demande un hachage d'un mégaoctet de plus par moteur : elle est gardée en
//! cache, par utilisateur et par moteur.
//!
//! Pour les « inform », c'est le récepteur qui fait autorité : son identifiant
//! de moteur ([`local_engine_id`]) est tiré de la clé d'instance, stable d'un
//! démarrage à l'autre, et son horloge ([`LOCAL_BOOTS`], [`local_time`]) suit
//! l'heure murale, sans rien à garder sur disque.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt};
use aes::{Aes128, Aes192, Aes256};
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

/// Protocole de chiffrement d'un utilisateur (authPriv).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivProtocol {
    /// DES-CBC (RFC 3414, § 8) : ancien, clé de 56 bits.
    Des,
    /// AES-128-CFB (RFC 3826).
    Aes128,
    /// AES-192-CFB, clé étendue selon Blumenthal (`Kul ‖ H(Kul)`).
    Aes192,
    /// AES-192-CFB, clé étendue selon Reeder (« 3DES », Cisco).
    Aes192Reeder,
    /// AES-256-CFB, clé étendue selon Blumenthal.
    Aes256,
    /// AES-256-CFB, clé étendue selon Reeder.
    Aes256Reeder,
}

impl PrivProtocol {
    pub const ALL: [PrivProtocol; 6] = [
        Self::Aes128,
        Self::Aes192,
        Self::Aes192Reeder,
        Self::Aes256,
        Self::Aes256Reeder,
        Self::Des,
    ];

    /// Nom rangé en base et servi par l'API, celui de net-snmp en minuscules.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Des => "des",
            Self::Aes128 => "aes",
            Self::Aes192 => "aes192",
            Self::Aes192Reeder => "aes192c",
            Self::Aes256 => "aes256",
            Self::Aes256Reeder => "aes256c",
        }
    }

    /// `aes` (ou `aes128`), `aes192`, `aes192c`, `aes256`, `aes256c`, `des`,
    /// en minuscules ou majuscules, avec ou sans tiret ; `-reeder`,
    /// `-cisco` ou `-3des` valent le suffixe `c`, `-blumenthal` rien.
    pub fn parse(raw: &str) -> Option<Self> {
        let key: String = raw
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .collect();
        let key = key.strip_suffix("cfb").unwrap_or(&key);
        match key {
            "aes" | "aes128" => Some(Self::Aes128),
            "aes192" | "aes192blumenthal" => Some(Self::Aes192),
            "aes192c" | "aes192reeder" | "aes192cisco" | "aes1923des" => Some(Self::Aes192Reeder),
            "aes256" | "aes256blumenthal" => Some(Self::Aes256),
            "aes256c" | "aes256reeder" | "aes256cisco" | "aes2563des" => Some(Self::Aes256Reeder),
            "des" | "descbc" | "cbcdes" => Some(Self::Des),
            _ => None,
        }
    }

    /// Octets de clé nécessaires : la clé AES, ou pour DES la clé (8 octets)
    /// suivie du pré-vecteur (8 octets).
    fn key_len(self) -> usize {
        match self {
            Self::Des | Self::Aes128 => 16,
            Self::Aes192 | Self::Aes192Reeder => 24,
            Self::Aes256 | Self::Aes256Reeder => 32,
        }
    }

    fn reeder(self) -> bool {
        matches!(self, Self::Aes192Reeder | Self::Aes256Reeder)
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

/// Clé de chiffrement localisée, étendue à la longueur que le protocole
/// demande. Une clé localisée assez longue (SHA-256 et au-delà pour AES-256)
/// n'est que tronquée : les deux extensions donnent alors la même clé.
///
/// - Blumenthal (draft-blumenthal-aes-usm-04, § 3.1.2.1) : `Kul ← Kul ‖ H(Kul)`
///   jusqu'à la longueur voulue ;
/// - Reeder (draft-reeder-snmpv3-usm-3desede-00, § 2.1) : `K1 = Kul`,
///   `K(n+1) = localize(password_to_key(Kn))`, concaténées.
pub fn privacy_key(
    auth: AuthProtocol,
    protocol: PrivProtocol,
    master: &[u8],
    engine_id: &[u8],
) -> Vec<u8> {
    let need = protocol.key_len();
    let mut key = localize(auth, master, engine_id);
    if protocol.reeder() {
        let mut last = key.clone();
        while key.len() < need {
            last = localize(auth, &password_to_key(auth, &last), engine_id);
            key.extend_from_slice(&last);
        }
    } else {
        while key.len() < need {
            let more = auth.digest(&[&key]);
            key.extend_from_slice(&more);
        }
    }
    key.truncate(need);
    key
}

/// Clés de chiffrement localisées gardées au plus, par utilisateur.
const MAX_CACHED_ENGINES: usize = 256;

/// Le chiffrement d'un utilisateur : protocole, clé maîtresse, et les clés
/// déjà localisées par moteur.
#[derive(Clone)]
struct Privacy {
    protocol: PrivProtocol,
    master: Vec<u8>,
    cache: Arc<Mutex<HashMap<Vec<u8>, Vec<u8>>>>,
}

/// Un utilisateur USM prêt à servir : ses clés maîtresses, pas ses mots de passe.
#[derive(Clone)]
pub struct UsmUser {
    pub name: String,
    pub auth: AuthProtocol,
    auth_master: Vec<u8>,
    /// `None` : authNoPriv seulement.
    privacy: Option<Privacy>,
}

impl std::fmt::Debug for UsmUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsmUser")
            .field("name", &self.name)
            .field("auth", &self.auth)
            .field("privacy", &self.privacy.as_ref().map(|p| p.protocol))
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
        privacy: Option<(PrivProtocol, &str)>,
    ) -> Self {
        Self {
            name: name.to_string(),
            auth,
            auth_master: password_to_key(auth, auth_password.as_bytes()),
            privacy: privacy.map(|(protocol, password)| Privacy {
                protocol,
                master: password_to_key(auth, password.as_bytes()),
                cache: Arc::default(),
            }),
        }
    }

    pub fn has_privacy(&self) -> bool {
        self.privacy.is_some()
    }

    pub fn privacy_protocol(&self) -> Option<PrivProtocol> {
        self.privacy.as_ref().map(|p| p.protocol)
    }

    /// Clé de chiffrement de cet utilisateur sur ce moteur (en cache).
    fn privacy_key(&self, engine_id: &[u8]) -> Option<(PrivProtocol, Vec<u8>)> {
        let privacy = self.privacy.as_ref()?;
        let mut cache = privacy.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(key) = cache.get(engine_id) {
            return Some((privacy.protocol, key.clone()));
        }
        let key = privacy_key(self.auth, privacy.protocol, &privacy.master, engine_id);
        if cache.len() >= MAX_CACHED_ENGINES {
            cache.clear();
        }
        cache.insert(engine_id.to_vec(), key.clone());
        Some((privacy.protocol, key))
    }
}

/// Vérifie la signature d'un message : HMAC du message entier, la place de la
/// signature remise à zéro, comparé en temps constant aux octets reçus.
pub fn verify(user: &UsmUser, engine_id: &[u8], message: &[u8], start: usize, end: usize) -> bool {
    if start > end || end > message.len() || end - start != user.auth.mac_len() {
        return false;
    }
    let key = localize(user.auth, &user.auth_master, engine_id);
    let mut blanked = message.to_vec();
    blanked[start..end].fill(0);
    let mac = user.auth.hmac(&key, &blanked);
    mac[..user.auth.mac_len()].ct_eq(&message[start..end]).into()
}

/// Signe un message à émettre : HMAC du message, la place de la signature
/// (`start..end`) à zéro, écrit à cette place. Faux si la place n'a pas la
/// longueur de la signature.
pub fn sign(
    user: &UsmUser,
    engine_id: &[u8],
    message: &mut [u8],
    start: usize,
    end: usize,
) -> bool {
    if start > end || end > message.len() || end - start != user.auth.mac_len() {
        return false;
    }
    let key = localize(user.auth, &user.auth_master, engine_id);
    message[start..end].fill(0);
    let mac = user.auth.hmac(&key, message);
    message[start..end].copy_from_slice(&mac[..user.auth.mac_len()]);
    true
}

/// Vecteur d'AES (RFC 3826, § 3.1.2.1) : `boots`, `time` (big-endian) et les
/// huit octets de `msgPrivacyParameters`.
fn aes_iv(boots: u32, time: u32, salt: &[u8]) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[..4].copy_from_slice(&boots.to_be_bytes());
    iv[4..8].copy_from_slice(&time.to_be_bytes());
    iv[8..].copy_from_slice(salt);
    iv
}

/// AES en mode CFB-128, dans un sens ou dans l'autre ; la longueur de la clé
/// choisit AES-128, -192 ou -256. Le dernier bloc, incomplet, n'est pas
/// complété : le texte chiffré a la longueur du clair.
fn aes_cfb(key: &[u8], iv: [u8; 16], data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    macro_rules! run {
        ($cipher:ty) => {{
            let cipher = <$cipher>::new_from_slice(key).ok()?;
            let mut feedback = iv;
            let mut out = Vec::with_capacity(data.len());
            for chunk in data.chunks(16) {
                let mut stream = aes::Block::from(feedback);
                cipher.encrypt_block(&mut stream);
                let block: Vec<u8> = chunk.iter().zip(stream.iter()).map(|(b, k)| b ^ k).collect();
                // Le bloc suivant repart du bloc chiffré ; le dernier,
                // incomplet, ne sert plus.
                if chunk.len() == 16 {
                    feedback.copy_from_slice(if encrypt { &block[..] } else { chunk });
                }
                out.extend_from_slice(&block);
            }
            Some(out)
        }};
    }
    match key.len() {
        16 => run!(Aes128),
        24 => run!(Aes192),
        32 => run!(Aes256),
        _ => None,
    }
}

/// DES-CBC (RFC 3414, § 8.1.1) : clé = les huit premiers octets de la clé
/// localisée, vecteur = les huit suivants (pré-vecteur) XOR le sel.
fn des_cbc(key: &[u8], salt: &[u8], data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    if key.len() < 16 || salt.len() != 8 || !data.len().is_multiple_of(8) {
        return None;
    }
    let cipher = des::Des::new_from_slice(&key[..8]).ok()?;
    let mut chain = [0u8; 8];
    for (at, byte) in chain.iter_mut().enumerate() {
        *byte = key[8 + at] ^ salt[at];
    }
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(8) {
        let mut block = [0u8; 8];
        block.copy_from_slice(chunk);
        if encrypt {
            for (at, byte) in block.iter_mut().enumerate() {
                *byte ^= chain[at];
            }
            let mut work = des::cipher::Block::<des::Des>::from(block);
            cipher.encrypt_block(&mut work);
            chain.copy_from_slice(&work);
            out.extend_from_slice(&work);
        } else {
            let mut work = des::cipher::Block::<des::Des>::from(block);
            cipher.decrypt_block(&mut work);
            for (at, byte) in work.iter().enumerate() {
                out.push(byte ^ chain[at]);
            }
            chain = block;
        }
    }
    Some(out)
}

/// Déchiffre un `encryptedPDU` avec le protocole de l'utilisateur, la clé
/// localisée sur `engine_id` (le moteur qui fait autorité), son horloge et
/// `msgPrivacyParameters` (`salt`). `None` : l'utilisateur n'a pas de
/// chiffrement, ou les paramètres sont faux (longueur du sel ; pour DES,
/// longueur qui n'est pas un multiple de huit).
pub fn decrypt(
    user: &UsmUser,
    engine_id: &[u8],
    boots: u32,
    time: u32,
    salt: &[u8],
    encrypted: &[u8],
) -> Option<Vec<u8>> {
    let (protocol, key) = user.privacy_key(engine_id)?;
    if salt.len() != 8 {
        return None;
    }
    match protocol {
        PrivProtocol::Des => des_cbc(&key, salt, encrypted, false),
        _ => aes_cfb(&key, aes_iv(boots, time, salt), encrypted, false),
    }
}

/// Chiffre un `scopedPDU` à émettre (réponse à un « inform ») : l'inverse de
/// [`decrypt`]. DES complète le clair par des zéros jusqu'à un multiple de
/// huit octets (RFC 3414, § 8.1.1.2 : le récepteur s'arrête à la longueur
/// BER).
pub fn encrypt(
    user: &UsmUser,
    engine_id: &[u8],
    boots: u32,
    time: u32,
    salt: &[u8],
    plain: &[u8],
) -> Option<Vec<u8>> {
    let (protocol, key) = user.privacy_key(engine_id)?;
    if salt.len() != 8 {
        return None;
    }
    match protocol {
        PrivProtocol::Des => {
            let mut padded = plain.to_vec();
            padded.resize(plain.len().div_ceil(8) * 8, 0);
            des_cbc(&key, salt, &padded, true)
        }
        _ => aes_cfb(&key, aes_iv(boots, time, salt), plain, true),
    }
}

/// Compteur des sels émis, tiré au hasard au démarrage puis incrémenté
/// (RFC 3826, § 3.1.2.1 ; RFC 3414, § 8.1.1.1).
static SALT: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(rand::random::<u64>()));

/// Sel d'un message chiffré à émettre : pour AES, un compteur de 64 bits ;
/// pour DES, `boots` suivi des 32 bits bas du compteur.
pub fn next_salt(user: &UsmUser, boots: u32) -> [u8; 8] {
    let counter = SALT.fetch_add(1, Ordering::Relaxed);
    match user.privacy_protocol() {
        Some(PrivProtocol::Des) => {
            let mut salt = [0u8; 8];
            salt[..4].copy_from_slice(&boots.to_be_bytes());
            salt[4..].copy_from_slice(&(counter as u32).to_be_bytes());
            salt
        }
        _ => counter.to_be_bytes(),
    }
}

// --------------------------------------------------------------------------
// Moteur local (récepteur des « inform »)
// --------------------------------------------------------------------------

/// `snmpEngineBoots` du récepteur : fixe. L'horloge ([`local_time`]) suit
/// l'heure murale depuis une époque fixe ; elle ne recule donc pas d'un
/// redémarrage à l'autre, ce qu'un compteur de démarrages ferait sans
/// stockage.
pub const LOCAL_BOOTS: u32 = 1;
/// Époque de l'horloge locale : 2024-01-01T00:00:00Z.
const LOCAL_EPOCH_SECS: i64 = 1_704_067_200;

/// `snmpEngineTime` du récepteur : secondes depuis [`LOCAL_EPOCH_SECS`],
/// bornées à `0..=2^31-1` (RFC 3414).
pub fn local_time() -> u32 {
    let now = chrono::Utc::now().timestamp();
    u32::try_from((now - LOCAL_EPOCH_SECS).clamp(0, i64::from(i32::MAX))).unwrap_or_default()
}

/// Identifiant de moteur tiré d'une graine (RFC 3411, `SnmpEngineID`) :
/// premier bit à 1, numéro d'entreprise nul, format 5 (octets fixés par
/// l'administrateur), puis douze octets de la graine.
pub fn engine_id_from_seed(seed: &[u8]) -> Vec<u8> {
    let mut id = vec![0x80, 0x00, 0x00, 0x00, 0x05];
    id.extend(seed.iter().take(12));
    id
}

/// Lit un identifiant de moteur écrit en hexadécimal (`80001f8880…`, avec ou
/// sans `0x`, deux-points ou espaces) : 5 à 32 octets (RFC 3411), ni tout à
/// zéro ni tout à `ff`.
pub fn parse_engine_id(raw: &str) -> Option<Vec<u8>> {
    let cleaned: String = raw
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-'))
        .collect();
    let bytes = hex::decode(cleaned).ok()?;
    let valid = (5..=32).contains(&bytes.len())
        && !bytes.iter().all(|b| *b == 0)
        && !bytes.iter().all(|b| *b == 0xff);
    valid.then_some(bytes)
}

static LOCAL_ENGINE: LazyLock<RwLock<Option<Arc<Vec<u8>>>>> = LazyLock::new(Default::default);

/// L'identifiant de moteur du récepteur, une fois connu.
pub fn local_engine_id() -> Option<Arc<Vec<u8>>> {
    LOCAL_ENGINE.read().ok().and_then(|held| held.clone())
}

/// Fixe l'identifiant de moteur du récepteur.
pub fn set_local_engine_id(id: Vec<u8>) {
    if let Ok(mut held) = LOCAL_ENGINE.write() {
        *held = Some(Arc::new(id));
    }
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

    /// Moteur des vecteurs de la RFC 3414 et des brouillons : 00…02.
    const ENGINE: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];

    #[test]
    fn keys_follow_the_rfc_3414_test_vectors() {
        // RFC 3414, A.3.2 : mot de passe « maplesyrup », moteur 00…02.
        let master = password_to_key(AuthProtocol::Sha1, b"maplesyrup");
        assert_eq!(hex(&master), "9fb5cc0381497b3793528939ff788d5d79145211");
        let local = localize(AuthProtocol::Sha1, &master, &ENGINE);
        assert_eq!(hex(&local), "6695febc9288e36282235fc7151f128497b38f3f");
    }

    #[test]
    fn blumenthal_extension_follows_the_draft_vector() {
        // draft-blumenthal-aes-usm-04, annexe A.1 : clé SHA-1 de 160 bits
        // étendue à 256 bits.
        let master = password_to_key(AuthProtocol::Sha1, b"maplesyrup");
        let key = privacy_key(AuthProtocol::Sha1, PrivProtocol::Aes256, &master, &ENGINE);
        assert_eq!(hex(&key), "6695febc9288e36282235fc7151f128497b38f3f505e07eb9af25568fa1f5dbe");
        let key = privacy_key(AuthProtocol::Sha1, PrivProtocol::Aes192, &master, &ENGINE);
        assert_eq!(hex(&key), "6695febc9288e36282235fc7151f128497b38f3f505e07eb");
    }

    #[test]
    fn reeder_extension_follows_the_draft_vector() {
        // draft-reeder-snmpv3-usm-3desede-00, annexe B.2 : 40 octets avec SHA,
        // dont AES-256 garde les 32 premiers.
        let master = password_to_key(AuthProtocol::Sha1, b"maplesyrup");
        let key = privacy_key(AuthProtocol::Sha1, PrivProtocol::Aes256Reeder, &master, &ENGINE);
        assert_eq!(hex(&key), "6695febc9288e36282235fc7151f128497b38f3f9b8b6d78936ba6e7d19dfd9c");
        let key = privacy_key(AuthProtocol::Sha1, PrivProtocol::Aes192Reeder, &master, &ENGINE);
        assert_eq!(hex(&key), "6695febc9288e36282235fc7151f128497b38f3f9b8b6d78");
    }

    #[test]
    fn a_long_localized_key_is_only_truncated() {
        // SHA-256 donne déjà 32 octets : les deux extensions se rejoignent.
        let master = password_to_key(AuthProtocol::Sha256, b"maplesyrup");
        let local = localize(AuthProtocol::Sha256, &master, &ENGINE);
        for protocol in [PrivProtocol::Aes256, PrivProtocol::Aes256Reeder] {
            assert_eq!(privacy_key(AuthProtocol::Sha256, protocol, &master, &ENGINE), local);
        }
        let short = privacy_key(AuthProtocol::Sha256, PrivProtocol::Aes128, &master, &ENGINE);
        assert_eq!(short, local[..16]);
    }

    #[test]
    fn aes_cfb_matches_an_independent_implementation() {
        // Valeurs calculées à part (Python, `cryptography`, AES-CFB128) :
        // clé 00 01 … , vecteur 10 11 … , clair « dumbmonit snmpv3 aes cfb
        // test vector » (40 octets : deux blocs pleins et un bloc partiel).
        let plain = b"dumbmonit snmpv3 aes cfb test vector!!!!";
        let iv: [u8; 16] = std::array::from_fn(|i| 0x10 + i as u8);
        let cases: [(usize, &str); 3] = [(16, AES128_CFB), (24, AES192_CFB), (32, AES256_CFB)];
        for (len, expected) in cases {
            let key: Vec<u8> = (0..len as u8).collect();
            let encrypted = aes_cfb(&key, iv, plain, true).unwrap();
            assert_eq!(hex(&encrypted), expected, "AES-{}", len * 8);
            assert_eq!(aes_cfb(&key, iv, &encrypted, false).unwrap(), plain);
        }
        assert!(aes_cfb(&[0; 20], iv, plain, true).is_none());
    }

    const AES128_CFB: &str =
        "638b82168cba6d07e42e9d7fe3e4e4a0d1d82021dfb563fce95cb3625f505bfa881e33748df5385e";
    const AES192_CFB: &str =
        "f7db561df2ad867ce925d5c79892391e9f9bc31353369f70bd3d6c272c9e6605a434ac4539c2848c";
    const AES256_CFB: &str =
        "8db682e8df5b3d8f8454efb85b97debd16ed570b9bccdaeb4dcdbd584790ce1d902f3956f8485522";

    #[test]
    fn aes_cfb_follows_the_nist_vector() {
        // NIST SP 800-38A, F.3.13 (CFB128-AES128.Encrypt), premier bloc.
        let key = hex_bytes("2b7e151628aed2a6abf7158809cf4f3c");
        let iv: [u8; 16] = std::array::from_fn(|i| i as u8);
        let plain = hex_bytes("6bc1bee22e409f96e93d7e117393172a");
        let encrypted = aes_cfb(&key, iv, &plain, true).unwrap();
        assert_eq!(hex(&encrypted), "3b3fd92eb72dad20333449f8e83cfb4a");
    }

    #[test]
    fn des_cbc_matches_an_independent_implementation() {
        // Valeurs calculées à part (Python, `cryptography`, TripleDES à clé
        // répétée = DES) : clé 01 23 45 67 89 ab cd ef, pré-vecteur
        // fe dc ba 98 76 54 32 10, sel 00 00 00 01 00 00 00 02.
        let key = hex_bytes("0123456789abcdeffedcba9876543210");
        let salt = hex_bytes("0000000100000002");
        let plain = b"sixteen bytes!!!";
        let encrypted = des_cbc(&key, &salt, plain, true).unwrap();
        assert_eq!(hex(&encrypted), DES_CBC);
        assert_eq!(des_cbc(&key, &salt, &encrypted, false).unwrap(), plain);
        assert!(des_cbc(&key, &salt, &plain[..15], false).is_none(), "not a multiple of 8");
        assert!(des_cbc(&key, &salt[..4], plain, false).is_none(), "salt of 8 bytes");
    }

    const DES_CBC: &str = "cb2db4c9518a178095c621cc2e37e214";

    fn hex_bytes(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn a_signed_message_verifies_and_a_tampered_one_does_not() {
        let user = UsmUser::new("alice", AuthProtocol::Sha256, "correct horse", None);
        let engine = b"\x80\x00\x1f\x88\x04engine";
        let mut message = b"0123456789-signature-goes-here-------------rest".to_vec();
        let (start, end) = (11, 11 + AuthProtocol::Sha256.mac_len());
        assert!(sign(&user, engine, &mut message, start, end));
        assert!(verify(&user, engine, &message, start, end));

        let mut tampered = message.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(!verify(&user, engine, &tampered, start, end));
        assert!(!verify(&user, b"other", &message, start, end), "the key is engine-bound");
        assert!(!verify(&user, engine, &message, start, end - 1), "wrong length");
        assert!(!sign(&user, engine, &mut message, start, end - 1), "wrong length");
    }

    #[test]
    fn every_privacy_protocol_round_trips() {
        let engine = b"engine-id";
        let plain = b"a scoped PDU longer than one AES block, to cross the boundary".to_vec();
        // SHA-1 étend les clés AES-192 et AES-256, SHA-512 les tronque.
        for auth in [AuthProtocol::Sha1, AuthProtocol::Sha512] {
            for protocol in PrivProtocol::ALL {
                let user = UsmUser::new("bob", auth, "authpassword", Some((protocol, "privpass")));
                let salt = next_salt(&user, 7);
                let encrypted = encrypt(&user, engine, 7, 1234, &salt, &plain).unwrap();
                let back = decrypt(&user, engine, 7, 1234, &salt, &encrypted).unwrap();
                // DES complète par des zéros : le clair est en tête.
                assert_eq!(&back[..plain.len()], &plain[..], "{auth:?} {protocol:?}");
                assert!(decrypt(&user, engine, 7, 1234, &salt[..4], &encrypted).is_none());
                // Une autre clé ne rend pas le clair.
                let other_privacy = Some((protocol, "otherpass"));
                let other = UsmUser::new("bob", auth, "authpassword", other_privacy);
                let wrong = decrypt(&other, engine, 7, 1234, &salt, &encrypted).unwrap();
                assert_ne!(&wrong[..plain.len()], &plain[..]);
            }
        }
        let no_priv = UsmUser::new("carol", AuthProtocol::Sha1, "authpassword", None);
        assert!(decrypt(&no_priv, engine, 7, 1234, &[0; 8], &plain).is_none());
    }

    #[test]
    fn des_salt_starts_with_the_engine_boots() {
        let privacy = Some((PrivProtocol::Des, "privpass"));
        let user = UsmUser::new("d", AuthProtocol::Sha1, "authpassword", privacy);
        let salt = next_salt(&user, 0x0102_0304);
        assert_eq!(&salt[..4], &[1, 2, 3, 4]);
        let other = next_salt(&user, 0x0102_0304);
        assert_ne!(salt, other, "the counter moves");
    }

    #[test]
    fn protocols_parse_loosely() {
        assert_eq!(AuthProtocol::parse("SHA-256"), Some(AuthProtocol::Sha256));
        assert_eq!(AuthProtocol::parse("sha"), Some(AuthProtocol::Sha1));
        assert_eq!(AuthProtocol::parse("md5"), None);
        for protocol in AuthProtocol::ALL {
            assert_eq!(AuthProtocol::parse(protocol.as_str()), Some(protocol));
        }
        for protocol in PrivProtocol::ALL {
            assert_eq!(PrivProtocol::parse(protocol.as_str()), Some(protocol));
        }
        assert_eq!(PrivProtocol::parse("AES-128"), Some(PrivProtocol::Aes128));
        assert_eq!(PrivProtocol::parse("AES-256-Reeder"), Some(PrivProtocol::Aes256Reeder));
        assert_eq!(PrivProtocol::parse("AES192C"), Some(PrivProtocol::Aes192Reeder));
        assert_eq!(PrivProtocol::parse("DES-CBC"), Some(PrivProtocol::Des));
        assert_eq!(PrivProtocol::parse("3des"), None);
    }

    #[test]
    fn engine_ids_are_checked() {
        let id = engine_id_from_seed(&[7u8; 32]);
        assert_eq!(id.len(), 17);
        assert_eq!(&id[..5], &[0x80, 0, 0, 0, 5]);
        let spaced = parse_engine_id("0x80001f8803 0011 2233");
        assert_eq!(spaced, Some(hex_bytes("80001f880300112233")));
        assert_eq!(parse_engine_id("80:00:1f:88:04"), Some(hex_bytes("80001f8804")));
        assert!(parse_engine_id("8000").is_none(), "too short");
        assert!(parse_engine_id("0000000000").is_none(), "all zeros");
        assert!(parse_engine_id("ffffffffff").is_none(), "all ff");
        assert!(parse_engine_id("not hex").is_none());
        assert!(local_time() > 60_000_000, "seconds since 2024");
    }
}
