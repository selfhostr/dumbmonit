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

/// Disques gardés au plus dans un relevé matériel d'agent.
pub const MAX_HARDWARE_DISKS: usize = 256;

/// Le matériel d'une machine, tel que l'agent Linux le lit dans `/sys` sans
/// droits particuliers : constructeur, modèle, carte mère et BIOS
/// (`/sys/class/dmi/id`), disques (`/sys/block`). Les numéros de série que
/// seul root peut lire sont absents quand l'agent n'en a pas le droit ; les
/// valeurs de remplissage des constructeurs (« To Be Filled By O.E.M. »)
/// sont écartées dès la lecture.
///
/// Voyage avec l'inventaire logiciel quotidien
/// ([`crate::SoftwareInventory::hardware`]) ; le serveur le range en faits
/// d'inventaire, jamais en étiquettes de séries.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HardwareInventory {
    /// `sys_vendor` : le constructeur de la machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_vendor: Option<String>,
    /// `product_name` : le modèle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_version: Option<String>,
    /// `product_serial`, lisible par root seulement sur la plupart des systèmes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bios_vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bios_version: Option<String>,
    /// Date du BIOS telle que le micrologiciel l'écrit (`03/14/2024`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bios_date: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disks: Vec<HardwareDisk>,
}

impl HardwareInventory {
    /// Vrai quand rien n'a pu être lu.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Un disque physique vu par le noyau (`/sys/block/<nom>`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HardwareDisk {
    /// Nom du périphérique : `sda`, `nvme0n1`, `vda`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Numéro de série, quand le noyau le rend lisible sans droits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Révision du micrologiciel du disque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Vrai pour un disque à plateaux, faux pour un SSD ; absent si le noyau ne
    /// le dit pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotational: Option<bool>,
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
