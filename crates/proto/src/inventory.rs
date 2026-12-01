//! Fiche d'inventaire d'un équipement : matériel, micrologiciels, système,
//! paquets. Un fait est une paire clé/valeur rangée dans une catégorie ; le
//! serveur compare chaque relevé au précédent et garde l'historique des
//! changements en SQL. Rien de tout cela ne devient une étiquette de série
//! (un numéro de série en étiquette multiplierait les séries).

use serde::{Deserialize, Serialize};

/// Constructeur, modèle, numéro de série, nom d'hôte.
pub const INVENTORY_SYSTEM: &str = "system";
/// BIOS, contrôleur de gestion, micrologiciel d'un équipement réseau.
pub const INVENTORY_FIRMWARE: &str = "firmware";
/// Système d'exploitation : nom, version, noyau, architecture.
pub const INVENTORY_OS: &str = "os";
/// Processeurs.
pub const INVENTORY_CPU: &str = "cpu";
/// Mémoire vive.
pub const INVENTORY_MEMORY: &str = "memory";
/// Disques.
pub const INVENTORY_DISK: &str = "disk";
/// Paquets et programmes installés.
pub const INVENTORY_PACKAGE: &str = "package";

/// Les catégories connues, dans l'ordre d'affichage.
pub const INVENTORY_CATEGORIES: [&str; 7] = [
    INVENTORY_SYSTEM,
    INVENTORY_FIRMWARE,
    INVENTORY_OS,
    INVENTORY_CPU,
    INVENTORY_MEMORY,
    INVENTORY_DISK,
    INVENTORY_PACKAGE,
];

/// Longueur maximale d'une clé, d'un libellé ou d'une valeur gardés.
pub const INVENTORY_MAX_TEXT: usize = 256;

/// Un fait relevé sur un équipement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InventoryFact {
    /// Une des catégories `INVENTORY_*`.
    pub category: String,
    /// Identité stable du fait dans sa catégorie (`serial_number`, `bios`,
    /// nom d'un paquet, emplacement d'un disque) : deux relevés qui portent la
    /// même clé parlent du même élément, seule la valeur change.
    pub key: String,
    /// Libellé lisible.
    pub label: String,
    /// Valeur : `PowerEdge R640`, `2.19.1`, `960 GB · SN123`.
    pub value: String,
}

impl InventoryFact {
    pub fn new(category: &str, key: &str, label: &str, value: impl Into<String>) -> Self {
        Self {
            category: category.to_string(),
            key: key.to_string(),
            label: label.to_string(),
            value: value.into(),
        }
    }

    /// Fait dont la clé sert aussi de libellé (paquets, disques).
    pub fn named(category: &str, name: &str, value: impl Into<String>) -> Self {
        Self::new(category, name, name, value)
    }
}

/// Une taille lisible, par puissances de `base` (1000 : disques, 1024 : mémoire).
fn scaled(bytes: f64, base: f64, units: [&str; 6]) -> String {
    if !bytes.is_finite() || bytes < 0.0 {
        return String::new();
    }
    let mut value = bytes;
    let mut unit = 0;
    while value >= base && unit < units.len() - 1 {
        value /= base;
        unit += 1;
    }
    if unit == 0 || (value - value.round()).abs() < 0.05 {
        format!("{} {}", value.round(), units[unit])
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// Capacité d'un disque, en unités décimales : `960 GB`, `1.9 TB`.
pub fn capacity_decimal(bytes: f64) -> String {
    scaled(bytes, 1000.0, ["B", "kB", "MB", "GB", "TB", "PB"])
}

/// Taille d'une mémoire, en unités binaires : `64 GiB`.
pub fn capacity_binary(bytes: f64) -> String {
    scaled(bytes, 1024.0, ["B", "KiB", "MiB", "GiB", "TiB", "PiB"])
}

/// Assemble les morceaux non vides d'une valeur : `Dell · 960 GB · SN123`.
pub fn join_parts(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacities_are_readable() {
        assert_eq!(capacity_decimal(960_000_000_000.0), "960 GB");
        assert_eq!(capacity_decimal(1_920_000_000_000.0), "1.9 TB");
        assert_eq!(capacity_binary(64.0 * 1024.0 * 1024.0 * 1024.0), "64 GiB");
        assert_eq!(capacity_binary(512.0), "512 B");
        assert_eq!(capacity_binary(f64::NAN), "");
    }

    #[test]
    fn parts_skip_the_empty_ones() {
        let parts = [Some("Dell".to_string()), None, Some(" ".to_string()), Some("SN1".into())];
        assert_eq!(join_parts(&parts), "Dell · SN1");
    }
}
