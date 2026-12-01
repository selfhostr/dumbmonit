//! Les faits d'inventaire que le serveur sait tirer de ce qu'il reçoit déjà :
//! le lot d'un agent (identité, système, paquets) et les séries lues dans
//! VictoriaMetrics (processeurs, mémoire, versions de produits). Fonctions pures.

use std::collections::BTreeMap;

use dumbmonit_proto::{
    AgentIdentity, INVENTORY_CATEGORIES, INVENTORY_CPU, INVENTORY_MAX_TEXT, INVENTORY_MEMORY,
    INVENTORY_OS, INVENTORY_PACKAGE, INVENTORY_SYSTEM, InventoryFact, SoftwareInventory,
    capacity_binary, join_parts,
};

use crate::vulns::inventory::{Component, Series};

/// Plafond de faits gardés pour une source d'un équipement.
pub const MAX_FACTS: usize = 25_000;

fn some(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Ce que l'agent dit de lui-même, plus l'inventaire logiciel du jour s'il y en a un.
pub fn agent_facts(
    identity: &AgentIdentity,
    inventory: Option<&SoftwareInventory>,
) -> Vec<InventoryFact> {
    let mut facts = Vec::new();
    let mut add = |category: &str, key: &str, label: &str, value: Option<String>| {
        if let Some(value) = value {
            facts.push(InventoryFact::new(category, key, label, value));
        }
    };
    add(INVENTORY_SYSTEM, "hostname", "Host name", some(&identity.hostname));
    add(INVENTORY_OS, "family", "Operating system family", some(&identity.os));
    add(INVENTORY_OS, "name", "Operating system", identity.os_version.as_deref().and_then(some));
    add(INVENTORY_OS, "kernel", "Kernel", identity.kernel_version.as_deref().and_then(some));
    add(INVENTORY_OS, "arch", "Architecture", identity.arch.as_deref().and_then(some));
    let Some(inventory) = inventory else { return facts };

    if let Some(product) = inventory.os_product.as_deref().and_then(some) {
        // Windows : le produit commercial vaut mieux que la famille.
        facts.retain(|fact| !(fact.category == INVENTORY_OS && fact.key == "name"));
        facts.push(InventoryFact::new(INVENTORY_OS, "name", "Operating system", product));
    }
    let extras = [
        ("release", "Release", inventory.os_release.as_deref().and_then(some)),
        ("build", "Build", inventory.os_build.as_deref().and_then(some)),
        ("distribution", "Distribution", distribution(inventory)),
    ];
    for (key, label, value) in extras {
        if let Some(value) = value {
            facts.push(InventoryFact::new(INVENTORY_OS, key, label, value));
        }
    }

    // Un même nom peut revenir en plusieurs versions (RPM) : une seule ligne.
    let mut versions: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for package in &inventory.packages {
        let list = versions.entry(package.name.as_str()).or_default();
        if !list.contains(&package.version.as_str()) {
            list.push(package.version.as_str());
        }
    }
    for (name, list) in versions {
        facts.push(InventoryFact::named(INVENTORY_PACKAGE, name, list.join(", ")));
    }
    for hotfix in &inventory.hotfixes {
        facts.push(InventoryFact::new(
            INVENTORY_PACKAGE,
            &format!("hotfix:{hotfix}"),
            hotfix,
            "hotfix",
        ));
    }
    facts
}

fn distribution(inventory: &SoftwareInventory) -> Option<String> {
    let parts = [
        inventory.distro_id.clone(),
        inventory.distro_version.clone(),
        inventory.distro_codename.as_ref().map(|name| format!("({name})")),
    ];
    let text = parts.iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// Ce que les séries de mesures disent déjà du matériel : processeurs et mémoire
/// de la machine (agent) ou d'un nœud Proxmox, système de chaque invité Proxmox.
pub fn series_facts(series: &[Series]) -> Vec<InventoryFact> {
    let mut facts = Vec::new();
    for one in series.iter().filter(|one| one.name == "proxmox_guest_os_info") {
        let get = |key: &str| one.labels.get(key).map(String::as_str).unwrap_or_default();
        let vmid = get("vmid");
        if vmid.is_empty() {
            continue;
        }
        let name = if get("name").is_empty() { vmid } else { get("name") };
        let kernel = some(get("kernel")).map(|kernel| format!("kernel {kernel}"));
        let value = join_parts(&[some(get("os")), kernel]);
        facts.push(InventoryFact::new(
            INVENTORY_OS,
            &format!("guest:{vmid}"),
            &format!("{name} ({} {vmid})", get("type")),
            value,
        ));
    }
    facts
}

/// Un nombre de processeurs ou une taille de mémoire, d'après la valeur de la
/// série. Les séries instantanées portent leur valeur à part des étiquettes :
/// `Series` n'en garde que les étiquettes, d'où cette fonction séparée.
pub fn scalar_facts(name: &str, node: Option<&str>, value: f64) -> Option<InventoryFact> {
    let key = |base: &str| match node {
        Some(node) => format!("{base}:{node}"),
        None => base.to_string(),
    };
    let label = |base: &str| match node {
        Some(node) => format!("{base} ({node})"),
        None => base.to_string(),
    };
    match name {
        "cpu_count" | "proxmox_node_cpu_count" if value >= 1.0 => Some(InventoryFact::new(
            INVENTORY_CPU,
            &key("logical"),
            &label("Logical CPUs"),
            format!("{}", value as u64),
        )),
        "memory_total_bytes" | "proxmox_node_memory_total_bytes" if value > 0.0 => {
            Some(InventoryFact::new(
                INVENTORY_MEMORY,
                &key("total"),
                &label("Memory"),
                capacity_binary(value),
            ))
        }
        _ => None,
    }
}

/// Les produits que les séries `*_version_info` et les paquets Proxmox révèlent
/// (déjà reconnus pour la recherche de failles) : une ligne de paquet chacun.
pub fn component_facts(components: &[Component]) -> Vec<InventoryFact> {
    components
        .iter()
        .map(|c| InventoryFact::named(INVENTORY_PACKAGE, &c.name, c.version.clone()))
        .collect()
}

/// Nettoie un relevé avant de le garder : catégories connues, textes bornés,
/// une seule ligne par (catégorie, clé), nombre de lignes plafonné.
pub fn sanitize(facts: Vec<InventoryFact>) -> Vec<InventoryFact> {
    let limit = |text: &str| -> String {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        text.trim().chars().take(INVENTORY_MAX_TEXT).collect()
    };
    let mut seen = std::collections::HashSet::new();
    let mut clean = Vec::new();
    for fact in facts {
        if !INVENTORY_CATEGORIES.contains(&fact.category.as_str()) {
            continue;
        }
        let key = limit(&fact.key);
        let value = limit(&fact.value);
        if key.is_empty() || value.is_empty() {
            continue;
        }
        if !seen.insert((fact.category.clone(), key.clone())) {
            continue;
        }
        let label = limit(&fact.label);
        let label = if label.is_empty() { key.clone() } else { label };
        clean.push(InventoryFact { category: fact.category, key, label, value });
        if clean.len() >= MAX_FACTS {
            break;
        }
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;
    use dumbmonit_proto::InstalledPackage;

    fn identity() -> AgentIdentity {
        serde_json::from_value(serde_json::json!({
            "hostname": "nas",
            "os": "linux",
            "os_version": "Debian GNU/Linux 12",
            "kernel_version": "6.1.0-18-amd64",
            "arch": "x86_64",
            "agent_version": "0.1.0"
        }))
        .unwrap()
    }

    fn package(name: &str, version: &str) -> InstalledPackage {
        InstalledPackage { name: name.into(), version: version.into(), ..Default::default() }
    }

    fn find<'a>(facts: &'a [InventoryFact], key: &str) -> Option<&'a InventoryFact> {
        facts.iter().find(|f| f.key == key)
    }

    #[test]
    fn an_agent_gives_its_system_and_packages() {
        let inventory = SoftwareInventory {
            source: "dpkg".into(),
            distro_id: Some("debian".into()),
            distro_version: Some("12".into()),
            distro_codename: Some("bookworm".into()),
            packages: vec![
                package("openssl", "3.0.15"),
                package("gpg-pubkey", "a"),
                package("gpg-pubkey", "b"),
            ],
            hotfixes: vec!["KB5044285".into()],
            ..SoftwareInventory::default()
        };
        let facts = agent_facts(&identity(), Some(&inventory));
        assert_eq!(find(&facts, "kernel").unwrap().value, "6.1.0-18-amd64");
        assert_eq!(find(&facts, "distribution").unwrap().value, "debian 12 (bookworm)");
        assert_eq!(find(&facts, "openssl").unwrap().value, "3.0.15");
        assert_eq!(find(&facts, "gpg-pubkey").unwrap().value, "a, b");
        assert_eq!(find(&facts, "hotfix:KB5044285").unwrap().category, INVENTORY_PACKAGE);
    }

    #[test]
    fn scalars_become_hardware_facts() {
        let cpus = scalar_facts("cpu_count", None, 8.0).unwrap();
        assert_eq!((cpus.category.as_str(), cpus.value.as_str()), ("cpu", "8"));
        let bytes = 64.0 * 1024.0 * 1024.0 * 1024.0;
        let memory = scalar_facts("proxmox_node_memory_total_bytes", Some("pve1"), bytes).unwrap();
        assert_eq!(memory.key, "total:pve1");
        assert_eq!(memory.value, "64 GiB");
        assert!(scalar_facts("cpu_count", None, 0.0).is_none());
        assert!(scalar_facts("uptime", None, 5.0).is_none());
    }

    #[test]
    fn guests_report_their_system() {
        let series = Series {
            name: "proxmox_guest_os_info".into(),
            labels: [("vmid", "100"), ("name", "router-vm"), ("type", "qemu"), ("os", "Debian 12")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        let facts = series_facts(&[series]);
        assert_eq!(facts[0].key, "guest:100");
        assert_eq!(facts[0].label, "router-vm (qemu 100)");
        assert_eq!(facts[0].value, "Debian 12");
    }

    #[test]
    fn sanitizing_drops_unknown_categories_blanks_and_duplicates() {
        let facts = vec![
            InventoryFact::new("system", "model", "Model", "X"),
            InventoryFact::new("system", "model", "Model", "Y"),
            InventoryFact::new("bogus", "k", "k", "v"),
            InventoryFact::new("system", "empty", "Empty", "  "),
            InventoryFact::new("system", "long", "", "a".repeat(1000)),
        ];
        let clean = sanitize(facts);
        assert_eq!(clean.len(), 2);
        assert_eq!(clean[0].value, "X");
        assert_eq!(clean[1].value.len(), INVENTORY_MAX_TEXT);
        assert_eq!(clean[1].label, "long");
    }
}
