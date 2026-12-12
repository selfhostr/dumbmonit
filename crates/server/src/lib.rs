//! Serveur DumbMonit.
//!
//! Tout sauf l'API HTTP : base, collecteurs, alerting, notifications, stockage.
//! Les gestionnaires axum vivent dans `dumbmonit-api`, le point d'entrée dans le
//! paquet `dumbmonit` : une retouche de l'API ne recompile pas cette bibliothèque.
//! Ce dont le reste du serveur a besoin du côté de l'API est descendu dans
//! [`web`].

pub mod agent_tls;
pub mod alerting;
pub mod annotations;
pub mod auth;
pub mod backup;
pub mod browser;
pub mod business;
pub mod collectors;
pub mod config;
pub mod dashboards;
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
pub mod inventory;
pub mod lifecycle;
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
pub mod server_id;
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
pub mod value_maps;
pub mod variables;
pub mod vulns;
pub mod weather;
pub mod web;
pub mod web_tls;
pub mod webchange;
pub mod website;

// Modules feuilles extraits dans `dumbmonit-core`, gardés à leurs anciens chemins.
pub use dumbmonit_core::{crypto, stats, untrusted};
