//! Gestes qui touchent à la confiance accordée à une machine : la fenêtre de
//! reliaison et le mode relais.
//!
//! Les deux ouvrent un accès sensible — une reliaison remet un nouveau secret,
//! puis un certificat, à qui se présente sous l'identité de la machine ; un
//! relais reçoit les identifiants déchiffrés des équipements qu'il porte. Ils
//! sont donc réservés à une session d'administrateur ([`AdminUser`]) : un jeton
//! d'API, même `write`, n'y a pas accès, qu'il ait fuité dans un script ou non.
//! Chacun est inscrit au journal d'audit.

use axum::Json;
use axum::extract::{Path, State};
use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};

use super::agent_commands::{AgentHostView, agent_host, agent_target};
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::AdminUser;
use crate::collectors::agent::{self as agent};
use crate::state::AppState;

/// Réponse à l'ouverture d'une fenêtre de reliaison.
#[derive(Debug, Serialize)]
pub struct RebindWindow {
    /// Fin de la fenêtre, en UTC sans suffixe comme partout ailleurs.
    pub rebind_until: String,
    /// Durée de la fenêtre, pour que l'interface n'ait pas à la recalculer.
    pub minutes: i64,
}

/// `POST /api/targets/{id}/agent/rebind` : autorise cette machine à se relier.
///
/// La seule issue prévue quand le secret d'une machine est perdu — disque
/// refait, conteneur d'agent recréé sans son volume. Volontairement manuelle et
/// datée : une machine liée doit le rester tant que personne n'a décidé
/// autrement, sans quoi la liaison ne protégerait de rien.
///
/// Session d'administrateur seulement, inscrite au journal d'audit. Un relais
/// ne se relie ensuite qu'avec le jeton qui l'a enrôlé ou un jeton à usage
/// unique neuf (`collectors::agent::store`), jamais avec un jeton de flotte.
pub(super) async fn allow_rebind(
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<RebindWindow>> {
    agent_target(&state, id).await?;
    let info = agent::host(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("No agent has reported for device {id} yet.")))?;
    let until = agent::allow_rebind(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("No agent has reported for device {id} yet.")))?;
    let subject = format!("{id} ({})", info.hostname);
    audit::record(&state.pool, Some(&me.username), "agent.rebind_opened", Some(&subject), ip)
        .await;
    Ok(Json(RebindWindow { rebind_until: until, minutes: agent::REBIND_WINDOW_MINUTES }))
}

/// Corps de `PUT /api/targets/{id}/agent/relay`.
#[derive(Debug, Deserialize)]
pub struct RelayChoice {
    pub enabled: bool,
    /// Site de ce relais ; vide ou absent : aucun.
    #[serde(default)]
    pub site: Option<String>,
    /// Passerelle des agents du site. Absente : inchangée.
    #[serde(default)]
    pub gateway: Option<GatewayChoice>,
}

/// Passerelle d'un relais, telle que l'interface la règle.
#[derive(Debug, Deserialize)]
pub struct GatewayChoice {
    pub enabled: bool,
    /// Port d'écoute sur le relais. Absent : 8443.
    #[serde(default)]
    pub port: Option<u16>,
    /// Adresse par laquelle les machines du site joignent le relais.
    #[serde(default)]
    pub host: Option<String>,
}

/// `PUT /api/targets/{id}/agent/relay` : allume ou éteint le mode relais de la
/// machine depuis l'interface. L'agent l'applique à chaud à son prochain lot ;
/// un relais déjà en marche, aussitôt (voir [`crate::collectors::relay::RelayHub::nudge`]).
///
/// Session d'administrateur seulement, inscrite au journal d'audit : un relais
/// reçoit les identifiants des équipements qu'on lui confie.
pub(super) async fn set_relay(
    AdminUser(me): AdminUser,
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
    Json(choice): Json<RelayChoice>,
) -> ApiResult<Json<AgentHostView>> {
    agent_target(&state, id).await?;
    let site = agent::clean_site(choice.site.as_deref());
    let max = agent::MAX_SITE_LEN;
    if site.as_ref().is_some_and(|s| s.chars().count() > max) {
        return Err(ApiError::BadRequest(format!("Site name is limited to {max} characters.")));
    }
    let gateway = match &choice.gateway {
        Some(gateway) => {
            let host = agent::clean_gateway_host(gateway.host.as_deref())
                .map_err(|e| ApiError::BadRequest(e.into()))?;
            let port = gateway.port.unwrap_or(dumbmonit_proto::DEFAULT_RELAY_GATEWAY_PORT);
            if port == 0 {
                return Err(ApiError::BadRequest("The gateway port must be 1 to 65535.".into()));
            }
            Some((gateway.enabled.then_some(port), host))
        }
        None => None,
    };
    let before = agent::host(&state.pool, id).await?;
    if !agent::set_relay_wanted(&state.pool, id, choice.enabled, site.as_deref()).await? {
        return Err(ApiError::NotFound(format!("No agent has reported for device {id} yet.")));
    }
    if let Some((port, host)) = gateway {
        agent::set_relay_gateway(&state.pool, id, port, host.as_deref()).await?;
    }
    // Un relais en attente de sondes reçoit le réglage tout de suite, sans
    // attendre son prochain lot.
    state.relay().nudge(id);
    let hostname = before.map(|info| info.hostname).unwrap_or_default();
    let mode = if choice.enabled { "on" } else { "off" };
    let place = match site.as_deref() {
        Some(site) if choice.enabled => format!(", site {site}"),
        _ => String::new(),
    };
    let subject = format!("{id} ({hostname}): relay {mode}{place}");
    audit::record(&state.pool, Some(&me.username), "agent.relay_changed", Some(&subject), ip)
        .await;
    agent_host(State(state), Path(id)).await
}
