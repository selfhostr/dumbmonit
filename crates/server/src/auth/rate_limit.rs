//! Limitation des tentatives de connexion.
//!
//! Un mot de passe sans limitation se casse par force brute : rien n'empêcherait
//! un script de tenter des milliers de combinaisons par minute. Le coût
//! d'Argon2id ralentit déjà l'attaquant ; ces compteurs le bloquent.
//!
//! Chaque tentative est comptée dans **trois seaux** : celui de l'adresse du
//! client, celui du couple (compte visé, adresse), et celui du compte seul. Le
//! premier arrête un script qui balaie des comptes depuis une adresse ; le
//! deuxième freine l'essai répété d'un même compte ; le troisième ralentit une
//! attaque répartie sur des milliers d'adresses (un /64 IPv6, un botnet), mot
//! de passe comme second facteur.
//!
//! Le seau du compte ne doit pas devenir un moyen de tenir l'administrateur
//! dehors en échouant exprès. Il est donc :
//!
//! - **plus tolérant** ([`ACCOUNT_POLICY`]) et **plafonné** : jamais plus d'un
//!   quart d'heure d'attente, jamais de verrouillage définitif ;
//! - **ignoré depuis une adresse connue** : une adresse d'où le compte s'est
//!   déjà connecté avec succès (ces trente derniers jours, depuis le démarrage)
//!   n'est pas ralentie par les échecs venus d'ailleurs ;
//! - **effacé** par une connexion réussie, ou par un administrateur
//!   (`POST /api/users/{id}/unlock`).
//!
//! Les adresses IPv6 des seaux de connexion sont regroupées par /64
//! ([`Key::ip`]) : c'est le bloc que reçoit n'importe quel abonné ou VPS, et
//! compter par /128 offrirait à l'attaquant 2⁶⁴ seaux neufs.
//!
//! Tout est **en mémoire** : une instance est un processus unique, et écrire
//! chaque échec en base pour survivre à un redémarrage n'apporterait rien —
//! redémarrer le serveur est déjà hors de portée de l'attaquant qu'on vise ici.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

/// Nombre d'échecs tolérés avant le premier blocage. Une faute de frappe, un
/// gestionnaire de mots de passe qui remplit le mauvais champ : cela arrive.
const FREE_ATTEMPTS: u32 = 5;
/// Durée du premier blocage, doublée à chaque échec supplémentaire.
const BASE_DELAY: Duration = Duration::from_secs(30);
/// Plafond : au-delà, l'attaque est déjà rendue absurde et l'on ne pénalise plus
/// que le propriétaire légitime.
const MAX_DELAY: Duration = Duration::from_secs(300);

/// Paliers d'un seau : essais gratuits, premier blocage, plafond.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub free_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

/// Seaux d'adresse et de couple (compte, adresse).
pub const DEFAULT_POLICY: Policy =
    Policy { free_attempts: FREE_ATTEMPTS, base_delay: BASE_DELAY, max_delay: MAX_DELAY };

/// Seau du compte seul, toutes adresses confondues : assez d'essais pour
/// qu'une équipe qui se trompe ne le déclenche pas, une minute qui double
/// ensuite, et jamais plus d'un quart d'heure. Une attaque répartie tombe ainsi
/// à quatre essais par heure environ, mots de passe et codes TOTP confondus.
pub const ACCOUNT_POLICY: Policy = Policy {
    free_attempts: 10,
    base_delay: Duration::from_secs(60),
    max_delay: Duration::from_secs(15 * 60),
};

pub struct RateLimiter {
    consecutive_failures: u32,
    blocked_until: Option<Instant>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self { consecutive_failures: 0, blocked_until: None }
    }

    /// Autorise ou refuse une tentative. En cas de refus, renvoie le nombre de
    /// secondes à attendre — que l'on communique au client dans `Retry-After`.
    pub fn check(&mut self, now: Instant) -> Result<(), u64> {
        match self.blocked_until {
            Some(until) if now < until => {
                // Arrondi vers le haut : annoncer « 0 seconde » inviterait à
                // réessayer immédiatement, pour être refusé de nouveau.
                Err((until - now).as_secs() + 1)
            }
            _ => Ok(()),
        }
    }

    pub fn record_failure(&mut self, now: Instant) {
        self.record_failure_with(now, &DEFAULT_POLICY);
    }

    /// Compte un échec selon `policy`. Vrai quand cet échec est celui qui
    /// ferme le seau pour la première fois : de quoi l'inscrire au journal une
    /// fois, pas à chaque essai.
    pub fn record_failure_with(&mut self, now: Instant, policy: &Policy) -> bool {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures <= policy.free_attempts {
            return false;
        }
        let steps = self.consecutive_failures - policy.free_attempts - 1;
        let factor = 2u32.saturating_pow(steps.min(16));
        let delay = policy.base_delay.saturating_mul(factor).min(policy.max_delay);
        self.blocked_until = Some(now + delay);
        steps == 0
    }

    /// Une connexion réussie efface l'ardoise : le propriétaire qui finit par
    /// retrouver son mot de passe n'a pas à purger un compteur.
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.blocked_until = None;
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

/// Ce sur quoi porte un compteur.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    /// Adresse du client, telle que [`crate::auth::client_ip`] l'a établie.
    Ip(IpAddr),
    /// Compte visé (en minuscules — les identifiants ne distinguent pas la
    /// casse), depuis une adresse donnée.
    User(String, Option<IpAddr>),
    /// Compte visé, d'où que vienne la tentative (voir [`ACCOUNT_POLICY`]).
    Account(String),
}

impl Key {
    pub fn user(username: &str, ip: Option<IpAddr>) -> Self {
        Self::User(username.trim().to_lowercase(), ip)
    }

    pub fn account(username: &str) -> Self {
        Self::Account(username.trim().to_lowercase())
    }

    /// Seau d'une adresse de connexion : IPv4 telle quelle, IPv6 réduite à son
    /// /64 (une IPv4 transportée en IPv6 est ramenée à elle-même).
    pub fn ip(ip: IpAddr) -> Self {
        Self::Ip(network_of(ip))
    }

    fn policy(&self) -> &'static Policy {
        match self {
            Self::Account(_) => &ACCOUNT_POLICY,
            _ => &DEFAULT_POLICY,
        }
    }
}

/// L'adresse, ou son /64 pour une IPv6.
pub fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

/// Seaux indépendants, un par [`Key`], purgés au fil de l'eau.
///
/// Un seau qui ne bloque plus et n'a pas d'échec récent est oublié : la table ne
/// grossit pas avec le nombre d'adresses qui ont un jour frappé au port.
pub struct Buckets {
    buckets: HashMap<Key, (RateLimiter, Instant)>,
    /// Adresses (réseaux) d'où chaque compte s'est connecté avec succès, avec
    /// l'heure : elles échappent au seau du compte.
    known: HashMap<String, Vec<(IpAddr, Instant)>>,
}

/// Au-delà, un seau inactif est retiré à la prochaine purge.
const IDLE: Duration = Duration::from_secs(15 * 60);
/// Nombre de seaux au-delà duquel une purge est tentée à chaque écriture.
const PURGE_ABOVE: usize = 4_096;
/// Durée pendant laquelle une adresse reste « connue » d'un compte.
const KNOWN_FOR: Duration = Duration::from_secs(30 * 24 * 3600);
/// Adresses connues gardées par compte (les plus récentes).
const KNOWN_MAX: usize = 16;

impl Buckets {
    pub fn new() -> Self {
        Self { buckets: HashMap::new(), known: HashMap::new() }
    }

    /// Autorise ou refuse une tentative : il suffit qu'un des seaux bloque. Le
    /// seau d'un compte est ignoré quand l'adresse de la tentative lui est
    /// connue.
    pub fn check(&mut self, keys: &[Key], now: Instant) -> Result<(), u64> {
        let address = address_of(keys);
        let mut wait = 0;
        for key in keys {
            if let Key::Account(name) = key
                && self.is_known(name, address, now)
            {
                continue;
            }
            if let Some((bucket, _)) = self.buckets.get_mut(key)
                && let Err(seconds) = bucket.check(now)
            {
                wait = wait.max(seconds);
            }
        }
        if wait > 0 { Err(wait) } else { Ok(()) }
    }

    /// Compte un échec dans chaque seau. Rend le compte dont le seau vient de
    /// se fermer pour la première fois, à inscrire au journal d'audit.
    pub fn record_failure(&mut self, keys: &[Key], now: Instant) -> Option<String> {
        let address = address_of(keys);
        let mut throttled = None;
        for key in keys {
            // Depuis une adresse connue, le propriétaire qui se trompe ne
            // noircit pas le seau commun : les seaux de son adresse suffisent.
            if let Key::Account(name) = key
                && self.is_known(name, address, now)
            {
                continue;
            }
            let entry =
                self.buckets.entry(key.clone()).or_insert_with(|| (RateLimiter::new(), now));
            let closed = entry.0.record_failure_with(now, key.policy());
            entry.1 = now;
            if closed && let Key::Account(name) = key {
                throttled = Some(name.clone());
            }
        }
        self.purge(now);
        throttled
    }

    /// Une connexion réussie efface l'ardoise des seaux concernés, et retient
    /// l'adresse comme connue du compte.
    pub fn record_success(&mut self, keys: &[Key]) {
        self.record_success_at(keys, Instant::now());
    }

    pub fn record_success_at(&mut self, keys: &[Key], now: Instant) {
        let address = address_of(keys);
        for key in keys {
            self.buckets.remove(key);
            if let (Key::Account(name), Some(address)) = (key, address) {
                let known = self.known.entry(name.clone()).or_default();
                known.retain(|(ip, at)| *ip != address && now.duration_since(*at) < KNOWN_FOR);
                known.push((address, now));
                if known.len() > KNOWN_MAX {
                    known.remove(0);
                }
            }
        }
    }

    /// Attente restante imposée au compte par son seau, toutes adresses
    /// confondues (pour l'écran des comptes).
    pub fn account_wait(&mut self, username: &str, now: Instant) -> Option<u64> {
        let (bucket, _) = self.buckets.get_mut(&Key::account(username))?;
        bucket.check(now).err()
    }

    /// Efface le seau d'un compte : le geste de l'administrateur qui débloque
    /// un collègue. Vrai s'il y avait quelque chose à effacer.
    pub fn unlock_account(&mut self, username: &str) -> bool {
        self.buckets.remove(&Key::account(username)).is_some()
    }

    fn is_known(&self, account: &str, address: Option<IpAddr>, now: Instant) -> bool {
        let Some(address) = address else { return false };
        self.known.get(account).is_some_and(|known| {
            known.iter().any(|(ip, at)| *ip == address && now.duration_since(*at) < KNOWN_FOR)
        })
    }

    fn purge(&mut self, now: Instant) {
        if self.buckets.len() < PURGE_ABOVE {
            return;
        }
        self.buckets.retain(|_, (bucket, last)| {
            bucket.check(now).is_err() || now.duration_since(*last) < IDLE
        });
        self.known.retain(|_, known| {
            known.retain(|(_, at)| now.duration_since(*at) < KNOWN_FOR);
            !known.is_empty()
        });
    }
}

impl Default for Buckets {
    fn default() -> Self {
        Self::new()
    }
}

/// L'adresse de la tentative, telle que le seau d'adresse la porte.
fn address_of(keys: &[Key]) -> Option<IpAddr> {
    keys.iter().find_map(|key| match key {
        Key::Ip(ip) => Some(network_of(*ip)),
        _ => None,
    })
}

#[cfg(test)]
mod tests;
