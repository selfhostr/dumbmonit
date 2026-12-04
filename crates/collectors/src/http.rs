//! Clients HTTP partagés entre les collecteurs qui parlent à une API REST
//! (Proxmox VE, Proxmox Backup Server, Synology…).
//!
//! Un client `reqwest` porte son propre pool de connexions, son résolveur DNS
//! et sa configuration TLS : en construire un par collecteur — et *a fortiori*
//! deux, vérifié et non vérifié — multiplie d'autant les threads et les tampons
//! sans rien apporter. Deux clients pour tout le serveur suffisent : la politique
//! TLS est la seule chose qui ne se change pas par requête, tout le reste (délai,
//! en-têtes d'authentification) se règle sur le `RequestBuilder`.

use std::sync::OnceLock;
use std::time::Duration;

use dumbmonit_proto::ProbeError;

/// Délai d'établissement de la connexion TCP + TLS.
///
/// Un équipement éteint se manifeste par un `SYN` sans réponse : cinq secondes
/// suffisent à le constater sans faire attendre les autres cibles.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Durée de conservation d'une connexion inactive dans le pool.
///
/// Les cibles sont interrogées toutes les 30 à 60 s : garder la connexion
/// ouverte entre deux interrogations évite une poignée de main TLS complète à
/// chaque fois, ce qui est la part la plus coûteuse d'une collecte Proxmox.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Encode un segment de chemin ou une valeur de formulaire : tout sauf les
/// caractères « non réservés » de la RFC 3986 (`A-Z a-z 0-9 - _ . ~`).
pub(crate) fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Encode un corps `application/x-www-form-urlencoded`.
///
/// Écrit à la main faute d'encodeur dans les fonctionnalités retenues de
/// `reqwest`. Un mot de passe contient volontiers `+`, `&` ou `%` : le laisser
/// passer tel quel produirait un refus incompréhensible à l'authentification.
pub(crate) fn form_urlencoded(pairs: &[(&str, &str)]) -> String {
    let encoded: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect();
    encoded.join("&")
}

/// Déroule la chaîne de causes d'une erreur `reqwest` : le détail utile (refus de
/// connexion, certificat, DNS) se trouve tout au fond, pas dans le message de tête.
pub(crate) fn cause_chain(error: &reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

/// Traduit une erreur de transport `reqwest` en `ProbeError`.
///
/// La distinction est structurante : seuls `Timeout` et `Unreachable` alimentent
/// l'alerte « équipement hors ligne ». Un certificat refusé est classé en
/// configuration (`certificate_message` explique quoi faire), sans quoi tout
/// homelab en certificat auto-signé afficherait son équipement comme éteint.
pub(crate) fn map_transport(
    error: &reqwest::Error,
    path: &str,
    timeout: Duration,
    certificate_message: &str,
) -> ProbeError {
    if error.is_timeout() {
        return ProbeError::Timeout(timeout);
    }
    // Une destination refusée par la garde est une erreur de configuration : ni
    // panne de l'équipement, ni nouvel essai utile.
    if let Some(refused) = crate::outbound::refusal_in(error) {
        return ProbeError::Config(refused.to_string());
    }
    if is_certificate_error(error) {
        return ProbeError::Config(certificate_message.to_string());
    }
    if error.is_decode() {
        return ProbeError::Protocol(format!("Unreadable response from {path}"));
    }
    ProbeError::Unreachable(format!("{path}: {}", cause_chain(error)))
}

/// Vrai si l'échec de connexion vient de la validation du certificat présenté.
///
/// `reqwest` range ces erreurs parmi les erreurs de connexion et n'expose pas de
/// prédicat dédié. On inspecte donc les *causes* (jamais le message de tête, qui
/// reprend l'URL : un hôte nommé `pve-tls.lan` n'est pas un certificat refusé) et
/// l'on ne retient que les libellés propres à la vérification de `rustls`. Une
/// poignée de main coupée (`peer closed connection without sending TLS
/// close_notify`, équipement qui redémarre) reste une panne de connexion.
pub fn is_certificate_error(error: &reqwest::Error) -> bool {
    certificate_in_chain(error)
}

/// Libellés de `rustls` (`InvalidCertificate`) et d'OpenSSL propres à un
/// certificat refusé.
const CERTIFICATE_MARKERS: [&str; 9] = [
    "invalid peer certificate",
    "invalid certificate",
    "certificate verify failed",
    "unknownissuer",
    "notvalidforname",
    "certexpired",
    "certnotyetvalid",
    "selfsigned",
    "badsignature",
];

fn certificate_in_chain(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = error.source();
    while let Some(current) = cause {
        if matches!(
            current.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(_))
        ) {
            return true;
        }
        let message = current.to_string().to_lowercase();
        if CERTIFICATE_MARKERS.iter().any(|marker| message.contains(marker)) {
            return true;
        }
        cause = current.source();
    }
    false
}

static VERIFIED: OnceLock<reqwest::Client> = OnceLock::new();
static UNVERIFIED: OnceLock<reqwest::Client> = OnceLock::new();

/// Résolutions imposées aux clients partagés : nom d'hôte → adresse locale.
///
/// Ne sert qu'au mode démonstration (`DUMBMONIT_DEMO`), où les équipements
/// fictifs (`pve.home.arpa`…) sont servis par des répondeurs en mémoire sur
/// `127.0.0.1`. À poser **avant** la première collecte : un client déjà
/// construit ne les verrait pas.
static RESOLVE_OVERRIDES: OnceLock<Vec<(String, std::net::SocketAddr)>> = OnceLock::new();

/// Fixe les résolutions imposées ; sans effet si elles l'ont déjà été.
pub fn set_resolve_overrides(overrides: Vec<(String, std::net::SocketAddr)>) {
    let _ = RESOLVE_OVERRIDES.set(overrides);
}

/// Le client partagé, construit à la première demande.
///
/// `insecure_tls` désactive toute vérification du certificat présenté. C'est
/// indispensable face à une installation Proxmox ou Synology par défaut, qui
/// s'annonce avec un certificat auto-signé, mais cela expose la connexion à une
/// interception : l'option n'est jamais implicite, elle vient d'une étiquette de
/// la cible.
pub fn client(insecure_tls: bool) -> Result<reqwest::Client, ProbeError> {
    let cell = if insecure_tls { &UNVERIFIED } else { &VERIFIED };
    if let Some(existing) = cell.get() {
        return Ok(existing.clone());
    }
    let built = build(insecure_tls)?;
    // Une course entre deux cibles construirait deux clients ; le perdant est
    // simplement jeté, ce qui est sans conséquence.
    let _ = cell.set(built.clone());
    Ok(cell.get().cloned().unwrap_or(built))
}

/// Seul point du code qui peut désactiver la vérification du certificat TLS.
///
/// Par défaut le certificat est vérifié. `accept_self_signed` ne vaut `true` que
/// lorsque l'administrateur l'a explicitement coché sur la cible ou le canal
/// (`insecure_tls`, faux par défaut) : un équipement de labo (Proxmox, Synology,
/// iDRAC, …) se présente souvent avec un certificat auto-signé. Seule exception
/// à constante `true` : le client partagé des canaux de notification, servi aux
/// seuls canaux où l'option est cochée (`notify::client_for`).
pub fn tls_policy(
    builder: reqwest::ClientBuilder,
    accept_self_signed: bool,
) -> reqwest::ClientBuilder {
    if !accept_self_signed {
        // Cas par défaut : chaîne de certificats et nom d'hôte vérifiés.
        return builder;
    }
    // Désactivation voulue, jamais implicite : on n'arrive ici que si
    // l'administrateur a coché `insecure_tls` sur cette cible ou ce canal (tag
    // ou réglage lu avec `false` pour valeur par défaut). Le risque
    // d'interception est alors accepté en connaissance de cause pour joindre un
    // équipement à certificat auto-signé. Les redirections restent bornées au
    // même hôte (`same_host_redirects`) et la politique ne fuit pas vers les
    // autres cibles : chaque politique a son propre client (`VERIFIED` /
    // `UNVERIFIED`).
    builder.danger_accept_invalid_certs(true)
}

fn build(accept_invalid_certs: bool) -> Result<reqwest::Client, ProbeError> {
    let mut builder = reqwest::Client::builder();
    for (host, address) in RESOLVE_OVERRIDES.get().into_iter().flatten() {
        builder = builder.resolve(host, *address);
    }
    tls_policy(builder, accept_invalid_certs)
        .connect_timeout(CONNECT_TIMEOUT)
        .pool_idle_timeout(POOL_IDLE_TIMEOUT)
        // Un cluster de trois nœuds passe par un seul proxy : deux connexions par
        // hôte couvrent les appels parallèles sans en garder dix ouvertes.
        .pool_max_idle_per_host(2)
        .user_agent(concat!("DumbMonit/", env!("CARGO_PKG_VERSION")))
        .redirect(same_host_redirects())
        // Ni métadonnées de cloud, ni services internes de DumbMonit : jugé sur
        // l'adresse réellement jointe, avant l'envoi (`outbound`).
        .connector_layer(crate::outbound::OutboundGuard)
        .build()
        .map_err(|error| ProbeError::Config(format!("HTTP client unavailable: {error}")))
}

/// Nombre maximal de redirections suivies vers le même hôte.
pub const MAX_REDIRECTS: usize = 5;

/// Politique de redirection des clients d'API : ne suivre que vers le même hôte.
///
/// `reqwest` suit par défaut jusqu'à dix redirections vers n'importe où, et ne
/// retire que `Authorization` et `Cookie` en changeant d'hôte : un `X-Api-Key`,
/// un `PRIVATE-TOKEN` ou un `X-Auth-Token` partirait chez la destination, et un
/// équipement compromis pourrait renvoyer la sonde vers la boucle locale (le
/// VictoriaMetrics embarqué) ou un service de métadonnées. Rester sur l'hôte
/// configuré ferme les deux portes : aucune adresse nouvelle n'est jamais
/// contactée, aucun identifiant ne quitte sa destination. Le passage de `http`
/// à `https` sur le même hôte reste admis, c'est la redirection la plus courante.
/// Une redirection refusée rend la réponse 3xx telle quelle, que l'appelant
/// rapporte comme un statut inattendu.
pub fn same_host_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let Some(origin) = attempt.previous().first() else { return attempt.stop() };
        if attempt.previous().len() > MAX_REDIRECTS {
            return attempt.stop();
        }
        if redirect_allowed(origin, attempt.url()) { attempt.follow() } else { attempt.stop() }
    })
}

/// Vrai si une redirection de `from` vers `to` reste sur le même hôte.
pub fn redirect_allowed(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    let same_host = match (from.host_str(), to.host_str()) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    };
    if !same_host {
        return false;
    }
    let same_endpoint =
        from.scheme() == to.scheme() && from.port_or_known_default() == to.port_or_known_default();
    let upgrade = from.scheme() == "http" && to.scheme() == "https";
    same_endpoint || upgrade
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_deux_politiques_tls_donnent_un_client_utilisable() {
        assert!(client(false).is_ok());
        assert!(client(true).is_ok());
        // Un second appel ne reconstruit rien : la cellule est déjà remplie.
        assert!(VERIFIED.get().is_some());
        assert!(UNVERIFIED.get().is_some());
    }

    fn url(text: &str) -> reqwest::Url {
        reqwest::Url::parse(text).expect("URL de test valide")
    }

    #[test]
    fn une_redirection_ne_quitte_jamais_l_hote_configure() {
        let from = url("https://pve.lan:8006/api2/json/version");
        assert!(redirect_allowed(&from, &url("https://pve.lan:8006/autre")));
        assert!(redirect_allowed(&from, &url("https://PVE.lan:8006/autre")));
        assert!(redirect_allowed(&url("http://nas.lan/api"), &url("https://nas.lan/api")));
        assert!(!redirect_allowed(&from, &url("http://127.0.0.1:8428/api/v1/export")));
        assert!(!redirect_allowed(&from, &url("http://169.254.169.254/latest/meta-data")));
        assert!(!redirect_allowed(&from, &url("https://pve.lan:9999/")));
        assert!(!redirect_allowed(&url("https://nas.lan/api"), &url("http://nas.lan/api")));
    }

    /// Répondeur d'une seule requête, qui renvoie `response` et signale l'appel.
    async fn responder(
        response: String,
    ) -> (std::net::SocketAddr, tokio::sync::oneshot::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = vec![0u8; 4096];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buffer[..read]).to_string());
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        (address, rx)
    }

    #[tokio::test]
    async fn une_redirection_vers_un_autre_hote_n_est_pas_suivie_et_l_en_tete_ne_part_pas() {
        // « Autre hôte » : `localhost` au lieu de `127.0.0.1`, même machine mais
        // nom différent — c'est le nom qui compte pour la politique.
        let (victim, mut hit) =
            responder("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok".to_string()).await;
        let (origin, _) = responder(format!(
            "HTTP/1.1 302 Found\r\nlocation: http://localhost:{}/vole\r\ncontent-length: 0\r\n\r\n",
            victim.port()
        ))
        .await;

        let response = build(false)
            .unwrap()
            .get(format!("http://{origin}/api"))
            .header("X-Api-Key", "cle-tres-secrete")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 302, "the cross-host redirect must not be followed");
        // Laisse à un éventuel appel le temps d'arriver, même sur une machine chargée.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(hit.try_recv().is_err(), "the redirect target must never be contacted");
    }
}

#[cfg(test)]
mod certificats {
    use super::*;

    /// Une erreur dont le message de tête (l'URL) ne doit jamais compter.
    #[derive(Debug)]
    struct Chaine(String, Option<Box<dyn std::error::Error + Send + Sync>>);

    impl std::fmt::Display for Chaine {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Chaine {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_ref().map(|e| e.as_ref() as &(dyn std::error::Error + 'static))
        }
    }

    fn avec_cause(tete: &str, cause: &str) -> Chaine {
        Chaine(tete.into(), Some(Box::new(std::io::Error::other(cause.to_string()))))
    }

    #[test]
    fn un_certificat_refuse_est_reconnu() {
        for cause in [
            "invalid peer certificate: UnknownIssuer",
            "invalid peer certificate: Expired",
            "invalid peer certificate: NotValidForName",
        ] {
            let erreur = avec_cause("error sending request for url (https://pve.lan/)", cause);
            assert!(certificate_in_chain(&erreur), "{cause}");
        }
        let rustls = Chaine(
            "x".into(),
            Some(Box::new(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))),
        );
        assert!(certificate_in_chain(&rustls));
    }

    #[test]
    fn le_mot_tls_dans_lurl_ou_une_poignee_de_main_coupee_ne_sont_pas_un_certificat() {
        let url = avec_cause(
            "error sending request for url (https://pve-tls.lan:8006/api2/json)",
            "tcp connect error: Connection refused (os error 111)",
        );
        assert!(!certificate_in_chain(&url));

        let coupee = avec_cause(
            "error sending request for url (https://pve.lan:8006/)",
            "peer closed connection without sending TLS close_notify",
        );
        assert!(!certificate_in_chain(&coupee));

        let alerte = avec_cause("x", "received fatal alert: HandshakeFailure (tls)");
        assert!(!certificate_in_chain(&alerte));
    }
}
