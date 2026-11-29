//! Routes du port des agents.
//!
//! Le protocole des agents (lots, commandes, relais) y est servi tel que sur
//! le port de l'interface, mais derrière un certificat client valable. Deux
//! choses s'en passent :
//!
//! - l'enrôlement, qui délivre ce certificat contre le jeton d'enrôlement ;
//! - les fichiers d'installation (`/install.sh`, `/install.ps1`,
//!   `/download/…`), publics de toute façon sur le port de l'interface : une
//!   machine d'un site distant s'installe ainsi par ce seul port. La commande
//!   épingle la clé du certificat de ce port (`curl --pinnedpubkey`, rappel de
//!   validation en PowerShell) et l'empreinte SHA-256 de chaque binaire.
//!
//! Rien d'autre n'est servi ici — ni interface, ni version, ni documentation
//! de l'API.
//!
//! Un agent relais y ouvre aussi les tunnels des agents de son site
//! ([`super::tunnel`]). Les machines du site y lisent les mêmes fichiers à
//! travers lui : leur commande vise `https://relais:8443`, la passerelle du
//! relais la porte jusqu'ici, et la session TLS (épinglée par la commande) va
//! de la machine au serveur — le relais ne voit que du chiffré.
//!
//! Les connexions arrivées par la WebSocket de l'interface
//! ([`super::websocket`]) sont servies ici aussi, à une différence près : les
//! fichiers d'installation n'y sont pas servis.

use std::net::SocketAddr;
use std::time::Instant;

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use dumbmonit_proto::{
    AGENT_SECRET_HEADER, AGENT_TLS_HEADER, CERT_REFUSED, RELAY_MUX_PROTOCOL, RELAY_TUNNEL_PATH,
    RELAY_TUNNEL_PROTOCOL, TargetId, TlsCertificate, TlsEnrolRequest, TlsRenewRequest,
};
use serde_json::json;

use super::{AgentPeer, offer, pki, tunnel};
use crate::auth::client_ip::ClientIp;
use crate::auth::rate_limit::Key;
use crate::collectors::agent::{self, IngestError};
use crate::state::AppState;

/// Machine authentifiée par son certificat client, déposée dans la requête.
#[derive(Debug, Clone)]
pub struct AgentCert {
    pub target_id: TargetId,
    /// Groupe d'échange de clés de la connexion.
    pub group: Option<String>,
    /// Agent relais dont le tunnel porte la connexion, s'il y en a un.
    pub via_relay: Option<TargetId>,
    /// Connexion arrivée par la WebSocket de l'interface (`websocket.rs`) :
    /// constaté par le serveur, jamais déclaré par l'agent.
    pub via_websocket: bool,
}

/// Chemin d'une route sous `/api`, depuis sa constante partagée.
fn under_api(path: &str) -> String {
    path.strip_prefix("/api").unwrap_or(path).to_string()
}

/// Routeur complet du port des agents. `agent_routes` : le protocole des
/// agents tel que l'API le sert (`api::agent_routes`, dans `dumbmonit-api`),
/// passé par l'appelant.
pub fn router(state: AppState, agent_routes: Router<AppState>) -> Router {
    let certified = agent_routes
        .route("/agent/tls/renew", post(renew))
        .route(&under_api(RELAY_TUNNEL_PATH), get(open_tunnel))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_certificate));
    let open = Router::new().route("/agent/tls/enroll", post(enrol));
    // Fichiers d'installation, sans certificat client : machines d'un site
    // distant (un seul port) et machines derrière un relais.
    let site = Router::new()
        .route("/install.sh", get(site_install_sh))
        .route("/install.ps1", get(site_install_ps1))
        .route("/download/{name}", get(site_download));
    Router::new()
        .nest("/api", certified.merge(open))
        .merge(site)
        .fallback(not_found)
        .layer(middleware::from_fn(peer_extensions))
        .with_state(state)
}

/// Rend la connexion lisible par les extracteurs ordinaires : l'adresse
/// (`ConnectInfo<SocketAddr>`, pour les compteurs et les journaux) et ce que
/// la poignée de main a établi.
async fn peer_extensions(mut request: Request, next: Next) -> Response {
    if let Some(ConnectInfo(peer)) = request.extensions().get::<ConnectInfo<AgentPeer>>().cloned() {
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer.addr));
        request.extensions_mut().insert(peer);
    }
    next.run(request).await
}

/// Exige un certificat client délivré ici, non échu, et dont la machine
/// existe encore. Le certificat a déjà été vérifié par rustls ; reste à savoir
/// s'il n'a pas été révoqué entre-temps.
async fn require_certificate(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request.extensions().get::<AgentPeer>().cloned();
    let Some(fingerprint) = peer.as_ref().and_then(|peer| peer.certificate.clone()) else {
        return error(StatusCode::UNAUTHORIZED, CERT_REFUSED);
    };
    match pki::certificate_owner(&state.pool, &fingerprint).await {
        Ok(Some(target_id)) => {
            let via_relay = peer.as_ref().and_then(|peer| peer.via_relay);
            if let Some(relay) = via_relay {
                match relay_may_carry(&state, relay, target_id).await {
                    Ok(None) => {}
                    Ok(Some(refusal)) => return error(StatusCode::FORBIDDEN, refusal),
                    Err(cause) => {
                        tracing::error!(error = %format!("{cause:#}"), "agent relay check failed");
                        return error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
                    }
                }
            }
            let via_websocket = peer.as_ref().is_some_and(|peer| peer.via_websocket);
            let group = peer.and_then(|peer| peer.group);
            let cert = AgentCert { target_id, group, via_relay, via_websocket };
            request.extensions_mut().insert(cert);
            next.run(request).await
        }
        Ok(None) => error(StatusCode::UNAUTHORIZED, CERT_REFUSED),
        Err(cause) => {
            tracing::error!(error = %format!("{cause:#}"), "agent certificate check failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.")
        }
    }
}

/// Refus d'un agent qui n'appartient pas au client de son relais.
const OTHER_CLIENT: &str = "This relay belongs to another client: this agent cannot connect \
     through it. Install it directly, or through a relay of its own client.";

/// Refus d'un relais qui n'en est pas (ou plus) un.
const NOT_A_RELAY: &str = "This agent is not a relay: switch relay mode on for it in DumbMonit \
     before installing agents through it.";

/// Un relais peut-il porter cette machine ? `None` : oui ; sinon, le refus.
///
/// Le relais doit l'être encore, et la machine appartenir au même client
/// (MSP) : un relais posé chez un client n'est pas une porte vers les machines
/// d'un autre.
async fn relay_may_carry(
    state: &AppState,
    relay: TargetId,
    target_id: TargetId,
) -> anyhow::Result<Option<&'static str>> {
    if relay == target_id {
        return Ok(Some(NOT_A_RELAY));
    }
    if !is_relay(state, relay).await? {
        return Ok(Some(NOT_A_RELAY));
    }
    let relay_client = crate::auth::clients::target_client(&state.pool, relay).await?;
    let machine_client = crate::auth::clients::target_client(&state.pool, target_id).await?;
    Ok((relay_client.is_none() || relay_client != machine_client).then_some(OTHER_CLIENT))
}

/// Vrai si la machine est un relais : déclaré par l'agent, ou demandé depuis
/// l'interface (ou par son jeton).
async fn is_relay(state: &AppState, target_id: TargetId) -> anyhow::Result<bool> {
    Ok(agent::host(&state.pool, target_id)
        .await?
        .is_some_and(|host| host.relay || host.relay_wanted))
}

/// Ce qu'un relais demande par `Upgrade:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TunnelKind {
    /// Un tunnel pour une seule connexion ([`RELAY_TUNNEL_PROTOCOL`]).
    Single,
    /// La connexion multiplexée ([`RELAY_MUX_PROTOCOL`]).
    Multiplexed,
}

/// Lit `Upgrade:` : le protocole demandé, s'il est l'un des nôtres.
fn tunnel_kind(upgrade: Option<&str>) -> Option<TunnelKind> {
    let upgrade = upgrade?.trim();
    if upgrade.eq_ignore_ascii_case(RELAY_TUNNEL_PROTOCOL) {
        Some(TunnelKind::Single)
    } else if upgrade.eq_ignore_ascii_case(RELAY_MUX_PROTOCOL) {
        Some(TunnelKind::Multiplexed)
    } else {
        None
    }
}

/// `GET /api/agent/relay/tunnel` (mise à niveau HTTP) : tunnel d'un agent du
/// site de ce relais vers ce port, ou connexion multiplexée qui portera ceux de
/// tout le site. Réservé à un relais authentifié par son certificat, et jamais
/// depuis un tunnel.
async fn open_tunnel(
    State(state): State<AppState>,
    Extension(cert): Extension<AgentCert>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    mut request: Request,
) -> Response {
    if cert.via_relay.is_some() {
        return error(StatusCode::FORBIDDEN, "A tunnel cannot be opened through another tunnel.");
    }
    // Une mise à niveau n'existe qu'en HTTP/1.1 : un relais la demande par une
    // connexion à part, jamais par celle, en HTTP/2, de ses requêtes.
    if request.version() != axum::http::Version::HTTP_11 {
        return error(
            StatusCode::HTTP_VERSION_NOT_SUPPORTED,
            "Relay tunnels are opened over HTTP/1.1.",
        );
    }
    let kind = tunnel_kind(request.headers().get(header::UPGRADE).and_then(|v| v.to_str().ok()));
    let Some(kind) = kind else {
        return error(
            StatusCode::UPGRADE_REQUIRED,
            "This route only opens a relay tunnel \
             (Upgrade: dumbmonit-tunnel/1 or dumbmonit-mux/1).",
        );
    };
    match is_relay(&state, cert.target_id).await {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::FORBIDDEN, NOT_A_RELAY),
        Err(cause) => {
            tracing::error!(error = %format!("{cause:#}"), "agent relay check failed");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
        }
    }
    let relay = cert.target_id;
    let grant = match tunnel::grant(&state, relay) {
        Ok(grant) => grant,
        Err(tunnel::Refusal::Busy) => {
            tracing::warn!(relay, "agent relay: tunnel ceiling reached");
            return error(StatusCode::TOO_MANY_REQUESTS, "Too many tunnels for this relay.");
        }
        Err(tunnel::Refusal::Closed) => {
            return error(StatusCode::SERVICE_UNAVAILABLE, "The agent channel is not ready.");
        }
    };
    let upgrade = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        match upgrade.await {
            Ok(upgraded) => {
                let upgraded = hyper_util::rt::TokioIo::new(upgraded);
                match kind {
                    TunnelKind::Single => grant.attach(upgraded, relay, addr).await,
                    TunnelKind::Multiplexed => grant.multiplex(state, upgraded, relay, addr).await,
                }
            }
            Err(cause) => tracing::debug!(relay, %cause, "agent relay: tunnel upgrade failed"),
        }
    });
    let protocol = match kind {
        TunnelKind::Single => RELAY_TUNNEL_PROTOCOL,
        TunnelKind::Multiplexed => RELAY_MUX_PROTOCOL,
    };
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static(protocol));
    response
}

/// Garde des fichiers d'installation. En direct, ils sont servis à qui les
/// demande, comme sur le port de l'interface : rien n'y est secret (le jeton
/// voyage dans les arguments de la commande, jamais dans l'URL). À travers le
/// tunnel d'un relais, seulement si celui-ci l'est encore. `None` : servi.
///
/// Jamais par la WebSocket de l'interface : la même adresse les sert déjà
/// en HTTPS ordinaire, et une session sans certificat n'y a droit qu'à
/// l'enrôlement.
async fn site_files_refused(state: &AppState, peer: Option<&AgentPeer>) -> Option<Response> {
    if peer.is_some_and(|peer| peer.via_websocket) {
        return Some(error(StatusCode::NOT_FOUND, "Not found."));
    }
    let relay = peer.and_then(|peer| peer.via_relay)?;
    match is_relay(state, relay).await {
        Ok(true) => None,
        Ok(false) => Some(error(StatusCode::FORBIDDEN, NOT_A_RELAY)),
        Err(cause) => {
            tracing::error!(error = %format!("{cause:#}"), "agent relay check failed");
            Some(error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error."))
        }
    }
}

async fn site_install_sh(
    State(state): State<AppState>,
    peer: Option<Extension<AgentPeer>>,
) -> Response {
    match site_files_refused(&state, peer.as_deref()).await {
        Some(refused) => refused,
        None => crate::web::agent_files::install_sh().await,
    }
}

async fn site_install_ps1(
    State(state): State<AppState>,
    peer: Option<Extension<AgentPeer>>,
) -> Response {
    match site_files_refused(&state, peer.as_deref()).await {
        Some(refused) => refused,
        None => crate::web::agent_files::install_ps1().await,
    }
}

async fn site_download(
    State(state): State<AppState>,
    peer: Option<Extension<AgentPeer>>,
    name: Path<String>,
) -> Response {
    if let Some(refused) = site_files_refused(&state, peer.as_deref()).await {
        return refused;
    }
    crate::web::agent_files::download(State(state), name).await
}

/// `POST /api/agent/tls/enroll` : jeton d'enrôlement (et secret de liaison
/// d'une machine déjà liée) contre un certificat client.
///
/// Les échecs comptent par adresse, comme les connexions à l'interface : un
/// script qui essaie des jetons est bloqué après quelques tentatives.
async fn enrol(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    peer: Option<Extension<AgentPeer>>,
    headers: HeaderMap,
    body: Result<Json<TlsEnrolRequest>, JsonRejection>,
) -> Response {
    let via_relay = peer.and_then(|Extension(peer)| peer.via_relay);
    let keys: Vec<Key> = ip.map(Key::Ip).into_iter().collect();
    let now = Instant::now();
    if let Err(wait) = state.agent_tls().limits().check(&keys, now) {
        let mut response = error(StatusCode::TOO_MANY_REQUESTS, "Too many attempts, try later.");
        if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        return response;
    }
    let fail = |status: StatusCode, message: &str| {
        state.agent_tls().limits().record_failure(&keys, Instant::now());
        error(status, message)
    };
    let Ok(Json(request)) = body else {
        return fail(StatusCode::BAD_REQUEST, "Unreadable enrolment request.");
    };
    let Some(public_key) = decode_key(&request.public_key) else {
        return fail(StatusCode::BAD_REQUEST, "Invalid public key.");
    };

    let bearer = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let secret = headers.get(AGENT_SECRET_HEADER).and_then(|value| value.to_str().ok());
    if let Some(relay) = via_relay {
        // Par un relais : le jeton doit être celui d'un client que ce relais
        // sert. Un jeton inconnu est refusé plus bas, comme en direct.
        let checked = async {
            if !is_relay(&state, relay).await? {
                return Ok::<_, anyhow::Error>(Some(NOT_A_RELAY));
            }
            let relay_client = crate::auth::clients::target_client(&state.pool, relay).await?;
            let token_client = agent::token_client_of(&state.pool, bearer).await?;
            Ok(match token_client {
                Some(client) if Some(client) != relay_client => Some(OTHER_CLIENT),
                _ => None,
            })
        };
        match checked.await {
            Ok(None) => {}
            Ok(Some(refusal)) => return fail(StatusCode::FORBIDDEN, refusal),
            Err(cause) => {
                tracing::error!(error = %format!("{cause:#}"), "agent relay check failed");
                return error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
            }
        }
    }
    let origin = agent::EnrolOrigin::network(ip);
    let enrolled =
        agent::enrol(&state.pool, &state.cipher, bearer, secret, &request.identity, &origin).await;
    let registration = match enrolled {
        Ok(registration) => registration,
        Err(IngestError::Unauthorized) => {
            return fail(StatusCode::UNAUTHORIZED, "Enrollment token missing, unknown or revoked.");
        }
        // En attente de validation : ni certificat ni échec compté, l'agent
        // réessaie de lui-même sans faire bloquer son adresse.
        Err(IngestError::Pending(message)) => return error(StatusCode::FORBIDDEN, &message),
        Err(IngestError::TooMany(message)) => {
            return error(StatusCode::TOO_MANY_REQUESTS, &message);
        }
        Err(IngestError::Forbidden(message)) => return fail(StatusCode::FORBIDDEN, &message),
        Err(IngestError::BadRequest(message)) => {
            return fail(StatusCode::BAD_REQUEST, &message);
        }
        Err(IngestError::Internal(cause)) => {
            tracing::error!(error = %format!("{cause:#}"), "agent enrolment failed");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.");
        }
    };
    state.agent_tls().limits().record_success(&keys);
    if let Err(cause) = super::note_route(&state.pool, registration.target_id, via_relay).await {
        tracing::warn!(error = %format!("{cause:#}"), "agent relay not recorded");
    }
    tracing::info!(
        target = registration.target_id,
        host = request.identity.hostname,
        via_relay,
        "agent enrolled on the encrypted channel"
    );
    issue(&state, registration.target_id, &public_key, registration.issued_secret).await
}

/// `POST /api/agent/tls/renew` : nouvelle clé publique, sous le certificat en
/// cours (le garde l'a déjà vérifié).
async fn renew(
    State(state): State<AppState>,
    Extension(cert): Extension<AgentCert>,
    body: Result<Json<TlsRenewRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = body else {
        return error(StatusCode::BAD_REQUEST, "Unreadable renewal request.");
    };
    let Some(public_key) = decode_key(&request.public_key) else {
        return error(StatusCode::BAD_REQUEST, "Invalid public key.");
    };
    issue(&state, cert.target_id, &public_key, None).await
}

/// Signe la clé et rend le certificat, avec les empreintes à épingler.
async fn issue(
    state: &AppState,
    target_id: TargetId,
    public_key: &[u8],
    agent_secret: Option<String>,
) -> Response {
    match pki::issue_client(&state.pool, &state.cipher, target_id, public_key).await {
        Ok(issued) => {
            let body = TlsCertificate {
                certificate: BASE64.encode(&issued.der),
                not_after_ms: issued.not_after_ms,
                pins: state.agent_tls().pins(),
                agent_secret,
            };
            let mut response = Json(body).into_response();
            if let Some(offer) = offer(state)
                && let Ok(value) = HeaderValue::from_str(&offer.to_header())
            {
                response.headers_mut().insert(AGENT_TLS_HEADER, value);
            }
            response
        }
        Err(cause) => {
            tracing::error!(error = %format!("{cause:#}"), "agent certificate not issued");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.")
        }
    }
}

/// Clé publique en base64, contrôlée : un point P-256 valide, rien d'autre.
fn decode_key(raw: &str) -> Option<Vec<u8>> {
    let key = BASE64.decode(raw.trim()).ok()?;
    pki::check_public_key(&key).ok()?;
    Some(key)
}

async fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "Not found.")
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_asks_for_a_tunnel_or_for_the_multiplexed_connection_and_nothing_else() {
        assert_eq!(tunnel_kind(Some("dumbmonit-tunnel/1")), Some(TunnelKind::Single));
        assert_eq!(tunnel_kind(Some(" DumbMonit-Mux/1 ")), Some(TunnelKind::Multiplexed));
        assert_eq!(tunnel_kind(Some("websocket")), None);
        // Une liste n'est pas lue : le relais demande un protocole à la fois,
        // comme le serveur antérieur l'attendait.
        assert_eq!(tunnel_kind(Some("dumbmonit-mux/1, dumbmonit-tunnel/1")), None);
        assert_eq!(tunnel_kind(None), None);
    }
}
