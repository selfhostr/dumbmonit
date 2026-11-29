//! Clés d'options des types compilés, décrites par les tables de
//! `api::collectors` (dans `dumbmonit-api`).
//!
//! Le registre (`collectors::builtin`) et les contrôles personnalisés
//! (`collectors::agent::scripts`) en ont besoin pour ne pas recopier ces
//! réglages en étiquettes. Les tables restent du côté de l'API, qui change à
//! chaque intégration : la fonction qui les lit est donc posée ici au
//! démarrage (`install`), par le binaire avant de construire le registre, et
//! par le routeur de l'API.

use std::sync::OnceLock;

/// Fonction qui rend les clés d'options d'un type.
pub type OptionKeys = fn(&str) -> Vec<String>;

static OPTION_KEYS: OnceLock<OptionKeys> = OnceLock::new();

/// Pose la fonction qui lit les tables. Un second appel ne change rien : la
/// même fonction est posée par le binaire et par le routeur.
pub fn install(keys: OptionKeys) {
    let _ = OPTION_KEYS.set(keys);
}

/// Clés d'options déclarées pour `kind` ; aucune tant que rien n'est posé.
pub fn option_keys(kind: &str) -> Vec<String> {
    OPTION_KEYS.get().map(|keys| keys(kind)).unwrap_or_default()
}
