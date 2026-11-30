//! Tests du limiteur de tentatives.

use super::*;

#[test]
fn a_few_mistakes_are_forgiven() {
    let mut limiter = RateLimiter::new();
    let now = Instant::now();
    for _ in 0..FREE_ATTEMPTS {
        assert!(limiter.check(now).is_ok());
        limiter.record_failure(now);
    }
    assert!(limiter.check(now).is_ok(), "cinq fautes de frappe ne bloquent pas");
}

#[test]
fn persistence_is_punished_then_forgotten() {
    let mut limiter = RateLimiter::new();
    let now = Instant::now();
    for _ in 0..=FREE_ATTEMPTS {
        limiter.record_failure(now);
    }

    let wait = limiter.check(now).expect_err("le sixième échec bloque");
    assert!(wait > 0 && wait <= BASE_DELAY.as_secs() + 1, "attente annoncée : {wait}");

    // Le blocage s'efface de lui-même une fois le délai écoulé.
    assert!(limiter.check(now + BASE_DELAY).is_ok());
}

#[test]
fn the_delay_grows_but_stays_bounded() {
    let mut limiter = RateLimiter::new();
    let now = Instant::now();
    for _ in 0..40 {
        limiter.record_failure(now);
    }
    let wait = limiter.check(now).expect_err("toujours bloqué");
    assert!(wait <= MAX_DELAY.as_secs() + 1, "le blocage doit rester plafonné : {wait}");
}

#[test]
fn buckets_are_independent_per_address_and_per_account() {
    let mut buckets = Buckets::new();
    let now = Instant::now();
    let attacker = Key::Ip("203.0.113.7".parse().unwrap());
    let owner = Key::Ip("192.168.1.10".parse().unwrap());
    let attacker_ip = Some("203.0.113.7".parse().unwrap());
    let owner_ip = Some("192.168.1.10".parse().unwrap());
    let admin = Key::user("Admin", owner_ip);
    let jane_from_attacker = Key::user("jane", attacker_ip);
    let jane_from_owner = Key::user("jane", owner_ip);

    for _ in 0..=FREE_ATTEMPTS {
        buckets.record_failure(&[attacker.clone(), jane_from_attacker.clone()], now);
    }
    // L'adresse de l'attaquant est bloquée, quel que soit le compte visé.
    assert!(buckets.check(&[attacker.clone(), Key::user("admin", attacker_ip)], now).is_err());
    // Le compte visé ne l'est pas depuis une autre adresse : un inconnu ne
    // peut pas tenir son propriétaire dehors.
    assert!(buckets.check(&[owner.clone(), jane_from_owner.clone()], now).is_ok());
    assert!(buckets.check(&[owner.clone(), admin.clone()], now).is_ok());

    buckets.record_success(&[attacker.clone(), jane_from_attacker.clone()]);
    assert!(buckets.check(&[jane_from_attacker], now).is_ok());
    assert!(buckets.check(&[attacker], now).is_ok());
}

#[test]
fn idle_buckets_are_forgotten_once_the_table_grows() {
    let mut buckets = Buckets::new();
    let start = Instant::now();
    for i in 0..PURGE_ABOVE {
        buckets.record_failure(&[Key::user(&format!("u{i}"), None)], start);
    }
    assert!(buckets.buckets.len() >= PURGE_ABOVE);
    buckets.record_failure(&[Key::user("late", None)], start + IDLE + Duration::from_secs(1));
    assert!(buckets.buckets.len() < 10, "{}", buckets.buckets.len());
}

#[test]
fn a_successful_login_clears_the_slate() {
    let mut limiter = RateLimiter::new();
    let now = Instant::now();
    for _ in 0..=FREE_ATTEMPTS {
        limiter.record_failure(now);
    }
    limiter.record_success();
    assert!(limiter.check(now).is_ok());
}

/// Les seaux d'une tentative de connexion : adresse, couple, compte.
fn attempt(account: &str, ip: &str) -> Vec<Key> {
    let ip: IpAddr = ip.parse().unwrap();
    vec![Key::ip(ip), Key::user(account, Some(ip)), Key::account(account)]
}

#[test]
fn a_distributed_attack_is_slowed_down_per_account() {
    let mut buckets = Buckets::new();
    let now = Instant::now();
    // Une adresse neuve par essai : aucun seau d'adresse ne se ferme jamais.
    let mut throttled = None;
    for i in 0..=ACCOUNT_POLICY.free_attempts {
        let keys = attempt("Admin", &format!("198.51.100.{i}"));
        assert!(buckets.check(&keys, now).is_ok(), "essai {i}");
        if let Some(name) = buckets.record_failure(&keys, now) {
            throttled = Some(name);
        }
    }
    assert_eq!(throttled.as_deref(), Some("admin"), "la fermeture est signalée une fois");
    let wait = buckets.check(&attempt("admin", "203.0.113.200"), now).expect_err("compte freiné");
    assert!(wait <= ACCOUNT_POLICY.base_delay.as_secs() + 1, "{wait}");
    assert!(buckets.account_wait("ADMIN", now).is_some());
    // Le délai expire de lui-même : jamais de verrouillage définitif.
    let later = now + ACCOUNT_POLICY.base_delay;
    assert!(buckets.check(&attempt("admin", "203.0.113.200"), later).is_ok());
}

#[test]
fn the_account_delay_stays_capped() {
    let mut limiter = RateLimiter::new();
    let now = Instant::now();
    for _ in 0..200 {
        limiter.record_failure_with(now, &ACCOUNT_POLICY);
    }
    let wait = limiter.check(now).expect_err("bloqué");
    assert!(wait <= ACCOUNT_POLICY.max_delay.as_secs() + 1, "{wait}");
}

#[test]
fn a_known_address_is_never_held_out_by_the_account_bucket() {
    let mut buckets = Buckets::new();
    let now = Instant::now();
    buckets.record_success_at(&attempt("admin", "192.168.1.10"), now);
    for i in 0..40 {
        buckets.record_failure(&attempt("admin", &format!("198.51.100.{i}")), now);
    }
    assert!(buckets.check(&attempt("admin", "203.0.113.9"), now).is_err());
    assert!(
        buckets.check(&attempt("admin", "192.168.1.10"), now).is_ok(),
        "le propriétaire entre depuis une adresse où il s'est déjà connecté"
    );
    // Un administrateur efface le seau du compte.
    assert!(buckets.unlock_account("Admin"));
    assert!(buckets.check(&attempt("admin", "203.0.113.9"), now).is_ok());
    assert!(!buckets.unlock_account("admin"), "plus rien à effacer");
}

#[test]
fn ipv6_addresses_share_their_slash_64() {
    let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
    let b: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
    let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
    assert_eq!(Key::ip(a), Key::ip(b));
    assert_ne!(Key::ip(a), Key::ip(c));
    let mapped: IpAddr = "::ffff:192.0.2.7".parse().unwrap();
    assert_eq!(Key::ip(mapped), Key::Ip("192.0.2.7".parse().unwrap()));
}
