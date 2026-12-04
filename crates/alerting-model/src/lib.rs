//! Modèle des règles d'alerte, sans entrée/sortie ni dépendance au serveur :
//! types des règles ([`model`]), unités des seuils ([`units`]), familles de
//! capacité ([`capacity`]), métriques calculées ([`calculated`]) et conditions
//! guidées ([`guided`]).
//!
//! Les règles livrées (`dumbmonit-alert-rules`) n'ont besoin que de ce crate : elles
//! se compilent donc à part. Le serveur le réexporte sous ses anciens chemins
//! (`alerting::model`, `alerting::units`, `alerting::capacity`).

pub mod calculated;
pub mod capacity;
pub mod guided;
pub mod model;
pub mod units;
