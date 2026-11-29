//! Mesures et vues du type « browser » pour la page de détail.
//!
//! Les types des collecteurs réseau tiennent les leurs dans
//! `crates/collectors/catalog/`, dont un test exige qu'ils soient enregistrés
//! par `Registry::remote` ; le scénario de navigateur ne tourne que sur le
//! serveur, son catalogue (`catalog.yaml`, même format) est donc décrit ici,
//! comme celui de l'agent.

use std::sync::OnceLock;

use dumbmonit_collectors::catalog::CatalogFile;
use dumbmonit_proto::Measures;

const CATALOG: &str = include_str!("catalog.yaml");

/// Le catalogue du type, lu une fois.
pub fn measures() -> Option<Measures> {
    static MEASURES: OnceLock<Option<Measures>> = OnceLock::new();
    MEASURES
        .get_or_init(|| match CatalogFile::parse(CATALOG) {
            Ok(file) => Some(file.measures()),
            // Le test ci-dessous garantit la lecture : on ne fait que le noter.
            Err(error) => {
                tracing::error!(%error, "catalogue des mesures du navigateur ignoré");
                None
            }
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_mesure_declaree_est_emise_par_le_collecteur() {
        let file = CatalogFile::parse(CATALOG).expect("catalog.yaml lisible");
        assert!(measures().is_some());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/browser");
        let mut source = String::new();
        for entry in std::fs::read_dir(dir).expect("répertoire lisible") {
            let path = entry.expect("entrée").path();
            if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("catalog.rs") {
                source.push_str(&std::fs::read_to_string(&path).expect("source lisible"));
            }
        }
        let missing = file.unemitted(&source);
        assert!(missing.is_empty(), "jamais émis par src/browser : {missing:?}");
    }
}
