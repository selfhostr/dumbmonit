//! Dimensionnement automatique de la mémoire des VictoriaMetrics embarqués.
//!
//! Un parc de huit moniteurs n'a pas besoin de 256 Mo de caches : le budget
//! se déduit du nombre de cibles actives (les agents sont des cibles de type
//! `agent`), une seule fois au démarrage. Un réglage explicite
//! (`DUMBMONIT_VM_MEMORY`, `DUMBMONIT_VM_LONG_MEMORY`) l'emporte toujours.

const MB: u64 = 1024 * 1024;

/// En dessous : petit parc.
pub const SMALL_FLEET: i64 = 50;
/// En dessous : parc moyen ; au-delà, les valeurs historiques.
pub const MEDIUM_FLEET: i64 = 500;

/// Budgets retenus pour les deux processus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmMemoryPlan {
    /// Valeur de `-memory.allowedBytes` du magasin principal.
    pub main: String,
    /// Valeur de `-memory.allowedBytes` du magasin long terme.
    pub long: String,
    /// `GOMEMLIMIT` (octets) à donner au magasin principal, si dimensionné
    /// automatiquement sur un petit parc.
    pub main_go_limit: Option<u64>,
    /// Idem pour le magasin long terme.
    pub long_go_limit: Option<u64>,
}

/// Vrai pour `auto` (ou rien) : le serveur choisit.
fn is_auto(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value.eq_ignore_ascii_case("auto")
}

/// Lit une taille à la façon de VictoriaMetrics : `64MB`, `512KiB`, `1GB`,
/// `1048576`. `None` si elle n'est pas comprise.
pub fn parse_bytes(value: &str) -> Option<u64> {
    let value = value.trim();
    let split = value.find(|c: char| !c.is_ascii_digit()).unwrap_or(value.len());
    let (digits, unit) = value.split_at(split);
    let number: u64 = digits.parse().ok()?;
    let factor: u64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "kb" | "kib" | "k" => 1024,
        "mb" | "mib" | "m" => MB,
        "gb" | "gib" | "g" => 1024 * MB,
        _ => return None,
    };
    number.checked_mul(factor)
}

/// Budgets automatiques `(principal, long terme)` en Mo selon la taille du parc.
fn auto_sizes(fleet: i64) -> (u64, u64) {
    if fleet < SMALL_FLEET {
        (64, 32)
    } else if fleet < MEDIUM_FLEET {
        (128, 48)
    } else {
        (256, 64)
    }
}

/// Calcule les budgets. `main_setting` et `long_setting` sont les valeurs des
/// variables d'environnement (`auto` ou vide = automatique).
pub fn plan(fleet: i64, main_setting: &str, long_setting: &str) -> VmMemoryPlan {
    let (main_mb, long_mb) = auto_sizes(fleet);
    let small = fleet < SMALL_FLEET;
    // Le ramasse-miettes de Go rend la mémoire plus tôt avec une limite douce
    // à deux fois le budget des caches (le reste : index, parts en fusion).
    let resolve = |setting: &str, auto_mb: u64| -> (String, Option<u64>) {
        if is_auto(setting) {
            (format!("{auto_mb}MB"), small.then_some(auto_mb * 2 * MB))
        } else {
            (setting.trim().to_string(), None)
        }
    };
    let (main, main_go_limit) = resolve(main_setting, main_mb);
    let (long, long_go_limit) = resolve(long_setting, long_mb);
    VmMemoryPlan { main, long, main_go_limit, long_go_limit }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_follows_the_fleet_size() {
        let small = plan(8, "auto", "auto");
        assert_eq!((small.main.as_str(), small.long.as_str()), ("64MB", "32MB"));
        assert_eq!(small.main_go_limit, Some(128 * MB));
        assert_eq!(small.long_go_limit, Some(64 * MB));

        let medium = plan(50, "auto", "auto");
        assert_eq!((medium.main.as_str(), medium.long.as_str()), ("128MB", "48MB"));
        assert_eq!(medium.main_go_limit, None);

        let large = plan(500, "", "");
        assert_eq!((large.main.as_str(), large.long.as_str()), ("256MB", "64MB"));
        assert_eq!(plan(49, "auto", "auto").main, "64MB");
        assert_eq!(plan(499, "auto", "auto").main, "128MB");
        assert_eq!(plan(0, "auto", "auto").main, "64MB");
    }

    #[test]
    fn an_explicit_setting_wins_and_skips_the_go_tuning() {
        let plan = plan(3, "512MB", " AUTO ");
        assert_eq!(plan.main, "512MB");
        assert_eq!(plan.main_go_limit, None);
        assert_eq!(plan.long, "32MB");
        assert_eq!(plan.long_go_limit, Some(64 * MB));
    }

    #[test]
    fn sizes_are_parsed_like_victoriametrics() {
        assert_eq!(parse_bytes("64MB"), Some(64 * MB));
        assert_eq!(parse_bytes("1GiB"), Some(1024 * MB));
        assert_eq!(parse_bytes("512kb"), Some(512 * 1024));
        assert_eq!(parse_bytes("1048576"), Some(MB));
        assert_eq!(parse_bytes(" 8 MB "), Some(8 * MB));
        assert_eq!(parse_bytes("beaucoup"), None);
        assert_eq!(parse_bytes("12XB"), None);
        assert_eq!(parse_bytes(""), None);
    }
}
