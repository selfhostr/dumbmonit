//! Ce que les mesures disent des enfants d'un parent : nœuds et invités.
//!
//! Une seule requête instantanée à VictoriaMetrics couvre toutes les familles,
//! sur la fenêtre de la carte de topologie : un invité supprimé disparaît dans
//! la demi-heure, un invité arrêté reste (son état de marche est publié).
//!
//! Une seconde requête, facultative, donne la date du dernier point des séries
//! qui disent **où** tourne un invité (le nœud Proxmox, l'ESXi) : après une
//! migration ou un vMotion, l'ancienne et la nouvelle série coexistent une
//! demi-heure, et seule la plus récente compte. Sans elle, la première lue
//! l'emporte, comme avant.
//!
//! Chaque enfant reçoit une **clé d'origine** stable et globale :
//!
//! - Proxmox VE : `proxmox/cluster=<nom>/guest/<vmid>` et `…/node/<nœud>`. Le
//!   VMID est unique dans un cluster, et deux moniteurs qui interrogent deux
//!   nœuds du même cluster voient la même clé : la même VM n'a jamais deux
//!   moniteurs, et sa migration d'un nœud à l'autre ne change que son parent.
//!   Un Proxmox sans cluster prend `proxmox/target=<id>` ;
//! - les autres : `<type>/target=<id>/vm/<nom>`, `…/container/<nom>` (conteneurs
//!   et applications d'un NAS) et `…/node/<nom>` (hôtes ESXi, nœuds
//!   Kubernetes). Une VM vSphere garde sa clé quand un vMotion la déplace :
//!   seul son parent, l'ESXi, change.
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
/// décrivent des nœuds ou des invités (libvirt pour un agent, machines et
/// conteneurs pour un NAS).
pub const ROOT_KINDS: &[&str] = &[
    "proxmox",
    "vsphere",
    "xcpng",
    "hyperv",
    "nutanix",
    "kubernetes",
    "agent",
    "synology",
    "truenas",
    "unraid",
];

/// Fenêtre des mesures, celle de la carte de topologie.
const WINDOW: &str = "30m";

/// Séries des nœuds, des clusters et des invités Proxmox, lues à part.
const OWN_SERIES: &[&str] = &[
    "proxmox_cluster_quorate",
    "proxmox_node_up",
    "proxmox_guest_running",
    "proxmox_guest_ip_info",
    "proxmox_guest_mac_info",
    "proxmox_guest_tags_info",
    "vsphere_host_connection_state",
    "vsphere_vm_host_info",
    "k8s_node_ready",
];

/// Séries d'état des invités des autres familles : métrique (sans préfixe),
/// étiquette qui porte le nom, nature, et valeur qui veut dire « en marche »
/// (vSphere code l'alimentation : 0 = allumée ; ailleurs 1).
const GUESTS: &[(&str, &str, ItemKind, f64)] = &[
    ("vsphere_vm_power_state", "vm", ItemKind::Vm, 0.0),
    ("xcpng_vm_running", "vm", ItemKind::Vm, 1.0),
    ("hyperv_vm_running", "vm", ItemKind::Vm, 1.0),
    ("nutanix_vm_running", "vm", ItemKind::Vm, 1.0),
    ("agent_libvirt_domain_running", "domain", ItemKind::Vm, 1.0),
    ("synology_vm_running", "vm", ItemKind::Vm, 1.0),
    ("synology_container_running", "container", ItemKind::Container, 1.0),
    // Seules les VM qui démarrent avec le NAS sont mesurées par TrueNAS.
    ("truenas_vm_running", "vm", ItemKind::Vm, 1.0),
    ("truenas_app_running", "app", ItemKind::Container, 1.0),
    ("unraid_vm_running", "vm", ItemKind::Vm, 1.0),
    ("unraid_container_running", "container", ItemKind::Container, 1.0),
];

/// Adresses IP des VM de ces familles : métrique et étiquette du nom.
const GUEST_IPS: &[(&str, &str)] = &[
    ("vsphere_vm_ip_info", "vm"),
    ("xcpng_vm_ip_info", "vm"),
    ("hyperv_vm_ip_info", "vm"),
    ("nutanix_vm_ip_info", "vm"),
    ("agent_libvirt_domain_ip_info", "domain"),
];

/// Adresses matérielles des VM de ces familles : métrique et étiquette du nom.
const GUEST_MACS: &[(&str, &str)] = &[("synology_vm_mac_info", "vm")];

/// Séries dont une étiquette dit où tourne l'invité : après une migration,
/// la plus récente l'emporte (voir [`placement_query`]).
const PLACED: &[&str] = &["proxmox_guest_running", "vsphere_vm_host_info"];

/// Toutes les séries lues, sans le préfixe `dumbmonit_`.
fn series_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = OWN_SERIES.to_vec();
    names.extend(GUESTS.iter().map(|(metric, ..)| *metric));
    names.extend(GUEST_IPS.iter().map(|(metric, _)| *metric));
    names.extend(GUEST_MACS.iter().map(|(metric, _)| *metric));
    names
}

/// La requête unique de la découverte.
pub fn query() -> String {
    format!(
        "last_over_time({{__name__=~\"dumbmonit_({})\"}}[{WINDOW}]) keep_metric_names",
        series_names().join("|")
    )
}

/// La date (en secondes) du dernier point de chaque série de placement.
pub fn placement_query() -> String {
    format!(
        "tlast_over_time({{__name__=~\"dumbmonit_({})\"}}[{WINDOW}]) keep_metric_names",
        PLACED.join("|")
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
    /// Date du dernier point de la série lue (0 : inconnue).
    stamp: f64,
}

/// Ce qu'un parent publie, avant d'en faire des enfants.
#[derive(Debug, Default)]
struct Raw {
    cluster: Option<String>,
    /// Nœuds, par nom en minuscules.
    nodes: BTreeMap<String, String>,
    /// Invités, par identifiant : `guest/<vmid>` (Proxmox), `vm/<nom>` ou
    /// `container/<nom>` (nom en minuscules).
    guests: BTreeMap<String, RawGuest>,
    /// Hôte de chaque invité, d'après une série de placement, et sa date.
    placements: HashMap<String, (f64, String)>,
    ips: HashMap<String, Vec<IpAddr>>,
    macs: HashMap<String, Vec<String>>,
    tags: HashMap<String, Vec<String>>,
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// Les étiquettes d'une série, sans son nom : la réponse de `tlast_over_time`
/// s'y retrouve, qu'elle garde le nom de la métrique ou non.
fn labels_of(series: &InstantSeries) -> BTreeMap<String, String> {
    let mut labels = series.metric.clone();
    labels.remove("__name__");
    labels
}

/// Les enfants vus de chaque parent de `roots` (identifiant et type).
#[cfg(test)]
pub fn parse(series: &[InstantSeries], roots: &[(TargetId, String)]) -> HashMap<TargetId, Seen> {
    parse_placed(series, &[], roots)
}

/// Comme [`parse`], avec la réponse de [`placement_query`] : après une
/// migration, l'hôte le plus récent l'emporte.
pub fn parse_placed(
    series: &[InstantSeries],
    placements: &[InstantSeries],
    roots: &[(TargetId, String)],
) -> HashMap<TargetId, Seen> {
    let kinds: HashMap<TargetId, &str> = roots.iter().map(|(id, k)| (*id, k.as_str())).collect();
    let stamps: HashMap<BTreeMap<String, String>, f64> = placements
        .iter()
        .filter_map(|s| Some((labels_of(s), s.value.1.parse::<f64>().ok()?)))
        .collect();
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
        let stamp = || stamps.get(&labels_of(s)).copied().unwrap_or(0.0);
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
                let guest = RawGuest {
                    name: name.to_string(),
                    kind: Some(kind),
                    node: label("node").map(str::to_string),
                    running: value >= 1.0,
                    stamp: stamp(),
                };
                // Migré : la série du nouveau nœud est la plus récente.
                let slot = raw.guests.entry(format!("guest/{vmid}")).or_default();
                if slot.kind.is_none() || guest.stamp > slot.stamp {
                    *slot = guest;
                }
            }
            "vsphere_vm_host_info" => {
                let (Some(vm), Some(host)) = (label("vm"), label("esxi")) else { continue };
                let at = stamp();
                let id = format!("vm/{}", vm.to_lowercase());
                match raw.placements.get(&id) {
                    Some((known, _)) if *known >= at => {}
                    _ => {
                        raw.placements.insert(id, (at, host.to_string()));
                    }
                }
            }
            "proxmox_guest_ip_info" => {
                let (Some(vmid), Some(ip)) = (label("vmid"), label("ip").and_then(guest_address))
                else {
                    continue;
                };
                push_unique(raw.ips.entry(format!("guest/{vmid}")).or_default(), ip);
            }
            "proxmox_guest_mac_info" => {
                let (Some(vmid), Some(mac)) = (label("vmid"), label("mac")) else { continue };
                let list = raw.macs.entry(format!("guest/{vmid}")).or_default();
                push_unique(list, mac.to_lowercase());
            }
            "proxmox_guest_tags_info" => {
                let (Some(vmid), Some(tags)) = (label("vmid"), label("tags")) else { continue };
                let list = raw.tags.entry(format!("guest/{vmid}")).or_default();
                for tag in tags.split(';').map(str::trim).filter(|t| !t.is_empty()) {
                    push_unique(list, tag.to_lowercase());
                }
            }
            _ => {
                if let Some((_, name, kind, on)) = GUESTS.iter().find(|(m, ..)| *m == metric) {
                    let Some(name) = label(name) else { continue };
                    let running = if *on == 0.0 { value == 0.0 } else { value >= *on };
                    let id = format!("{}/{}", kind.as_str(), name.to_lowercase());
                    raw.guests.entry(id).or_insert_with(|| RawGuest {
                        name: name.to_string(),
                        kind: Some(*kind),
                        node: None,
                        running,
                        stamp: 0.0,
                    });
                } else if let Some((_, name)) = GUEST_IPS.iter().find(|(m, _)| *m == metric) {
                    let (Some(name), Some(ip)) =
                        (label(name), label("ip").and_then(guest_address))
                    else {
                        continue;
                    };
                    let list = raw.ips.entry(format!("vm/{}", name.to_lowercase())).or_default();
                    push_unique(list, ip);
                } else if let Some((_, name)) = GUEST_MACS.iter().find(|(m, _)| *m == metric) {
                    let (Some(name), Some(mac)) = (label(name), label("mac")) else { continue };
                    let list = raw.macs.entry(format!("vm/{}", name.to_lowercase())).or_default();
                    push_unique(list, mac.to_lowercase());
                }
            }
        }
    }

    let mut out: HashMap<TargetId, Seen> = HashMap::new();
    for (root, mut raw) in raws {
        let kind = kinds.get(&root).copied().unwrap_or_default();
        let scope = match (kind, &raw.cluster) {
            ("proxmox", Some(cluster)) => format!("proxmox/cluster={cluster}"),
            _ => format!("{kind}/target={root}"),
        };
        for (id, (_, host)) in std::mem::take(&mut raw.placements) {
            if let Some(guest) = raw.guests.get_mut(&id) {
                guest.node = Some(host);
            }
        }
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
        for (id, guest) in &raw.guests {
            let Some(guest_kind) = guest.kind else { continue };
            let node_key = guest
                .node
                .as_deref()
                .map(str::to_lowercase)
                .filter(|node| clustered && raw.nodes.contains_key(node))
                .map(|node| format!("{scope}/node/{node}"));
            items.push(Item {
                key: format!("{scope}/{id}"),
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

    /// La réponse de `tlast_over_time` pour cette série : ses étiquettes (le
    /// nom gardé), et la date de son dernier point.
    fn at(series: &InstantSeries, seconds: f64) -> InstantSeries {
        InstantSeries { metric: series.metric.clone(), value: (0.0, seconds.to_string()) }
    }

    #[test]
    fn une_vm_vsphere_se_range_sous_son_esxi_et_le_suit_apres_un_vmotion() {
        let host = |n: &str| metric("vsphere_host_connection_state", "5", &[("esxi", n)], "0");
        let on = |vm: &str| metric("vsphere_vm_power_state", "5", &[("vm", vm)], "0");
        let runs_on = |vm: &str, esxi: &str| {
            metric("vsphere_vm_host_info", "5", &[("vm", vm), ("esxi", esxi)], "1")
        };
        // web01 a été déplacée d'esx1 vers esx2 il y a dix minutes : les deux
        // séries sont encore dans la fenêtre, l'ancienne lue en premier.
        let before = runs_on("web01", "esx1.lan");
        let after = runs_on("web01", "esx2.lan");
        let series = vec![
            host("esx1.lan"),
            host("esx2.lan"),
            on("web01"),
            before.clone(),
            after.clone(),
            metric("vsphere_vm_ip_info", "5", &[("vm", "web01"), ("ip", "10.0.0.21")], "1"),
        ];
        let placements = [at(&before, 1_000.0), at(&after, 1_600.0)];
        let roots = roots(&[(5, "vsphere")]);
        let seen = parse_placed(&series, &placements, &roots);
        let web = seen[&5].items.iter().find(|i| i.name == "web01").unwrap();
        assert_eq!(web.key, "vsphere/target=5/vm/web01", "la clé ne dépend pas de l'hôte");
        assert_eq!(web.node.as_deref(), Some("esx2.lan"));
        assert_eq!(web.node_key.as_deref(), Some("vsphere/target=5/node/esx2.lan"));
        assert!(web.running);
        assert_eq!(web.ips, ["10.0.0.21".parse::<IpAddr>().unwrap()]);
        // Sans les dates, la première série lue l'emporte, sans erreur.
        let seen = parse(&series, &roots);
        let web = seen[&5].items.iter().find(|i| i.name == "web01").unwrap();
        assert_eq!(web.node_key.as_deref(), Some("vsphere/target=5/node/esx1.lan"));
    }

    #[test]
    fn un_esxi_seul_garde_ses_vm_directement() {
        let series = vec![
            metric("vsphere_host_connection_state", "5", &[("esxi", "esx1.lan")], "0"),
            metric("vsphere_vm_power_state", "5", &[("vm", "web01")], "0"),
            metric("vsphere_vm_host_info", "5", &[("vm", "web01"), ("esxi", "esx1.lan")], "1"),
        ];
        let seen = parse(&series, &roots(&[(5, "vsphere")]));
        assert_eq!(seen[&5].items.len(), 1, "pas de nœud pour l'hôte unique");
        let web = &seen[&5].items[0];
        assert_eq!(web.node.as_deref(), Some("esx1.lan"));
        assert_eq!(web.node_key, None, "le parent est l'ESXi");
    }

    #[test]
    fn une_vm_proxmox_migree_suit_la_serie_la_plus_recente() {
        let old = guest("1", "pve1", "100", "web", "qemu");
        let new = guest("1", "pve2", "100", "web", "qemu");
        let mut series = vec![cluster("1", "lab"), node("1", "pve1"), node("1", "pve2")];
        series.extend([old.clone(), new.clone()]);
        let placements = [at(&old, 1_000.0), at(&new, 1_300.0)];
        let seen = parse_placed(&series, &placements, &roots(&[(1, "proxmox")]));
        let web = seen[&1].items.iter().find(|i| i.name == "web").unwrap();
        assert_eq!(web.node.as_deref(), Some("pve2"));
        assert_eq!(web.node_key.as_deref(), Some("proxmox/cluster=lab/node/pve2"));
    }

    #[test]
    fn les_adresses_des_autres_hyperviseurs_sont_rattachees_a_leur_vm() {
        let series = vec![
            metric("xcpng_vm_running", "2", &[("vm", "Web01")], "1"),
            metric("xcpng_vm_ip_info", "2", &[("vm", "Web01"), ("ip", "10.0.2.21")], "1"),
            metric("hyperv_vm_running", "3", &[("vm", "sql")], "1"),
            metric("hyperv_vm_ip_info", "3", &[("vm", "sql"), ("ip", "10.0.3.5")], "1"),
            metric("nutanix_vm_running", "4", &[("vm", "app"), ("cluster", "c1")], "0"),
            metric("nutanix_vm_ip_info", "4", &[("vm", "app"), ("ip", "10.0.4.5")], "1"),
            metric("agent_libvirt_domain_running", "8", &[("domain", "kvm1")], "1"),
            metric(
                "agent_libvirt_domain_ip_info",
                "8",
                &[("domain", "kvm1"), ("ip", "10.0.8.5")],
                "1",
            ),
        ];
        let roots = roots(&[(2, "xcpng"), (3, "hyperv"), (4, "nutanix"), (8, "agent")]);
        let seen = parse(&series, &roots);
        let ip = |root: TargetId| {
            let item = &seen[&root].items[0];
            (item.key.clone(), item.ips.iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        assert_eq!(ip(2), ("xcpng/target=2/vm/web01".to_string(), vec!["10.0.2.21".to_string()]));
        assert_eq!(ip(3), ("hyperv/target=3/vm/sql".to_string(), vec!["10.0.3.5".to_string()]));
        assert_eq!(ip(4), ("nutanix/target=4/vm/app".to_string(), vec!["10.0.4.5".to_string()]));
        assert!(!seen[&4].items[0].running);
        assert_eq!(ip(8), ("agent/target=8/vm/kvm1".to_string(), vec!["10.0.8.5".to_string()]));
    }

    #[test]
    fn un_nas_donne_ses_machines_et_ses_conteneurs_sans_les_confondre() {
        let series = vec![
            metric("unraid_vm_running", "9", &[("vm", "plex")], "1"),
            metric("unraid_container_running", "9", &[("container", "plex")], "0"),
            metric("synology_vm_running", "10", &[("vm", "hass")], "1"),
            metric(
                "synology_vm_mac_info",
                "10",
                &[("vm", "hass"), ("mac", "02:11:32:2C:A7:34")],
                "1",
            ),
            metric("synology_container_running", "10", &[("container", "immich")], "1"),
            metric("truenas_app_running", "11", &[("app", "nextcloud")], "1"),
            metric("truenas_vm_running", "11", &[("vm", "win11")], "0"),
        ];
        let roots = roots(&[(9, "unraid"), (10, "synology"), (11, "truenas")]);
        let seen = parse(&series, &roots);
        let unraid = &seen[&9].items;
        assert_eq!(keys(unraid, ItemKind::Vm), ["unraid/target=9/vm/plex"]);
        assert_eq!(keys(unraid, ItemKind::Container), ["unraid/target=9/container/plex"]);
        let hass = seen[&10].items.iter().find(|i| i.name == "hass").unwrap();
        assert_eq!(hass.macs, ["02:11:32:2c:a7:34"]);
        let synology = keys(&seen[&10].items, ItemKind::Container);
        assert_eq!(synology, ["synology/target=10/container/immich"]);
        let truenas = &seen[&11].items;
        assert_eq!(keys(truenas, ItemKind::Container), ["truenas/target=11/container/nextcloud"]);
        assert!(truenas.iter().any(|i| i.name == "win11" && !i.running));
        assert!(ROOT_KINDS.contains(&"synology") && ROOT_KINDS.contains(&"unraid"));
    }

    #[test]
    fn la_requete_couvre_toutes_les_familles() {
        let query = query();
        for name in ["vsphere_vm_host_info", "xcpng_vm_ip_info", "synology_vm_mac_info"] {
            assert!(query.contains(name), "{name} absent de {query}");
        }
        assert!(query.contains("unraid_vm_running"));
        let placement = placement_query();
        assert!(placement.starts_with("tlast_over_time("));
        assert!(placement.contains("proxmox_guest_running|vsphere_vm_host_info"));
    }
}
