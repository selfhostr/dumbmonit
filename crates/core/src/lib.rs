//! Briques sans dépendance vers le reste du serveur DumbMonit : chiffrement des
//! secrets, chiffres d'instance, lecture bornée du JSON non fiable, horodatages.
//!
//! Crate à part pour la vitesse de compilation : ces modules ne changent
//! presque jamais, et le serveur les réexporte sous leurs anciens chemins
//! (`crate::crypto`, `crate::stats`, `crate::untrusted`, `crate::db::now`…).

pub mod crypto;
pub mod stats;
pub mod timestamps;
pub mod untrusted;
