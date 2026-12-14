//! Intégrations livrées sous forme de paquet : Meraki, PAN-OS, SonicWall,
//! UniFi Protect, node_exporter, prise Shelly et Speedtest Tracker.
//!
//! Le YAML de chacune (`crates/pack/builtin/<id>/pack.yaml`) est incorporé au
//! binaire et compilé une fois, au premier usage. Leurs types sont enregistrés
//! dans l'étage compilé du registre, sur le serveur comme sur l'agent relais :
//! rien ne les distingue d'un type écrit en Rust (`GET /api/collectors`, règles
//! livrées, sondes relayées). Les fixtures et `expected.prom` de chaque
//! répertoire sont rejouées par `tests/builtin_packs.rs`.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use dumbmonit_collectors::Registry;
use tracing::error;

use crate::{Pack, PackCollector};

/// Le YAML de chaque intégration livrée, par identifiant de paquet.
pub const SOURCES: &[(&str, &str)] = &[
    ("meraki", include_str!("../builtin/meraki/pack.yaml")),
    ("node-exporter", include_str!("../builtin/node-exporter/pack.yaml")),
    ("paloalto", include_str!("../builtin/paloalto/pack.yaml")),
    ("shelly-plug", include_str!("../builtin/shelly-plug/pack.yaml")),
    ("sonicwall", include_str!("../builtin/sonicwall/pack.yaml")),
    ("speedtest-tracker", include_str!("../builtin/speedtest-tracker/pack.yaml")),
    ("unifiprotect", include_str!("../builtin/unifiprotect/pack.yaml")),
];

/// Les paquets livrés, compilés. Un paquet qui ne passerait pas la
/// vérification (impossible tant que les tests passent) est signalé et laissé
/// de côté plutôt que d'empêcher le démarrage.
static PACKS: LazyLock<Vec<Arc<Pack>>> = LazyLock::new(|| {
    SOURCES
        .iter()
        .filter_map(|(id, yaml)| match Pack::parse(yaml) {
            Ok(pack) => Some(Arc::new(pack)),
            Err(problem) => {
                error!(pack = *id, %problem, "intégration livrée illisible, ignorée");
                None
            }
        })
        .collect()
});

/// Les paquets livrés, dans l'ordre de [`SOURCES`].
pub fn packs() -> &'static [Arc<Pack>] {
    &PACKS
}

/// Le paquet livré qui définit le type `kind`, s'il y en a un.
pub fn for_kind(kind: &str) -> Option<&'static Arc<Pack>> {
    packs().iter().find(|pack| pack.kind() == kind)
}

/// Vrai si `kind` est le type d'une intégration livrée sous forme de paquet.
pub fn is_builtin_kind(kind: &str) -> bool {
    for_kind(kind).is_some()
}

/// Enregistre le collecteur de chaque paquet livré, comme un type compilé.
pub fn register(registry: &mut Registry) {
    for pack in packs() {
        if pack.has_collector() {
            registry.register(Arc::new(PackCollector::new(pack.clone())));
        }
    }
}

/// [`Registry::remote`] complété des paquets livrés : la liste des collecteurs
/// réseau, partagée par le serveur et l'agent relais.
pub fn remote_registry(request_timeout: Duration) -> Registry {
    let mut registry = Registry::remote(request_timeout);
    register(&mut registry);
    registry
}
