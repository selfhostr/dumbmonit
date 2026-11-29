//! Bornes des gestes sur les alertes, partagées par l'API et par les liens
//! d'action des notifications.

/// Durée maximale d'un acquittement : trente jours. « Jusqu'à résolution »
/// dans l'interface, c'est cela ; au-delà, c'est une règle à retoucher, pas une
/// alerte à faire taire.
pub const MAX_ACK_SECS: i64 = 30 * 24 * 3600;
