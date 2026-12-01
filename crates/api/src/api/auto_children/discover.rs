//! Ce que les mesures disent des enfants d'un parent : nœuds et invités.
//!
//! Une seule requête instantanée à VictoriaMetrics couvre toutes les familles,
//! sur la fenêtre de la carte de topologie : un invité supprimé disparaît dans
//! la demi-heure, un invité arrêté reste (son état de marche est publié).
//!
//! Chaque enfant reçoit une **clé d'origine** stable et globale :
//!
//! - Proxmox VE : `proxmox/cluster=<nom>/guest/<vmid>` et `…/node/<nœud>`. Le
//!   VMID est unique dans un cluster, et deux moniteurs qui interrogent deux
//!   nœuds du même cluster voient la même clé : la même VM n'a jamais deux
//!   moniteurs, et sa migration d'un nœud à l'autre ne change que son parent.
//!   Un Proxmox sans cluster prend `proxmox/target=<id>` ;
//! - les autres : `<type>/target=<id>/vm/<nom>` et `…/node/<nom>`.
//!
//! Un parent qui ne connaît qu'un nœud *est* ce nœud : il n'en crée aucun et
//! ses invités se rangent directement sous lui, comme sur la carte.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;

use dumbmonit_proto::TargetId;
use serde::Serialize;

use crate::api::topology::guest_address;
use crate::tsdb::InstantSeries;

/// Types de moniteur qui peuvent créer des enfants : ceux dont les mesures
/// décrivent des nœuds ou des invités (libvirt pour un agent).
pub const ROOT_KINDS: &[&str] =
    &["proxmox", "vsphere", "xcpng", "hyperv", "nutanix", "kubernetes", "agent"];

/// Fenêtre des mesures, celle de la carte de topologie.
const WINDOW: &str = "30m";

/// Séries lues, sans le préfixe `dumbmonit_`.
const SERIES: &[&str] = &[
    "proxmox_cluster_quorate",
    "proxmox_node_up",
    "proxmox_guest_running",
    "proxmox_guest_ip_info",
    "proxmox_guest_mac_info",
    "proxmox_guest_tags_info",
    "vsphere_host_connection_state",
    "vsphere_vm_power_state",
    "vsphere_vm_ip_info",
    "xcpng_vm_running",
    "hyperv_vm_running",
    "nutanix_vm_running",
    "agent_libvirt_domain_running",
    "k8s_node_ready",
];

/// La requête unique de la découverte.
pub fn query() -> String {
    format!(
        "last_over_time({{__name__=~\"dumbmonit_({})\"}}[{WINDOW}]) keep_metric_names",
        SERIES.join("|")
    )
}

/// Ce qu'est un enfant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Node,
    Vm,
    Container,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Vm => "vm",
            Self::Container => "container",
        }
    }

    /// Relit la colonne `item_kind`.
    pub fn parse(text: &str) -> Self {
        match text {
            "node" => Self::Node,
            "container" => Self::Container,
            _ => Self::Vm,
        }
    }
}

/// Un enfant vu dans les mesures d'un parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Clé d'origine, stable et globale.
    pub key: String,
    pub kind: ItemKind,
    pub name: String,
    /// Nœud qui héberge l'invité, quand la mesure le dit.
    pub node: Option<String>,
    /// Clé d'origine de ce nœud, quand il est lui-même un enfant.
    pub node_key: Option<String>,
    /// Adresses que l'hyperviseur rapporte ; une adresse que plusieurs
    /// enfants annoncent (adresse flottante, réseau interne cloné) est retirée.
    pub ips: Vec<IpAddr>,
    /// Adresses matérielles, en minuscules.
    pub macs: Vec<String>,
    /// Étiquettes de l'hyperviseur, en minuscules.
    pub tags: Vec<String>,
    pub running: bool,
}

/// Les enfants d'un parent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    pub items: Vec<Item>,
    /// Faux quand rien de ce parent n'est dans les mesures (injoignable, jamais
    /// collecté) : aucun enfant ne doit alors passer pour disparu.
    pub observed: bool,
}

#[derive(Debug, Default)]
struct RawGuest {
    name: String,
    kind: Option<ItemKind>,
    node: Option<String>,
    running: bool,
}

/// Ce qu'un parent publie, avant d'en faire des enfants.
#[derive(Debug, Default)]
struct Raw {
    cluster: Option<String>,
    /// Nœuds, par nom en minuscules.
    nodes: BTreeMap<String, String>,
    /// Invités, par identifiant (VMID, ou nom en minuscules).
    guests: BTreeMap<String, RawGuest>,
    ips: HashMap<String, Vec<IpAddr>>,
    macs: HashMap<String, Vec<String>>,
    tags: HashMap<String, Vec<String>>,
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// Les enfants vus de chaque parent de `roots` (identifiant et type).
pub fn parse(series: &[InstantSeries], roots: &[(TargetId, String)]) -> HashMap<TargetId, Seen> {
    let kinds: HashMap<TargetId, &str> = roots.iter().map(|(id, k)| (*id, k.as_str())).collect();
    let mut raws: BTreeMap<TargetId, Raw> = BTreeMap::new();
    for s in series {
        let Some(root) = s.metric.get("target").and_then(|t| t.parse::<TargetId>().ok()) else {
            continue;
        };
        if !kinds.contains_key(&root) {
            continue;
        }
        let Some(metric) = s.metric.get("__name__") else { continue };
        let metric = metric.strip_prefix(crate::tsdb::METRIC_PREFIX).unwrap_or(metric);
        let Ok(value) = s.value.1.parse::<f64>() else { continue };
        if !value.is_finite() {
            continue;
        }
        let label = |key: &str| s.metric.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
        let raw = raws.entry(root).or_default();
        match metric {
            "proxmox_cluster_quorate" => {
                if let Some(cluster) = label("cluster") {
                    raw.cluster = Some(cluster.to_lowercase());
                }
            }
            "proxmox_node_up" | "k8s_node_ready" | "vsphere_host_connection_state" => {
                let name = if metric == "vsphere_host_connection_state" { "esxi" } else { "node" };
                if let Some(name) = label(name) {
                    raw.nodes.entry(name.to_lowercase()).or_insert_with(|| name.to_string());
                }
            }
            "proxmox_guest_running" => {
                let (Some(vmid), Some(name)) = (label("vmid"), label("name")) else { continue };
                let kind =
                    if label("type") == Some("lxc") { ItemKind::Container } else { ItemKind::Vm };
                raw.guests.entry(vmid.to_string()).or_insert_with(|| RawGuest {
                    name: name.to_string(),
                    kind: Some(kind),
                    node: label("node").map(str::to_string),
                    running: value >= 1.0,
                });
            }
            "vsphere_vm_power_state"
            | "xcpng_vm_running"
            | "hyperv_vm_running"
            | "nutanix_vm_running"
            | "agent_libvirt_domain_running" => {
                let name = if metric.starts_with("agent_") { "domain" } else { "vm" };
                let Some(name) = label(name) else { continue };
                // vSphere code l'alimentation : 0 = allumée.
                let running =
                    if metric == "vsphere_vm_power_state" { value == 0.0 } else { value >= 1.0 };
                raw.guests.entry(name.to_lowercase()).or_insert_with(|| RawGuest {
                    name: name.to_string(),
                    kind: Some(ItemKind::Vm),
                    node: None,
                    running,
                });
            }
            "proxmox_guest_ip_info" | "vsphere_vm_ip_info" => {
                let id = match metric {
                    "vsphere_vm_ip_info" => label("vm").map(str::to_lowercase),
                    _ => label("vmid").map(str::to_string),
                };
                let (Some(id), Some(ip)) = (id, label("ip").and_then(guest_address)) else {
                    continue;
                };
                push_unique(raw.ips.entry(id).or_default(), ip);
            }
            "proxmox_guest_mac_info" => {
                let (Some(vmid), Some(mac)) = (label("vmid"), label("mac")) else { continue };
                push_unique(raw.macs.entry(vmid.to_string()).or_default(), mac.to_lowercase());
            }
            "proxmox_guest_tags_info" => {
                let (Some(vmid), Some(tags)) = (label("vmid"), label("tags")) else { continue };
                let list = raw.tags.entry(vmid.to_string()).or_default();
                for tag in tags.split(';').map(str::trim).filter(|t| !t.is_empty()) {
                    push_unique(list, tag.to_lowercase());
                }
            }
            _ => {}
        }
    }

    let mut out: HashMap<TargetId, Seen> = HashMap::new();
    for (root, raw) in raws {
        let kind = kinds.get(&root).copied().unwrap_or_default();
        let scope = match (kind, &raw.cluster) {
            ("proxmox", Some(cluster)) => format!("proxmox/cluster={cluster}"),
            _ => format!("{kind}/target={root}"),
        };
        // Un seul nœud connu : le parent est ce nœud.
        let clustered = raw.nodes.len() > 1;
        let mut items = Vec::new();
        if clustered {
            for (lower, name) in &raw.nodes {
                items.push(Item {
                    key: format!("{scope}/node/{lower}"),
                    kind: ItemKind::Node,
                    name: name.clone(),
                    node: None,
                    node_key: None,
                    ips: name.parse::<IpAddr>().ok().into_iter().collect(),
                    macs: Vec::new(),
                    tags: Vec::new(),
                    running: true,
                });
            }
        }
        let word = if kind == "proxmox" { "guest" } else { "vm" };
        for (id, guest) in &raw.guests {
            let Some(guest_kind) = guest.kind else { continue };
            let node_key = guest
                .node
                .as_deref()
                .map(str::to_lowercase)
                .filter(|node| clustered && raw.nodes.contains_key(node))
                .map(|node| format!("{scope}/node/{node}"));
            items.push(Item {
                key: format!("{scope}/{word}/{id}"),
                kind: guest_kind,
                name: guest.name.clone(),
                node: guest.node.clone(),
                node_key,
                ips: raw.ips.get(id).cloned().unwrap_or_default(),
                macs: raw.macs.get(id).cloned().unwrap_or_default(),
                tags: raw.tags.get(id).cloned().unwrap_or_default(),
                running: guest.running,
            });
        }
        out.insert(root, Seen { items, observed: true });
    }
    drop_shared_addresses(&mut out);
    for (id, _) in roots {
        out.entry(*id).or_default();
    }
    out
}

/// Une adresse IP ou matérielle que plusieurs enfants annoncent (adresse
/// flottante, clone qui a gardé sa carte) ne désigne personne : elle est
/// retirée de tous. Le même enfant vu par deux parents (même clé) ne compte
/// qu'une fois.
fn drop_shared_addresses(seen: &mut HashMap<TargetId, Seen>) {
    let mut ip_owners: HashMap<IpAddr, HashSet<String>> = HashMap::new();
    let mut mac_owners: HashMap<String, HashSet<String>> = HashMap::new();
    for item in seen.values().flat_map(|s| s.items.iter()) {
        for ip in &item.ips {
            ip_owners.entry(*ip).or_default().insert(item.key.clone());
        }
        for mac in &item.macs {
            mac_owners.entry(mac.clone()).or_default().insert(item.key.clone());
        }
    }
    for item in seen.values_mut().flat_map(|s| s.items.iter_mut()) {
        item.ips.retain(|ip| ip_owners.get(ip).is_none_or(|owners| owners.len() == 1));
        item.macs.retain(|mac| mac_owners.get(mac).is_none_or(|owners| owners.len() == 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metric(name: &str, target: &str, labels: &[(&str, &str)], value: &str) -> InstantSeries {
        let mut metric: BTreeMap<String, String> =
            labels.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        metric.insert("__name__".into(), format!("dumbmonit_{name}"));
        metric.insert("target".into(), target.into());
        InstantSeries { metric, value: (0.0, value.to_string()) }
    }

    fn guest(target: &str, node: &str, vmid: &str, name: &str, kind: &str) -> InstantSeries {
        let labels = [("node", node), ("vmid", vmid), ("name", name), ("type", kind)];
        metric("proxmox_guest_running", target, &labels, "1")
    }

    fn node(target: &str, name: &str) -> InstantSeries {
        metric("proxmox_node_up", target, &[("node", name)], "1")
    }

    fn cluster(target: &str, name: &str) -> InstantSeries {
        metric("proxmox_cluster_quorate", target, &[("cluster", name)], "1")
    }

    fn roots(list: &[(TargetId, &str)]) -> Vec<(TargetId, String)> {
        list.iter().map(|(id, kind)| (*id, kind.to_string())).collect()
    }

    fn keys(items: &[Item], kind: ItemKind) -> Vec<&str> {
        items.iter().filter(|i| i.kind == kind).map(|i| i.key.as_str()).collect()
    }

    #[test]
    fn la_cle_dune_vm_suit_le_cluster_et_non_le_noeud_ni_le_parent() {
        // Deux moniteurs Proxmox (1 et 2) sur deux nœuds du même cluster : la
        // VM 100 a la même clé des deux côtés, et sa migration ne la change pas.
        let series = vec![
            cluster("1", "Homelab"),
            cluster("2", "homelab"),
            node("1", "pve1"),
            node("1", "pve2"),
            node("2", "pve1"),
            node("2", "pve2"),
            guest("1", "pve1", "100", "web", "qemu"),
            guest("2", "pve2", "100", "web", "qemu"),
            guest("1", "pve2", "200", "dns", "lxc"),
        ];
        let seen = parse(&series, &roots(&[(1, "proxmox"), (2, "proxmox")]));
        let one = &seen[&1];
        let two = &seen[&2];
        assert!(one.observed && two.observed);
        let web1 = one.items.iter().find(|i| i.name == "web").unwrap();
        let web2 = two.items.iter().find(|i| i.name == "web").unwrap();
        assert_eq!(web1.key, "proxmox/cluster=homelab/guest/100");
        assert_eq!(web1.key, web2.key);
        assert_eq!(web1.node_key.as_deref(), Some("proxmox/cluster=homelab/node/pve1"));
        assert_eq!(web2.node_key.as_deref(), Some("proxmox/cluster=homelab/node/pve2"));
        let dns = one.items.iter().find(|i| i.name == "dns").unwrap();
        assert_eq!(dns.kind, ItemKind::Container);
        let nodes = keys(&one.items, ItemKind::Node);
        let prefix = "proxmox/cluster=homelab/node";
        assert_eq!(nodes, [format!("{prefix}/pve1"), format!("{prefix}/pve2")]);
    }

    #[test]
    fn un_proxmox_a_noeud_unique_ne_cree_pas_de_noeud() {
        let series = vec![node("3", "pve"), guest("3", "pve", "101", "nas", "qemu")];
        let seen = parse(&series, &roots(&[(3, "proxmox")]));
        let items = &seen[&3].items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].key, "proxmox/target=3/guest/101");
        assert_eq!(items[0].node_key, None, "le parent est le nœud");
    }

    #[test]
    fn adresses_etiquettes_et_mac_sont_rattachees_par_vmid() {
        let vm = |name: &str, labels: &[(&str, &str)]| {
            let mut all = vec![("vmid", "100")];
            all.extend_from_slice(labels);
            metric(name, "1", &all, "1")
        };
        let series = vec![
            node("1", "pve"),
            guest("1", "pve", "100", "web", "qemu"),
            vm("proxmox_guest_ip_info", &[("ip", "192.168.10.50")]),
            vm("proxmox_guest_ip_info", &[("ip", "fe80::1")]),
            vm("proxmox_guest_mac_info", &[("mac", "BC:24:11:2A:3B:4C")]),
            vm("proxmox_guest_tags_info", &[("tags", "prod;web")]),
        ];
        let seen = parse(&series, &roots(&[(1, "proxmox")]));
        let web = &seen[&1].items[0];
        assert_eq!(web.ips, ["192.168.10.50".parse::<IpAddr>().unwrap()], "lien local écarté");
        assert_eq!(web.macs, ["bc:24:11:2a:3b:4c"]);
        assert_eq!(web.tags, ["prod", "web"]);
    }

    #[test]
    fn une_adresse_annoncee_par_deux_invites_ne_designe_personne() {
        let ip = |vmid: &str| {
            metric("proxmox_guest_ip_info", "1", &[("vmid", vmid), ("ip", "10.0.0.99")], "1")
        };
        let series = vec![
            node("1", "pve"),
            guest("1", "pve", "100", "lb1", "qemu"),
            guest("1", "pve", "101", "lb2", "qemu"),
            ip("100"),
            ip("101"),
        ];
        let seen = parse(&series, &roots(&[(1, "proxmox")]));
        assert!(seen[&1].items.iter().all(|i| i.ips.is_empty()));
    }

    #[test]
    fn vsphere_et_kubernetes_donnent_hotes_et_machines() {
        let host = |n: &str| metric("vsphere_host_connection_state", "5", &[("esxi", n)], "0");
        let series = vec![
            host("esx1.lan"),
            host("10.0.0.22"),
            metric("vsphere_vm_power_state", "5", &[("vm", "DB01")], "1"),
            metric("k8s_node_ready", "6", &[("node", "k1")], "1"),
        ];
        let seen = parse(&series, &roots(&[(5, "vsphere"), (6, "kubernetes"), (7, "proxmox")]));
        let vsphere = &seen[&5].items;
        let db = vsphere.iter().find(|i| i.kind == ItemKind::Vm).unwrap();
        assert_eq!(db.key, "vsphere/target=5/vm/db01");
        assert!(!db.running, "1 = éteinte");
        let ip_host = vsphere.iter().find(|i| i.name == "10.0.0.22").unwrap();
        assert_eq!(ip_host.ips, ["10.0.0.22".parse::<IpAddr>().unwrap()]);
        // Un seul nœud Kubernetes : rien à créer pour lui.
        assert!(seen[&6].items.is_empty());
        assert!(seen[&6].observed);
        // Rien dans les mesures : parent non observé.
        assert!(!seen[&7].observed);
    }
}
