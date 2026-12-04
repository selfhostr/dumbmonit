//! Fiche d'inventaire d'un serveur lue sur son contrôleur de gestion :
//! constructeur, modèle, numéro de série, BIOS, micrologiciel du BMC,
//! processeurs, mémoire et disques (modèle, série, taille, révision).
//!
//! Les analyseurs sont des fonctions pures sur le JSON Redfish ; seule
//! [`collect`] parle au contrôleur. Les numéros de série restent des faits :
//! ils ne deviennent jamais des étiquettes de série.

use dumbmonit_proto::{
    INVENTORY_CPU, INVENTORY_DISK, INVENTORY_FIRMWARE, INVENTORY_MEMORY, INVENTORY_SYSTEM,
    InventoryFact, ProbeError, capacity_binary, capacity_decimal, join_parts,
};
use serde_json::Value;

use super::client::RedfishClient;
use super::model::{display_name, is_monitored, link, number, short_id, text};
use super::options::{MAX_DRIVES, MAX_MEMBERS, Options};
use super::{Part, fetch_all, members};

fn some(value: Option<&str>) -> Option<String> {
    value.map(str::to_string)
}

/// Les faits d'un système informatique. `prefix` distingue les systèmes d'un
/// même contrôleur (lames) : vide pour le premier.
pub fn system_facts(system: &Value, prefix: &str) -> Vec<InventoryFact> {
    let key = |name: &str| format!("{prefix}{name}");
    let mut facts = Vec::new();
    let mut add = |category: &str, name: &str, label: &str, value: Option<String>| {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            facts.push(InventoryFact::new(category, &key(name), label, value));
        }
    };
    add(INVENTORY_SYSTEM, "manufacturer", "Manufacturer", some(text(system, "/Manufacturer")));
    add(INVENTORY_SYSTEM, "model", "Model", some(text(system, "/Model")));
    add(INVENTORY_SYSTEM, "serial_number", "Serial number", some(text(system, "/SerialNumber")));
    add(INVENTORY_SYSTEM, "sku", "SKU / service tag", some(text(system, "/SKU")));
    add(INVENTORY_SYSTEM, "part_number", "Part number", some(text(system, "/PartNumber")));
    add(INVENTORY_SYSTEM, "hostname", "Host name", some(text(system, "/HostName")));
    add(INVENTORY_FIRMWARE, "bios", "BIOS", some(text(system, "/BiosVersion")));
    if let Some(gib) = number(system, "/MemorySummary/TotalSystemMemoryGiB") {
        add(
            INVENTORY_MEMORY,
            "total",
            "Memory",
            Some(capacity_binary(gib * 1024.0 * 1024.0 * 1024.0)),
        );
    }
    let count = number(system, "/ProcessorSummary/Count").map(|n| n as u64);
    let model = text(system, "/ProcessorSummary/Model");
    if count.is_some() || model.is_some() {
        let cores = number(system, "/ProcessorSummary/CoreCount");
        let cores = cores.map(|n| format!("{} cores", n as u64));
        let head = count.map(|n| format!("{n} ×"));
        let value = join_parts(&[Some(join_words(&[head, some(model)])), cores]);
        add(INVENTORY_CPU, "processors", "Processors", Some(value));
    }
    facts
}

fn join_words(parts: &[Option<String>]) -> String {
    parts.iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" ")
}

/// Le contrôleur de gestion : micrologiciel et modèle.
pub fn manager_facts(manager: &Value, id: &str) -> Vec<InventoryFact> {
    let mut facts = Vec::new();
    if let Some(version) = text(manager, "/FirmwareVersion") {
        let model = text(manager, "/Model").unwrap_or("management controller");
        facts.push(InventoryFact::new(
            INVENTORY_FIRMWARE,
            &format!("bmc:{id}"),
            &format!("Management controller ({model})"),
            version,
        ));
    }
    facts
}

/// Un châssis, quand le système ne porte pas lui-même de numéro de série.
pub fn chassis_facts(chassis: &Value, id: &str) -> Vec<InventoryFact> {
    let mut facts = Vec::new();
    if let Some(serial) = text(chassis, "/SerialNumber") {
        facts.push(InventoryFact::new(
            INVENTORY_SYSTEM,
            &format!("chassis_serial:{id}"),
            &format!("Chassis serial number ({id})"),
            serial,
        ));
    }
    facts
}

/// Un disque : modèle, taille, support et numéro de série dans une valeur
/// (un disque remplacé change la valeur), révision de son micrologiciel à part.
/// `name` est le nom déjà rendu unique par l'appelant.
pub fn drive_facts(drive: &Value, name: &str) -> Vec<InventoryFact> {
    if !is_monitored(drive) {
        return Vec::new();
    }
    let size = number(drive, "/CapacityBytes").map(capacity_decimal);
    let serial = text(drive, "/SerialNumber").map(|s| format!("SN {s}"));
    let value = join_parts(&[
        Some(join_words(&[some(text(drive, "/Manufacturer")), some(text(drive, "/Model"))])),
        size,
        some(text(drive, "/MediaType")),
        serial,
    ]);
    let mut facts = Vec::new();
    if !value.is_empty() {
        facts.push(InventoryFact::named(INVENTORY_DISK, name, value));
    }
    if let Some(revision) = text(drive, "/Revision") {
        facts.push(InventoryFact::new(
            INVENTORY_FIRMWARE,
            &format!("disk:{name}"),
            &format!("Disk firmware ({name})"),
            revision,
        ));
    }
    facts
}

/// Lit le contrôleur et rend sa fiche. Une ressource illisible est laissée de
/// côté ; seule la racine ou la première collection peuvent faire échouer.
pub async fn collect(
    client: &RedfishClient,
    options: &Options,
    root: &Value,
) -> Result<Vec<InventoryFact>, ProbeError> {
    let mut facts = Vec::new();
    let mut part = Part::default();

    if let Some(path) = link(root, "/Systems") {
        let collection = client.get(&path).await?;
        let mut paths = super::model::links(&collection, "/Members");
        paths.truncate(MAX_MEMBERS);
        let mut with_serial = false;
        for (index, (path, outcome)) in fetch_all(client, paths).await.into_iter().enumerate() {
            let Some(system) = part.settle(&path, outcome) else { continue };
            let prefix =
                if index == 0 { String::new() } else { format!("{}:", short_id(&system, &path)) };
            let found = system_facts(&system, &prefix);
            with_serial |= found.iter().any(|f| f.key.ends_with("serial_number"));
            facts.extend(found);
            if options.storage
                && let Some(storage) = link(&system, "/Storage")
            {
                facts.extend(drives(client, &mut part, &storage).await);
            }
        }
        if let Some(path) = link(root, "/Chassis")
            && !with_serial
        {
            for path in members(client, &mut part, &path, MAX_MEMBERS).await {
                let outcome = client.get_optional(&path).await;
                if let Some(chassis) = part.settle(&path, outcome) {
                    facts.extend(chassis_facts(&chassis, &short_id(&chassis, &path)));
                }
            }
        }
    } else if let Some(path) = link(root, "/Chassis") {
        // Pas de `Systems` (équipement de stockage, PDU) : le châssis tient lieu de fiche.
        for path in members(client, &mut part, &path, MAX_MEMBERS).await {
            let outcome = client.get_optional(&path).await;
            if let Some(chassis) = part.settle(&path, outcome) {
                let id = short_id(&chassis, &path);
                for (name, label, pointer) in [
                    ("manufacturer", "Manufacturer", "/Manufacturer"),
                    ("model", "Model", "/Model"),
                    ("serial_number", "Serial number", "/SerialNumber"),
                ] {
                    if let Some(value) = text(&chassis, pointer) {
                        facts.push(InventoryFact::new(
                            INVENTORY_SYSTEM,
                            &format!("{id}:{name}"),
                            label,
                            value,
                        ));
                    }
                }
            }
        }
    }

    if let Some(path) = link(root, "/Managers") {
        for path in members(client, &mut part, &path, MAX_MEMBERS).await {
            let outcome = client.get_optional(&path).await;
            if let Some(manager) = part.settle(&path, outcome) {
                facts.extend(manager_facts(&manager, &short_id(&manager, &path)));
            }
        }
    }
    Ok(facts)
}

/// Les disques de tous les contrôleurs de stockage d'un système.
async fn drives(client: &RedfishClient, part: &mut Part, collection: &str) -> Vec<InventoryFact> {
    let controllers = members(client, part, collection, MAX_MEMBERS).await;
    let mut paths = Vec::new();
    for (path, outcome) in fetch_all(client, controllers).await {
        let Some(storage) = part.settle(&path, outcome) else { continue };
        paths.extend(super::model::links(&storage, "/Drives"));
    }
    paths.sort();
    paths.dedup();
    paths.truncate(MAX_DRIVES);
    let mut seen = std::collections::HashSet::new();
    let mut facts = Vec::new();
    for (path, outcome) in fetch_all(client, paths).await {
        let Some(drive) = part.settle(&path, outcome) else { continue };
        let mut name = display_name(&drive);
        if !seen.insert(name.clone()) {
            name = format!("{name} ({})", short_id(&drive, &path));
            seen.insert(name.clone());
        }
        facts.extend(drive_facts(&drive, &name));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn find<'a>(facts: &'a [InventoryFact], key: &str) -> Option<&'a InventoryFact> {
        facts.iter().find(|f| f.key == key)
    }

    #[test]
    fn a_system_gives_its_identity_and_hardware() {
        let system = json!({
            "Manufacturer": "Dell Inc.", "Model": "PowerEdge R640", "SerialNumber": "ABC1234",
            "SKU": "9Z8Y7X6", "BiosVersion": "2.19.1", "HostName": "",
            "MemorySummary": {"TotalSystemMemoryGiB": 128},
            "ProcessorSummary": {"Count": 2, "Model": "Intel Xeon Silver 4210", "CoreCount": 20}
        });
        let facts = system_facts(&system, "");
        assert_eq!(find(&facts, "manufacturer").unwrap().value, "Dell Inc.");
        assert_eq!(find(&facts, "serial_number").unwrap().value, "ABC1234");
        assert_eq!(find(&facts, "bios").unwrap().category, INVENTORY_FIRMWARE);
        assert_eq!(find(&facts, "total").unwrap().value, "128 GiB");
        assert_eq!(
            find(&facts, "processors").unwrap().value,
            "2 × Intel Xeon Silver 4210 · 20 cores"
        );
        assert!(find(&facts, "hostname").is_none(), "an empty field is not a fact");
    }

    #[test]
    fn a_second_system_is_keyed_apart() {
        let facts = system_facts(&json!({"Model": "Blade"}), "node2:");
        assert_eq!(facts[0].key, "node2:model");
    }

    #[test]
    fn a_drive_carries_its_serial_in_the_value_and_its_firmware_apart() {
        let drive = json!({
            "Manufacturer": "Samsung", "Model": "PM883", "SerialNumber": "S4ABC",
            "CapacityBytes": 960_000_000_000u64, "MediaType": "SSD", "Revision": "HXT7404Q"
        });
        let facts = drive_facts(&drive, "Drive 0");
        assert_eq!(facts[0].category, INVENTORY_DISK);
        assert_eq!(facts[0].value, "Samsung PM883 · 960 GB · SSD · SN S4ABC");
        assert_eq!(facts[1].key, "disk:Drive 0");
        assert_eq!(facts[1].value, "HXT7404Q");
    }

    #[test]
    fn an_absent_drive_bay_is_not_inventoried() {
        let drive = json!({"Status": {"State": "Absent"}, "Model": "X"});
        assert!(drive_facts(&drive, "Bay 3").is_empty());
    }

    #[test]
    fn the_manager_reports_its_firmware() {
        let facts = manager_facts(&json!({"FirmwareVersion": "6.10.30", "Model": "iDRAC9"}), "1");
        assert_eq!(facts[0].key, "bmc:1");
        assert_eq!(facts[0].value, "6.10.30");
    }
}
