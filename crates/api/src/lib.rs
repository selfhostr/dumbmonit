//! API HTTP de DumbMonit : les gestionnaires axum et le routeur (`api`).
//!
//! Compilée à part de `dumbmonit-server`, dont elle dépend : une retouche d'un
//! gestionnaire ne recompile pas le reste du serveur. Les modules du serveur sont
//! réexportés à la racine, si bien que `crate::db`, `crate::state` ou
//! `crate::auth` se lisent ici comme avant la séparation.

pub mod api;

pub use dumbmonit_server::{
    agent_tls, alerting, annotations, auth, backup, browser, business, collectors, config, crypto,
    db, demo, features, first_run, flows, geoip, gitops, ha, healthcheck, ical, instance,
    inventory, logs, multisite, netconfig, netinventory, notify, oncall, otlp, packs, remediation,
    reports, scheduler, security, selfmon, server_id, single_port, slo, state, stats, status_host,
    status_seo, storage, telegraf, tsdb, untrusted, update, upgrade_notes, vulns, weather, web,
    web_tls, webchange, website,
};
