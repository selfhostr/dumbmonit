//! Matériel de la machine pour la fiche d'inventaire : constructeur, modèle,
//! carte mère et BIOS (`/sys/class/dmi/id`), disques (`/sys/block`).
//!
//! Tout se lit sans droits particuliers, sauf les numéros de série de la
//! machine et de la carte mère, que le noyau réserve à root : ils ne sont
//! relevés que si le fichier est lisible. Rien n'est exécuté. Le relevé part
//! avec l'inventaire logiciel quotidien ([`crate::collect::inventory`]) ; la
//! lecture se teste sur une arborescence jetable ([`Root::under`]).
//!
//! Hors Linux, `/sys` n'existe pas : le relevé est vide et n'est pas envoyé.

// Seul l'inventaire Linux s'en sert ; ailleurs, seuls les tests l'appellent.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::{Path, PathBuf};

use dumbmonit_proto::{HardwareDisk, HardwareInventory, MAX_HARDWARE_DISKS};

/// Longueur maximale d'une valeur gardée.
const MAX_TEXT: usize = 128;

/// Valeurs de remplissage des constructeurs, en minuscules : elles ne disent
/// rien de la machine.
const PLACEHOLDERS: &[&str] = &[
    "to be filled by o.e.m.",
    "to be filled by oem",
    "default string",
    "system product name",
    "system manufacturer",
    "system version",
    "system serial number",
    "base board serial number",
    "chassis serial number",
    "not specified",
    "not applicable",
    "not available",
    "none",
    "n/a",
    "na",
    "oem",
    "o.e.m.",
    "invalid",
    "unknown",
    "empty",
    "x.x",
    "0123456789",
    "123456789",
];

/// Préfixes des périphériques de bloc qui ne sont pas des disques : boucles,
/// mémoire, volumes logiques et RAID logiciel, lecteurs optiques et de
/// disquettes, périphériques réseau, volumes ZFS.
const VIRTUAL_PREFIXES: &[&str] =
    &["loop", "ram", "zram", "dm-", "md", "sr", "fd", "nbd", "zd", "rbd", "drbd"];

/// Racine des chemins lus : `/` sur la machine, un répertoire jetable en test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    root: PathBuf,
}

impl Root {
    pub fn system() -> Self {
        Self { root: PathBuf::from("/") }
    }

    #[cfg(test)]
    pub fn under(root: &Path) -> Self {
        Self { root: root.to_path_buf() }
    }

    fn at(&self, absolute: &str) -> PathBuf {
        self.root.join(absolute.trim_start_matches('/'))
    }
}

/// Relève le matériel. `None` quand rien n'a pu être lu (hors Linux, conteneur
/// sans `/sys`).
pub fn read(root: &Root) -> Option<HardwareInventory> {
    let dmi = |file: &str| read_text(&root.at(&format!("/sys/class/dmi/id/{file}")));
    let hardware = HardwareInventory {
        system_vendor: dmi("sys_vendor"),
        product_name: dmi("product_name"),
        product_version: dmi("product_version"),
        product_serial: dmi("product_serial"),
        board_vendor: dmi("board_vendor"),
        board_name: dmi("board_name"),
        board_version: dmi("board_version"),
        board_serial: dmi("board_serial"),
        bios_vendor: dmi("bios_vendor"),
        bios_version: dmi("bios_version"),
        bios_date: dmi("bios_date"),
        disks: read_disks(root),
    };
    (!hardware.is_empty()).then_some(hardware)
}

/// Une valeur utile, ou rien : caractères de contrôle et espaces retirés,
/// longueur bornée, valeurs de remplissage écartées.
pub fn clean(text: &str) -> Option<String> {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    let text = text.trim();
    if text.is_empty() || is_placeholder(text) {
        return None;
    }
    Some(text.chars().take(MAX_TEXT).collect())
}

/// Vrai pour une valeur de remplissage : un texte connu, ou un numéro fait
/// seulement de zéros (`00000000`) ou de `F` (`FFFFFFFF`).
fn is_placeholder(text: &str) -> bool {
    if PLACEHOLDERS.contains(&text.to_ascii_lowercase().as_str()) {
        return true;
    }
    let compact: Vec<char> = text.chars().filter(char::is_ascii_alphanumeric).collect();
    !compact.is_empty()
        && (compact.iter().all(|c| *c == '0')
            || (compact.len() >= 4 && compact.iter().all(|c| c.eq_ignore_ascii_case(&'f'))))
}

/// Le contenu d'un fichier, sans les blancs autour ; rien s'il est vide ou
/// illisible (absent, réservé à root).
fn read_trimmed(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Un texte descriptif (modèle, constructeur, série), nettoyé par [`clean`].
fn read_text(path: &Path) -> Option<String> {
    read_trimmed(path).and_then(|text| clean(&text))
}

/// Vrai pour un nom de périphérique de bloc qui peut être un disque.
pub fn is_disk_name(name: &str) -> bool {
    if name.is_empty() || VIRTUAL_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
        return false;
    }
    // Les zones de démarrage d'une carte eMMC sont des périphériques à part.
    !(name.starts_with("mmcblk") && (name.contains("boot") || name.contains("rpmb")))
}

/// Les disques, rangés par nom (`sda` avant `sdb`, `nvme2n1` avant `nvme10n1`).
fn read_disks(root: &Root) -> Vec<HardwareDisk> {
    let Ok(entries) = std::fs::read_dir(root.at("/sys/block")) else { return Vec::new() };
    let mut disks: Vec<HardwareDisk> = entries
        .flatten()
        .filter_map(|entry| read_disk(&entry.path(), &entry.file_name().to_string_lossy()))
        .collect();
    disks.sort_by_key(|disk| natural_key(&disk.name));
    disks.truncate(MAX_HARDWARE_DISKS);
    disks
}

/// Un disque, ou rien pour un périphérique virtuel, amovible ou vide.
fn read_disk(block: &Path, name: &str) -> Option<HardwareDisk> {
    if !is_disk_name(name) {
        return None;
    }
    // Sans `device`, c'est un périphérique virtuel (volume logique, RAID…).
    let device = block.join("device");
    if !device.exists() {
        return None;
    }
    // Clé USB, lecteur de cartes : pas un disque de la machine.
    if read_trimmed(&block.join("removable")).as_deref() == Some("1") {
        return None;
    }
    let size_bytes = read_trimmed(&block.join("size"))
        .and_then(|text| text.parse::<u64>().ok())
        .map(|sectors| sectors.saturating_mul(512))
        .filter(|bytes| *bytes > 0)?;
    // Un disque SATA se présente sous le fournisseur générique « ATA ».
    let vendor = read_text(&device.join("vendor")).filter(|vendor| vendor != "ATA");
    let serial = read_text(&device.join("serial"))
        .or_else(|| read_text(&block.join("serial")))
        .or_else(|| vpd_serial(&device.join("vpd_pg80")));
    let firmware =
        read_text(&device.join("firmware_rev")).or_else(|| read_text(&device.join("rev")));
    let rotational = match read_trimmed(&block.join("queue/rotational")).as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    };
    Some(HardwareDisk {
        name: name.to_string(),
        vendor,
        model: read_text(&device.join("model")),
        serial,
        firmware,
        size_bytes: Some(size_bytes),
        rotational,
    })
}

/// Le numéro de série de la page VPD 0x80 d'un disque SCSI ou SATA : quatre
/// octets d'en-tête (le dernier, la longueur), puis le numéro en ASCII.
fn vpd_serial(path: &Path) -> Option<String> {
    parse_vpd_serial(&std::fs::read(path).ok()?)
}

pub fn parse_vpd_serial(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 4 || bytes[1] != 0x80 {
        return None;
    }
    let length = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
    let end = (4 + length).min(bytes.len());
    clean(&String::from_utf8_lossy(&bytes[4..end]))
}

/// `sda` avant `sdb`, `nvme2n1` avant `nvme10n1` : préfixe, puis chiffres.
fn natural_key(name: &str) -> (String, u64, String) {
    let digits_at = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let rest = &name[digits_at..];
    let number_end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let number = rest[..number_end].parse().unwrap_or(0);
    (name[..digits_at].to_string(), number, rest[number_end..].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let full = root.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    fn write_bytes(root: &Path, path: &str, bytes: &[u8]) {
        let full = root.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }

    #[test]
    fn the_board_and_bios_are_read_and_placeholders_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "/sys/class/dmi/id/sys_vendor", "Dell Inc.\n");
        write(root, "/sys/class/dmi/id/product_name", "PowerEdge R640\n");
        write(root, "/sys/class/dmi/id/product_version", "To Be Filled By O.E.M.\n");
        write(root, "/sys/class/dmi/id/board_vendor", "Dell Inc.\n");
        write(root, "/sys/class/dmi/id/board_name", "0W23H8\n");
        write(root, "/sys/class/dmi/id/board_serial", "  \n");
        write(root, "/sys/class/dmi/id/bios_vendor", "Dell Inc.\n");
        write(root, "/sys/class/dmi/id/bios_version", "2.19.1\n");
        write(root, "/sys/class/dmi/id/bios_date", "03/14/2024\n");
        // `product_serial` absent : réservé à root, l'agent ne le voit pas.

        let hardware = read(&Root::under(root)).expect("something was read");
        assert_eq!(hardware.system_vendor.as_deref(), Some("Dell Inc."));
        assert_eq!(hardware.product_name.as_deref(), Some("PowerEdge R640"));
        assert_eq!(hardware.product_version, None, "placeholder dropped");
        assert_eq!(hardware.product_serial, None, "unreadable without root");
        assert_eq!(hardware.board_name.as_deref(), Some("0W23H8"));
        assert_eq!(hardware.board_serial, None);
        assert_eq!(hardware.bios_version.as_deref(), Some("2.19.1"));
        assert_eq!(hardware.bios_date.as_deref(), Some("03/14/2024"));
        assert!(hardware.disks.is_empty());
    }

    #[test]
    fn nothing_readable_gives_no_inventory() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(&Root::under(dir.path())), None);
    }

    #[test]
    fn physical_disks_are_read_and_virtual_ones_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Disque SATA : fournisseur générique, série dans la page VPD 0x80.
        write(root, "/sys/block/sda/size", "15628053168\n");
        write(root, "/sys/block/sda/removable", "0\n");
        write(root, "/sys/block/sda/queue/rotational", "1\n");
        write(root, "/sys/block/sda/device/vendor", "ATA     \n");
        write(root, "/sys/block/sda/device/model", "ST8000VN004-2M21\n");
        write(root, "/sys/block/sda/device/rev", "SC60\n");
        let mut page = vec![0x00, 0x80, 0x00, 0x0a];
        page.extend_from_slice(b"  ZA1B2C3D");
        write_bytes(root, "/sys/block/sda/device/vpd_pg80", &page);
        // NVMe : modèle, série et micrologiciel sur le contrôleur.
        write(root, "/sys/block/nvme0n1/size", "976773168\n");
        write(root, "/sys/block/nvme0n1/queue/rotational", "0\n");
        write(root, "/sys/block/nvme0n1/device/model", "Samsung SSD 980 PRO 500GB\n");
        write(root, "/sys/block/nvme0n1/device/serial", "S5GXNX0T123456\n");
        write(root, "/sys/block/nvme0n1/device/firmware_rev", "5B2QGXA7\n");
        // Virtuels, amovible, vide : écartés.
        write(root, "/sys/block/loop0/size", "100\n");
        write(root, "/sys/block/dm-0/size", "100\n");
        write(root, "/sys/block/vdb/size", "100\n");
        write(root, "/sys/block/sdb/size", "100\n");
        write(root, "/sys/block/sdb/removable", "1\n");
        write(root, "/sys/block/sdb/device/model", "Card Reader\n");
        write(root, "/sys/block/sdc/size", "0\n");
        write(root, "/sys/block/sdc/device/model", "Empty slot\n");

        let hardware = read(&Root::under(root)).expect("disks");
        let names: Vec<&str> = hardware.disks.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["nvme0n1", "sda"]);

        let nvme = &hardware.disks[0];
        assert_eq!(nvme.model.as_deref(), Some("Samsung SSD 980 PRO 500GB"));
        assert_eq!(nvme.serial.as_deref(), Some("S5GXNX0T123456"));
        assert_eq!(nvme.firmware.as_deref(), Some("5B2QGXA7"));
        assert_eq!(nvme.size_bytes, Some(976_773_168 * 512));
        assert_eq!(nvme.rotational, Some(false));

        let sata = &hardware.disks[1];
        assert_eq!(sata.vendor, None, "the generic ATA vendor says nothing");
        assert_eq!(sata.model.as_deref(), Some("ST8000VN004-2M21"));
        assert_eq!(sata.serial.as_deref(), Some("ZA1B2C3D"));
        assert_eq!(sata.firmware.as_deref(), Some("SC60"));
        assert_eq!(sata.rotational, Some(true));
    }

    #[test]
    fn names_values_and_vpd_pages_are_judged() {
        assert!(is_disk_name("sda") && is_disk_name("nvme0n1") && is_disk_name("mmcblk0"));
        assert!(is_disk_name("vda") && is_disk_name("xvda"));
        for name in ["loop3", "ram0", "zram0", "dm-2", "md127", "sr0", "nbd1", "zd16"] {
            assert!(!is_disk_name(name), "{name}");
        }
        assert!(!is_disk_name("mmcblk0boot0") && !is_disk_name("mmcblk0rpmb"));

        assert_eq!(clean("  Lenovo \u{0}"), Some("Lenovo".to_string()));
        for filler in ["Default string", "SYSTEM SERIAL NUMBER", "0000000", "FFFFFFFF", "N/A"] {
            assert_eq!(clean(filler), None, "{filler}");
        }
        assert_eq!(clean("F2"), Some("F2".to_string()), "a short version is not a placeholder");
        assert_eq!(clean(&"x".repeat(300)).map(|text| text.len()), Some(MAX_TEXT));

        assert_eq!(parse_vpd_serial(&[0, 0x83, 0, 2, b'a', b'b']), None, "another page");
        assert_eq!(parse_vpd_serial(&[0, 0x80, 0, 50, b'S', b'N']), Some("SN".to_string()));
        assert_eq!(parse_vpd_serial(&[0, 0x80]), None);

        let mut names = vec!["nvme10n1", "sdb", "nvme2n1", "sda"];
        names.sort_by_key(|name| natural_key(name));
        assert_eq!(names, vec!["nvme2n1", "nvme10n1", "sda", "sdb"]);
    }
}
