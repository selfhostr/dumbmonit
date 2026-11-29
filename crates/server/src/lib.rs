//! Serveur DumbMonit.
//!
//! Le code vit dans une bibliothèque plutôt que directement dans le binaire, afin
//! que les tests d'intégration puissent monter l'application complète — routeur,
//! base et collecteurs — et l'exercer comme le ferait un client.

pub mod agent_tls;
pub mod alerting;
pub mod annotations;
pub mod api;
pub mod auth;
pub mod backup;
pub mod browser;
pub mod collectors;
pub mod config;
pub mod db;
pub mod demo;
pub mod features;
pub mod first_run;
pub mod flows;
pub mod geoip;
pub mod gitops;
pub mod ha;
pub mod healthcheck;
pub mod ical;
pub mod instance;
pub mod logs;
pub mod multisite;
pub mod netconfig;
pub mod netinventory;
pub mod notify;
pub mod oncall;
pub mod otlp;
pub mod packs;
#[cfg(unix)]
pub mod privileges;
pub mod remediation;
pub mod reports;
pub mod scheduler;
pub mod security;
pub mod selfmon;
pub mod single_port;
pub mod slo;
pub mod state;
pub mod status_host;
pub mod status_seo;
pub mod storage;
pub mod telegraf;
pub mod tsdb;
pub mod update;
pub mod upgrade_notes;
pub mod vulns;
pub mod weather;
pub mod web_tls;
pub mod webchange;
pub mod website;

// Modules feuilles extraits dans `dumbmonit-core`, gardés à leurs anciens chemins.
pub use dumbmonit_core::{crypto, stats, untrusted};
