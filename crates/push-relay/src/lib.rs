//! Relais de notifications des applications mobiles (DumbMonit, Plimail…).
//!
//! Un serveur DumbMonit ou une instance Plimail sait envoyer des
//! notifications Web Push (RFC 8030, chiffrées selon la RFC 8291 et signées
//! VAPID selon la RFC 8292). Une application mobile n'a pas de Push API :
//! elle s'abonne donc auprès de ce relais, qui lui remet une adresse Web Push
//! ordinaire, et transmet chaque message reçu sur cette adresse à Firebase
//! Cloud Messaging (Android) ou à APNs (iOS), sans le déchiffrer.
//!
//! Un seul relais sert plusieurs applications (`apps.rs`), chacune avec ses
//! identifiants APNs et FCM :
//!
//! - routes DumbMonit (`/v1/*`, `routes.rs`) : adresses scellées, sans base
//!   de données ;
//! - routes Plimail (`/register`, `/push/:token`, `plimail/`) : compatibles
//!   avec l'ancien relais TypeScript, sur son fichier SQLite.

pub mod apns;
pub mod apps;
pub mod config;
pub mod fcm;
pub mod limit;
pub mod plimail;
pub mod routes;
pub mod seal;
pub mod vapid;

#[cfg(test)]
mod tests;
