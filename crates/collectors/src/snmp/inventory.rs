//! Fiche d'inventaire d'un équipement SNMP : description système, nom, puis
//! modèle, numéro de série et micrologiciel des entités physiques de
//! l'ENTITY-MIB (châssis, piles, modules).
//!
//! L'analyse est pure, la lecture ne fait qu'un GET et un walk. Un équipement
//! sans ENTITY-MIB n'a simplement pas de lignes : ce n'est pas une erreur.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use dumbmonit_proto::{
    INVENTORY_FIRMWARE, INVENTORY_OS, INVENTORY_SYSTEM, InventoryFact, ProbeError, join_parts,
};

use super::discovery;
use super::oid::ObjectId;
use super::session::{Session, Varbind};

/// `entPhysicalEntry`.
static ENTITY_TABLE: LazyLock<ObjectId> =
    LazyLock::new(|| "1.3.6.1.2.1.47.1.1.1.1".parse().expect("OID constant"));

/// Entités gardées : au-delà, un empilement ou des modules optiques noieraient la fiche.
const MAX_ENTITIES: usize = 32;

/// `entPhysicalClass` : châssis, module, pile.
const CLASS_CHASSIS: i64 = 3;
const CLASS_MODULE: i64 = 9;
const CLASS_STACK: i64 = 11;

/// Colonnes d'`entPhysicalEntry` lues.
const COL_NAME: u64 = 7;
const COL_CLASS: u64 = 5;
const COL_HARDWARE: u64 = 8;
const COL_FIRMWARE: u64 = 9;
const COL_SOFTWARE: u64 = 10;
const COL_SERIAL: u64 = 11;
const COL_MANUFACTURER: u64 = 12;
const COL_MODEL: u64 = 13;

/// Une ligne de l'ENTITY-MIB, réduite à ce qui sert à la fiche.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entity {
    pub class: Option<i64>,
    pub name: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub hardware: Option<String>,
    pub firmware: Option<String>,
    pub software: Option<String>,
}

fn clean(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Range les varbinds de l'ENTITY-MIB par index d'entité.
pub fn parse_entities(varbinds: &[Varbind]) -> BTreeMap<u64, Entity> {
    let mut rows: BTreeMap<u64, Entity> = BTreeMap::new();
    for (oid, value) in varbinds {
        let Some(suffix) = oid.index_after(&ENTITY_TABLE) else { continue };
        let Some((column, index)) = suffix.split_once('.') else { continue };
        let (Ok(column), Ok(index)) = (column.parse::<u64>(), index.parse::<u64>()) else {
            continue;
        };
        let row = rows.entry(index).or_default();
        let text = clean(value.as_label());
        match column {
            COL_CLASS => row.class = value.as_f64().map(|n| n as i64),
            COL_NAME => row.name = text,
            COL_MANUFACTURER => row.manufacturer = text,
            COL_MODEL => row.model = text,
            COL_SERIAL => row.serial = text,
            COL_HARDWARE => row.hardware = text,
            COL_FIRMWARE => row.firmware = text,
            COL_SOFTWARE => row.software = text,
            _ => {}
        }
    }
    rows
}

/// Les faits des entités qui se présentent : châssis, piles et modules ayant
/// un modèle ou un numéro de série, châssis et piles d'abord.
pub fn entity_facts(rows: &BTreeMap<u64, Entity>) -> Vec<InventoryFact> {
    let mut kept: Vec<(&u64, &Entity)> = rows
        .iter()
        .filter(|(_, row)| {
            matches!(row.class, Some(CLASS_CHASSIS | CLASS_MODULE | CLASS_STACK))
                && (row.model.is_some() || row.serial.is_some())
        })
        .collect();
    kept.sort_by_key(|(index, row)| (row.class == Some(CLASS_MODULE), **index));
    kept.truncate(MAX_ENTITIES);

    let mut facts = Vec::new();
    for (index, row) in kept {
        let name = row.name.clone().unwrap_or_else(|| format!("Entity {index}"));
        let value = join_parts(&[
            row.manufacturer.clone(),
            row.model.clone(),
            row.serial.as_ref().map(|serial| format!("SN {serial}")),
            row.hardware.as_ref().map(|hardware| format!("HW {hardware}")),
        ]);
        facts.push(InventoryFact::new(INVENTORY_SYSTEM, &format!("entity:{index}"), &name, value));
        let firmware = join_parts(&[row.firmware.clone(), row.software.clone()]);
        if !firmware.is_empty() {
            facts.push(InventoryFact::new(
                INVENTORY_FIRMWARE,
                &format!("entity-fw:{index}"),
                &format!("Firmware ({name})"),
                firmware,
            ));
        }
    }
    facts
}

/// Description et nom système.
pub fn system_facts(descr: Option<&str>, name: Option<&str>) -> Vec<InventoryFact> {
    let mut facts = Vec::new();
    if let Some(descr) = descr.map(str::trim).filter(|d| !d.is_empty()) {
        facts.push(InventoryFact::new(INVENTORY_OS, "description", "System description", descr));
    }
    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
        facts.push(InventoryFact::new(INVENTORY_SYSTEM, "hostname", "Host name", name));
    }
    facts
}

/// Lit la fiche sur une session ouverte.
pub async fn collect(session: &mut Session) -> Result<Vec<InventoryFact>, ProbeError> {
    let identity = discovery::read_identity(session).await?;
    let mut facts = system_facts(identity.sysdescr.as_deref(), identity.sysname.as_deref());
    // Pas d'ENTITY-MIB, ou vue SNMP qui la masque : la fiche reste celle du groupe system.
    if let Ok(varbinds) = session.walk(&ENTITY_TABLE).await {
        facts.extend(entity_facts(&parse_entities(&varbinds)));
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snmp::value::SnmpValue;

    fn row(column: u64, index: u64, value: SnmpValue) -> Varbind {
        let oid = format!("1.3.6.1.2.1.47.1.1.1.1.{column}.{index}");
        (oid.parse().unwrap(), value)
    }

    fn text(value: &str) -> SnmpValue {
        SnmpValue::Bytes(value.as_bytes().to_vec())
    }

    #[test]
    fn a_chassis_gives_its_model_serial_and_firmware() {
        let varbinds = vec![
            row(5, 1, SnmpValue::Integer(3)),
            row(7, 1, text("Switch 1")),
            row(12, 1, text("Cisco")),
            row(13, 1, text("WS-C2960X-48TS-L")),
            row(11, 1, text("FOC1234ABCD")),
            row(10, 1, text("15.2(7)E3")),
            // Un port : ignoré.
            row(5, 2, SnmpValue::Integer(10)),
            row(13, 2, text("GigabitEthernet1/0/1")),
        ];
        let facts = entity_facts(&parse_entities(&varbinds));
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].key, "entity:1");
        assert_eq!(facts[0].value, "Cisco · WS-C2960X-48TS-L · SN FOC1234ABCD");
        assert_eq!(facts[1].category, INVENTORY_FIRMWARE);
        assert_eq!(facts[1].value, "15.2(7)E3");
    }

    #[test]
    fn modules_come_after_chassis_and_are_capped() {
        let mut varbinds = vec![row(5, 99, SnmpValue::Integer(3)), row(11, 99, text("CHASSIS"))];
        for index in 1..=40u64 {
            varbinds.push(row(5, index, SnmpValue::Integer(9)));
            varbinds.push(row(11, index, text(&format!("MOD{index}"))));
        }
        let facts = entity_facts(&parse_entities(&varbinds));
        assert_eq!(facts.len(), MAX_ENTITIES);
        assert_eq!(facts[0].key, "entity:99");
    }

    #[test]
    fn system_facts_skip_blanks() {
        let facts = system_facts(Some("Linux router 6.1"), Some("  "));
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].key, "description");
    }
}
