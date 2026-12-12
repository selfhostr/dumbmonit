//! Relais de notifications DumbMonit.
//!
//! Un serveur DumbMonit sait envoyer des notifications Web Push (RFC 8030,
//! chiffrées selon la RFC 8291 et signées VAPID selon la RFC 8292). Une
//! WebView Android n'a pas de Push API : l'application s'abonne donc auprès de
//! ce relais, qui lui remet une adresse Web Push ordinaire, et transmet chaque
//! message reçu sur cette adresse à Firebase Cloud Messaging (Android) ou à APNs (iOS), sans le
//! déchiffrer, sans base de données, sans journal des contenus.

pub mod apns;
pub mod config;
pub mod fcm;
pub mod limit;
pub mod routes;
pub mod seal;
pub mod vapid;

#[cfg(test)]
mod tests;
