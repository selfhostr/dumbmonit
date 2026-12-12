//! Quotas en mémoire, par fenêtre fixe d'une minute.
//!
//! Rien n'est écrit sur disque : un redémarrage remet les compteurs à zéro, ce
//! qui suffit à freiner un client trop bavard sans garder trace de qui que ce
//! soit. Le nombre de clés suivies est borné pour que la mémoire le soit aussi.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Nombre maximal de clés suivies par quota.
const MAX_KEYS: usize = 100_000;

/// Un quota : `limit` requêtes par `window` et par clé ; 0 le désactive.
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    state: Mutex<State>,
}

struct State {
    windows: HashMap<String, (Instant, u32)>,
    last_sweep: Instant,
}

impl RateLimiter {
    pub fn per_minute(limit: u32) -> Self {
        Self::new(limit, Duration::from_secs(60))
    }

    pub fn new(limit: u32, window: Duration) -> Self {
        let state = State { windows: HashMap::new(), last_sweep: Instant::now() };
        Self { limit, window, state: Mutex::new(state) }
    }

    /// Compte une requête pour `key`. `Err(secondes)` si le quota est atteint,
    /// avec le délai avant la prochaine fenêtre.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: &str, now: Instant) -> Result<(), u64> {
        if self.limit == 0 {
            return Ok(());
        }
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let window = self.window;
        if now.duration_since(state.last_sweep) >= window {
            state.windows.retain(|_, (start, _)| now.duration_since(*start) < window);
            state.last_sweep = now;
        }
        if !state.windows.contains_key(key) && state.windows.len() >= MAX_KEYS {
            // Table pleine de clés encore actives : on refuse plutôt que de
            // laisser la mémoire grossir sans fin.
            return Err(window.as_secs().max(1));
        }
        let entry = state.windows.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= self.limit {
            let left = window.saturating_sub(now.duration_since(entry.0));
            return Err(left.as_secs().max(1));
        }
        entry.1 += 1;
        Ok(())
    }
}

/// Clé de quota d'une adresse IP. Une IPv6 compte par préfixe /64 : un seul
/// abonné en a souvent des milliards à sa disposition.
pub fn ip_key(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_quota_bloque_puis_se_renouvelle() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let start = Instant::now();
        assert_eq!(limiter.check_at("a", start), Ok(()));
        assert_eq!(limiter.check_at("a", start), Ok(()));
        let blocked = limiter.check_at("a", start + Duration::from_secs(10));
        assert_eq!(blocked, Err(50));
        // Une autre clé a son propre compteur.
        assert_eq!(limiter.check_at("b", start), Ok(()));
        // Fenêtre suivante.
        assert_eq!(limiter.check_at("a", start + Duration::from_secs(61)), Ok(()));
    }

    #[test]
    fn zero_desactive_le_quota() {
        let limiter = RateLimiter::per_minute(0);
        for _ in 0..1000 {
            assert_eq!(limiter.check("a"), Ok(()));
        }
    }

    #[test]
    fn une_ipv6_compte_par_prefixe() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::9".parse().unwrap();
        assert_eq!(ip_key(a), ip_key(b));
        let mapped: IpAddr = "::ffff:203.0.113.7".parse().unwrap();
        assert_eq!(ip_key(mapped), "203.0.113.7");
    }
}
