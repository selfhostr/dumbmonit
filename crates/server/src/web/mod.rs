//! Ce dont le reste du serveur a besoin du côté de l'API HTTP.
//!
//! Les gestionnaires axum vivent dans `dumbmonit-api`, qui dépend de cette
//! bibliothèque. La sauvegarde, les rapports, les objectifs de service, la
//! configuration en fichiers ou le canal des agents se servaient pourtant de
//! quelques morceaux de `api::*` : ils sont descendus ici, et l'API les
//! réexporte à leurs anciens chemins (`api::ApiError`, `api::agent_files`,
//! `api::status_pages::branding::sniff`…).

pub mod agent_files;
pub mod alerts;
pub mod collector_options;
pub mod containers;
pub mod discovery;
mod error;
pub mod locations;
pub mod network_maps;
pub mod status_pages;
pub mod targets;
pub mod topology_edits;

pub use error::{ApiError, ApiResult};
