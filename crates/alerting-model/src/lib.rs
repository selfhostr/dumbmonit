//! Modèle des règles d'alerte, sans entrée/sortie ni dépendance au serveur :
//! types des règles ([`model`]), unités des seuils ([`units`]) et familles de
//! capacité ([`capacity`]).
//!
//! Les règles livrées (`dumbmonit-alert-rules`) n'ont besoin que de ce crate : elles
//! se compilent donc à part. Le serveur le réexporte sous ses anciens chemins
//! (`alerting::model`, `alerting::units`, `alerting::capacity`).

pub mod capacity;
pub mod model;
pub mod units;
