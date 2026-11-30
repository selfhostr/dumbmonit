//! Garde des connexions sortantes des intégrations : jamais vers un service de
//! métadonnées de cloud, jamais vers les services internes de DumbMonit.
//!
//! Une intégration (REST, Proxmox, Prometheus…) se connecte à l'adresse que
//! l'administrateur lui donne : un homelab surveille des adresses privées, et
//! parfois des services de la boucle locale quand le serveur tourne sur l'hôte.
//! Tout cela reste permis. Deux familles d'adresses ne le sont jamais :
//!
//! - les services de métadonnées des fournisseurs de cloud
//!   ([`is_metadata`]), qui rendent les identifiants de l'instance à qui les
//!   demande depuis elle ;
//! - les adresses `IP:port` des services internes de ce serveur — son port
//!   web, le port des agents, le VictoriaMetrics et le VictoriaLogs embarqués,
//!   le conteneur du navigateur — que le serveur déclare au démarrage
//!   ([`protect`]). Ils n'ont pas d'authentification pour certains, et se
//!   croient seuls à se parler.
//!
//! La vérification a lieu **après** l'établissement de la connexion TCP et
//! **avant** l'envoi de la requête, sur l'adresse réellement jointe
//! ([`OutboundGuard`], couche de connecteur de `reqwest`). Elle couvre donc les
//! adresses littérales, les noms, les redirections et le « DNS rebinding »
//! d'un coup, sans dépendre de l'URL saisie. Les canaux de notification
//! (`notify::guard` côté serveur) partagent la même liste d'adresses internes.

use std::fmt;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::RwLock;
use std::task::{Context, Poll};

use hyper_util::client::legacy::connect::{Connection, HttpInfo};
use tower_layer::Layer;
use tower_service::Service;

/// Adresses internes à ne jamais contacter, renseignées au démarrage.
static INTERNAL: RwLock<Vec<SocketAddr>> = RwLock::new(Vec::new());

/// Ajoute des adresses internes à la liste des destinations refusées.
///
/// Une adresse non spécifiée (`0.0.0.0`, `::`) ou de boucle locale couvre toute
/// la boucle locale sur ce port : un serveur à l'écoute sur `0.0.0.0:8080` se
/// joint aussi bien par `127.0.0.1:8080` que par `[::1]:8080`.
pub fn protect(addresses: impl IntoIterator<Item = SocketAddr>) {
    let mut internal = INTERNAL.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    for address in addresses {
        if !internal.contains(&address) {
            internal.push(address);
        }
    }
}

/// Les adresses internes déclarées jusqu'ici.
pub fn internal() -> Vec<SocketAddr> {
    INTERNAL.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Ramène les adresses IPv4 encapsulées dans IPv6 (`::ffff:127.0.0.1`) à leur
/// forme IPv4, pour qu'elles ne passent pas à côté de la comparaison.
pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

/// Boucle locale ou adresse non spécifiée : une connexion vers `0.0.0.0` aboutit
/// sur la boucle locale.
fn is_local(ip: IpAddr) -> bool {
    ip.is_loopback() || ip.is_unspecified()
}

/// Vrai si `target` désigne la même machine que l'adresse interne `internal`.
pub fn same_host(internal: IpAddr, target: IpAddr) -> bool {
    let (internal, target) = (canonical(internal), canonical(target));
    if is_local(internal) { is_local(target) } else { internal == target }
}

/// Vrai si se connecter à `target` revient à joindre l'adresse interne `internal`.
pub fn reaches(internal: SocketAddr, target: SocketAddr) -> bool {
    internal.port() == target.port() && same_host(internal.ip(), target.ip())
}

/// Adresse d'un service de métadonnées de fournisseur de cloud : AWS, GCP,
/// Azure, OpenStack et la plupart des autres sur `169.254.169.254`, les
/// conteneurs AWS (ECS, EKS) sur `169.254.170.2` et `169.254.170.23`, AWS en
/// IPv6 sur `fd00:ec2::254` et `fd00:ec2::23`, Alibaba sur `100.100.100.200`.
pub fn is_metadata(ip: IpAddr) -> bool {
    const V4: [Ipv4Addr; 4] = [
        Ipv4Addr::new(169, 254, 169, 254),
        Ipv4Addr::new(169, 254, 170, 2),
        Ipv4Addr::new(169, 254, 170, 23),
        Ipv4Addr::new(100, 100, 100, 200),
    ];
    const V6: [Ipv6Addr; 2] = [
        Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x254),
        Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x23),
    ];
    match canonical(ip) {
        IpAddr::V4(v4) => V4.contains(&v4),
        IpAddr::V6(v6) => V6.contains(&v6),
    }
}

/// Pourquoi une adresse est refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Service de métadonnées d'un fournisseur de cloud.
    Metadata,
    /// Service interne de DumbMonit.
    Internal,
}

/// Juge une adresse : `None` si elle peut être jointe.
pub fn judge(address: SocketAddr, internal: &[SocketAddr]) -> Option<Reason> {
    if is_metadata(address.ip()) {
        return Some(Reason::Metadata);
    }
    internal.iter().any(|endpoint| reaches(*endpoint, address)).then_some(Reason::Internal)
}

/// Connexion refusée par la garde. Un type à part, retrouvé dans la chaîne des
/// causes par [`refusal_in`] pour en faire une erreur de configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub address: SocketAddr,
    pub reason: Reason,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason {
            Reason::Metadata => write!(
                f,
                "{} is a cloud metadata service: DumbMonit never connects to it",
                self.address
            ),
            Reason::Internal => write!(
                f,
                "{} is a service of DumbMonit itself (web interface, agent port, metrics or \
                 logs database, browser container): integrations cannot connect to it",
                self.address
            ),
        }
    }
}

impl std::error::Error for Refused {}

/// Retrouve un refus dans la chaîne des causes d'une erreur.
pub fn refusal_in(error: &(dyn std::error::Error + 'static)) -> Option<Refused> {
    let mut cause = Some(error);
    while let Some(inner) = cause {
        if let Some(refused) = inner.downcast_ref::<Refused>() {
            return Some(refused.clone());
        }
        cause = inner.source();
    }
    None
}

/// Couche de connecteur `reqwest` : la connexion établie, son adresse distante
/// est jugée avant que le moindre octet de la requête ne parte.
#[derive(Debug, Clone, Copy, Default)]
pub struct OutboundGuard;

impl<S> Layer<S> for OutboundGuard {
    type Service = Guarded<S>;

    fn layer(&self, inner: S) -> Guarded<S> {
        Guarded { inner }
    }
}

/// Connecteur gardé (voir [`OutboundGuard`]).
#[derive(Debug, Clone)]
pub struct Guarded<S> {
    inner: S,
}

impl<S, R> Service<R> for Guarded<S>
where
    S: Service<R>,
    S::Future: Send + 'static,
    S::Response: Connection + Send + 'static,
    S::Error: From<Refused> + Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: R) -> Self::Future {
        let connecting = self.inner.call(request);
        Box::pin(async move {
            let connection = connecting.await?;
            let mut extras = http::Extensions::new();
            connection.connected().get_extras(&mut extras);
            // Sans adresse connue (un transport qui ne la donne pas), rien à juger.
            if let Some(info) = extras.get::<HttpInfo>() {
                let address = info.remote_addr();
                if let Some(reason) = judge(address, &internal()) {
                    tracing::warn!(adresse = %address, ?reason, "connexion sortante refusée");
                    return Err(Refused { address, reason }.into());
                }
            }
            Ok(connection)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    #[test]
    fn les_services_de_metadonnees_sont_toujours_refuses() {
        for target in [
            "169.254.169.254:80",
            "169.254.170.2:80",
            "[fd00:ec2::254]:80",
            "100.100.100.200:80",
            "[::ffff:169.254.169.254]:80",
        ] {
            assert_eq!(judge(addr(target), &[]), Some(Reason::Metadata), "{target}");
        }
    }

    #[test]
    fn les_services_internes_sont_refuses_sur_leur_port_seulement() {
        let internal = [addr("127.0.0.1:8428"), addr("127.0.0.1:9428"), addr("0.0.0.0:8080")];
        for target in ["127.0.0.1:9428", "[::1]:8428", "127.0.0.1:8080", "[::1]:8080"] {
            assert_eq!(judge(addr(target), &internal), Some(Reason::Internal), "{target}");
        }
        // Le reste du réseau local, et la boucle locale sur un autre port, restent permis.
        for target in ["192.168.1.10:8006", "10.0.0.2:8428", "127.0.0.1:8123", "[fd00::1]:443"] {
            assert_eq!(judge(addr(target), &internal), None, "{target}");
        }
    }

    #[test]
    fn un_refus_dit_pourquoi_et_se_retrouve_dans_la_chaine_des_causes() {
        let refused = Refused { address: addr("127.0.0.1:9428"), reason: Reason::Internal };
        assert!(refused.to_string().contains("DumbMonit itself"));
        let boxed: Box<dyn std::error::Error + Send + Sync> = refused.clone().into();
        assert_eq!(refusal_in(boxed.as_ref()), Some(refused));
    }
}
