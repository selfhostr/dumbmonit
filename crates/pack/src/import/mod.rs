//! Import, à l'exécution, d'un `telegraf.conf` fourni par l'utilisateur (module
//! [`telegraf`]) : des moniteurs natifs, pas un paquet.
//!
//! Chaque élément du fichier figure au rapport : converti, converti en partie,
//! ou ignoré avec sa raison. Jamais d'échec silencieux.

pub mod telegraf;

use serde::Serialize;

/// Taille maximale d'un fichier importé.
pub const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Sort d'un élément du fichier importé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Converted,
    Partial,
    Ignored,
}

/// Une ligne du rapport : quel élément, ce qu'il est devenu, pourquoi.
#[derive(Debug, Clone, Serialize)]
pub struct ReportEntry {
    /// Nature de l'élément (`input`).
    pub element: String,
    /// Son nom ou sa clé dans le fichier.
    pub name: String,
    pub outcome: Outcome,
    /// En anglais, comme les autres textes du serveur.
    pub reason: String,
}

/// Un fichier qu'on ne sait pas lire du tout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}
