//! Les produits que les séries déjà collectées révèlent (`*_version_info`,
//! paquets des nœuds Proxmox), d'après le catalogue embarqué
//! (`products.json`). Ajouter un produit, c'est ajouter quelques lignes de
//! données — aucune ligne de code. Rien n'est redemandé aux équipements.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use dumbmonit_proto::TargetId;
use regex::Regex;
use serde::Deserialize;

use crate::tsdb::InstantSeries;

const SOURCE: &str = include_str!("products.json");

/// Fenêtre de lecture des dernières valeurs : certaines versions ne sont
/// relues par les collecteurs que toutes les quelques heures.
const LOOKBACK: &str = "6h";

#[derive(Debug, Deserialize)]
pub struct Product {
    pub key: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct MetricRule {
    /// Nom de la série, sans le préfixe `dumbmonit_`.
    pub metric: String,
    /// Étiquette qui porte la version.
    pub label: String,
    /// Produit du catalogue (absent pour une règle de paquets).
    #[serde(default)]
    pub product: Option<String>,
    /// Ne retenir que les séries dont ces étiquettes valent ceci.
    #[serde(default)]
    pub when: BTreeMap<String, String>,
    /// Expression dont le premier groupe extrait la version de l'étiquette.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Règle de paquets : étiquette qui porte le nom du paquet.
    #[serde(default)]
    pub package_label: Option<String>,
    /// Règle de paquets : paquet → produit du catalogue.
    #[serde(default)]
    pub packages: BTreeMap<String, String>,
    #[serde(skip)]
    regex: OnceLock<Option<Regex>>,
}

impl MetricRule {
    /// La version lue dans la valeur de l'étiquette ; `None` si le motif ne
    /// la trouve pas.
    pub fn extract(&self, raw: &str) -> Option<String> {
        let raw = raw.trim();
        let version = match &self.pattern {
            None => raw,
            Some(pattern) => {
                let regex = self.regex.get_or_init(|| Regex::new(pattern).ok()).as_ref()?;
                regex.captures(raw)?.get(1)?.as_str()
            }
        };
        let version = version.strip_prefix(['v', 'V']).unwrap_or(version).trim();
        (!version.is_empty()).then(|| version.to_string())
    }
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub products: Vec<Product>,
    pub metrics: Vec<MetricRule>,
}

impl Catalog {
    pub fn product(&self, key: &str) -> Option<&Product> {
        self.products.iter().find(|p| p.key == key)
    }

    /// Les séries lues pour l'inventaire, dédoublonnées.
    pub fn metric_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.metrics.iter().map(|m| m.metric.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        // Vérifié par les tests : une erreur ici est une erreur de compilation
        // du catalogue, pas une donnée venue de l'extérieur.
        serde_json::from_str(SOURCE).expect("products.json is valid")
    })
}

/// Un logiciel installé sur un équipement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub target_id: TargetId,
    /// Nom affiché, unique par équipement : `Proxmox VE (pve1)`, `lvm2 (pve1)`.
    pub name: String,
    pub version: String,
}

/// Une série lue dans VictoriaMetrics : nom sans préfixe et étiquettes.
#[derive(Debug, Clone)]
pub struct Series {
    pub name: String,
    pub labels: BTreeMap<String, String>,
}

impl Series {
    fn label(&self, key: &str) -> Option<&str> {
        self.labels.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }
}

/// Construit la liste des produits d'un ou plusieurs équipements.
pub struct Builder<'a> {
    catalog: &'a Catalog,
    out: Vec<Component>,
    seen: HashSet<(TargetId, String)>,
}

impl<'a> Builder<'a> {
    pub fn new(catalog: &'a Catalog) -> Self {
        Self { catalog, out: Vec::new(), seen: HashSet::new() }
    }

    fn push(&mut self, target_id: TargetId, name: String, version: String) {
        if version.is_empty() || !self.seen.insert((target_id, name.clone())) {
            return;
        }
        self.out.push(Component { target_id, name, version });
    }

    /// Les séries d'un équipement (`*_version_info`, paquets Proxmox).
    pub fn add_series(&mut self, target_id: TargetId, series: &[Series]) {
        let catalog = self.catalog;
        for rule in &catalog.metrics {
            for one in series.iter().filter(|s| s.name == rule.metric) {
                if rule.when.iter().any(|(key, value)| one.label(key) != Some(value.as_str())) {
                    continue;
                }
                let Some(version) = one.label(&rule.label).and_then(|raw| rule.extract(raw)) else {
                    continue;
                };
                let node = one.label("node");
                let suffix = |name: &str| match node {
                    Some(node) => format!("{name} ({node})"),
                    None => name.to_string(),
                };
                match &rule.package_label {
                    // Un paquet d'un nœud Proxmox, sous son propre nom.
                    Some(package_label) => {
                        let Some(package) = one.label(package_label) else { continue };
                        self.push(target_id, suffix(package), version);
                    }
                    None => {
                        let Some(key) = rule.product.as_deref() else { continue };
                        if let Some(product) = catalog.product(key) {
                            self.push(target_id, suffix(&product.name), version);
                        }
                    }
                }
            }
        }
    }

    pub fn finish(self) -> Vec<Component> {
        self.out
    }
}

/// Requête des dernières valeurs des séries nommées (sans préfixe).
pub fn query(names: &[&str]) -> String {
    format!(
        r#"last_over_time({{__name__=~"dumbmonit_({})"}}[{LOOKBACK}]) keep_metric_names"#,
        names.join("|")
    )
}

/// Range les séries par cible (étiquette `target`), sans préfixe ni nom.
pub fn group_series(series: Vec<InstantSeries>) -> BTreeMap<TargetId, Vec<Series>> {
    let mut grouped: BTreeMap<TargetId, Vec<Series>> = BTreeMap::new();
    for one in series {
        let Some(id) = one.metric.get("target").and_then(|raw| raw.parse().ok()) else {
            continue;
        };
        let Some(name) = one.metric.get("__name__") else { continue };
        let name = name.strip_prefix("dumbmonit_").unwrap_or(name).to_string();
        let labels = one
            .metric
            .into_iter()
            .filter(|(key, _)| key != "__name__" && key != "target")
            .collect();
        grouped.entry(id).or_default().push(Series { name, labels });
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(name: &str, labels: &[(&str, &str)]) -> Series {
        Series {
            name: name.to_string(),
            labels: labels.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
        }
    }

    #[test]
    fn le_catalogue_est_coherent() {
        let catalog = catalog();
        let mut keys = HashSet::new();
        for product in &catalog.products {
            assert!(keys.insert(product.key.as_str()), "produit en double : {}", product.key);
            assert!(!product.name.is_empty());
        }
        for rule in &catalog.metrics {
            assert!(!rule.metric.starts_with("dumbmonit_"), "{} : sans préfixe", rule.metric);
            match &rule.product {
                Some(product) => assert!(catalog.product(product).is_some(), "{product}"),
                None => {
                    assert!(
                        rule.package_label.is_some(),
                        "{} : ni produit ni paquets",
                        rule.metric
                    );
                }
            }
            for product in rule.packages.values() {
                assert!(catalog.product(product).is_some(), "{product}");
            }
            if let Some(pattern) = &rule.pattern {
                assert!(Regex::new(pattern).is_ok(), "{pattern}");
            }
        }
    }

    #[test]
    fn les_motifs_extraient_la_version() {
        let catalog = catalog();
        let rule = |metric: &str| catalog.metrics.iter().find(|m| m.metric == metric).unwrap();
        assert_eq!(rule("apache_version_info").extract("Apache/2.4.58 (Unix)").unwrap(), "2.4.58");
        assert_eq!(rule("nginx_version_info").extract("nginx/1.24.0").unwrap(), "1.24.0");
        assert_eq!(rule("nginx_version_info").extract("nginx"), None);
        assert_eq!(rule("k8s_version_info").extract("v1.33.4+k3s1").unwrap(), "1.33.4");
        assert_eq!(rule("mikrotik_info").extract("7.16.1 (stable)").unwrap(), "7.16.1");
        assert_eq!(
            rule("synology_system_info").extract("DSM 7.2.1-69057 Update 5").unwrap(),
            "7.2.1-69057"
        );
        assert_eq!(rule("adguard_version_info").extract("v0.107.79").unwrap(), "0.107.79");
    }

    #[test]
    fn les_series_d_un_cluster_proxmox_donnent_produit_et_paquets() {
        let mut builder = Builder::new(catalog());
        builder.add_series(
            1,
            &[
                series(
                    "proxmox_node_pve_version_info",
                    &[("node", "pve1"), ("version", "8.2.4"), ("release", "8.2")],
                ),
                series(
                    "proxmox_node_package_info",
                    &[("node", "pve1"), ("package", "pve-qemu-kvm"), ("version", "9.0.2-2")],
                ),
                series(
                    "proxmox_node_package_info",
                    &[("node", "pve1"), ("package", "lvm2"), ("version", "2.03.16-2")],
                ),
                series("unrelated_info", &[("version", "1.0")]),
            ],
        );
        let components = builder.finish();
        let names: Vec<&str> = components.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Proxmox VE (pve1)", "pve-qemu-kvm (pve1)", "lvm2 (pve1)"]);
        assert_eq!(components[0].version, "8.2.4");
    }

    #[test]
    fn les_conditions_et_motifs_des_regles_s_appliquent() {
        let mut builder = Builder::new(catalog());
        builder.add_series(
            2,
            &[
                series("vsphere_info", &[("product", "esxi"), ("version", "8.0.3")]),
                series("redis_version_info", &[("product", "valkey"), ("version", "8.0.1")]),
                series("apache_version_info", &[("version", "Apache/2.4.58 (Unix)")]),
                series("truenas_version_info", &[("version", "25.04.2")]),
                series("nginx_version_info", &[("server", "nginx")]),
            ],
        );
        let components = builder.finish();
        let found: Vec<(&str, &str)> =
            components.iter().map(|c| (c.name.as_str(), c.version.as_str())).collect();
        assert_eq!(
            found,
            [
                ("TrueNAS", "25.04.2"),
                ("VMware ESXi", "8.0.3"),
                ("Apache HTTP Server", "2.4.58"),
                ("Valkey", "8.0.1"),
            ]
        );
    }
}
