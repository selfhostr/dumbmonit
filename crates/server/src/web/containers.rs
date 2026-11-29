//! Noms de conteneurs Docker qu'une commande d'agent peut viser. Partagé par
//! l'API et par les actions de remédiation.

/// Les conteneurs du moniteur lui-même : il ne se redémarre ni ne se met à jour
/// par son propre canal — il ne serait plus là pour en rendre compte.
///
/// La même liste, mot pour mot, vit dans `crates/agent/src/commands.rs` : le serveur
/// refuse d'émettre, l'agent refuse d'exécuter, et ni l'un ni l'autre ne fait
/// confiance à l'autre pour cela.
const RESERVED_PREFIXES: &[&str] = &["dumbmonit"];

/// Un nom de conteneur tel que Docker les accepte, hors ceux du moniteur.
pub fn validate_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let valid_first = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if name.is_empty() || name.len() > 128 || !valid_first || !valid_rest {
        return Err("Invalid container name.".to_string());
    }
    let lower = name.to_ascii_lowercase();
    if RESERVED_PREFIXES.iter().any(|prefix| lower.starts_with(prefix)) {
        return Err("The monitor never acts on its own containers.".to_string());
    }
    Ok(())
}
