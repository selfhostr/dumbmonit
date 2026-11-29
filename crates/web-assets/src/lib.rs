//! Build SvelteKit de l'interface, incorporé à la compilation.
//!
//! Crate à part : l'incorporation de `web/build` ne se refait que lorsque
//! l'interface change, et une retouche du serveur ne la recompile pas.
//! Le service HTTP des fichiers reste dans le serveur (`api/spa.rs`).

use rust_embed::Embed;

pub use rust_embed::EmbeddedFile;

/// Chemin relatif au manifeste de cette crate (`crates/web-assets`).
#[derive(Embed)]
#[folder = "../../web/build/"]
struct Build;

/// Fichier du build (chemin sans `/` initial), `None` s'il n'existe pas.
pub fn get(path: &str) -> Option<EmbeddedFile> {
    <Build as rust_embed::RustEmbed>::get(path)
}
