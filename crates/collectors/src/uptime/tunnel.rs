//! Tunnel SSH par sonde : joindre un service à travers un bastion.
//!
//! Un moniteur qui porte l'étiquette `ssh_tunnel` (`utilisateur@bastion[:port]`)
//! est sondé à travers une session SSH ouverte pour l'occasion : le registre
//! ([`crate::Registry::probe`]) ouvre un écouteur local, relaie chaque connexion
//! par un canal `direct-tcpip` du bastion vers la destination, sonde l'écouteur
//! à la place de la destination, puis referme tout. Le service n'a ainsi pas à
//! être joignable depuis DumbMonit, seulement depuis le bastion.
//!
//! Deux formes de relais :
//!
//! * **redirection de port** (TCP, TLS, SSH, serveur de jeu Minecraft) : la
//!   sonde vise `127.0.0.1:port_local`, tout part vers la destination ;
//! * **mandataire HTTP** (sonde HTTP) : la sonde garde son URL — nom d'hôte, SNI
//!   et certificat compris — et passe par un mandataire local qui ouvre le canal
//!   vers l'hôte de l'URL (`CONNECT` pour HTTPS, forme absolue pour HTTP), et
//!   vers lui seul.
//!
//! # Identifiants et clé d'hôte
//!
//! `ssh_tunnel_password` ou `ssh_tunnel_key` (clé OpenSSH Ed25519 ou ECDSA)
//! portent le secret ; l'API exige qu'ils citent une **variable globale
//! secrète** (`{$BASTION_KEY}`), chiffrée et jamais renvoyée, que le serveur
//! développe au moment de sonder. `ssh_tunnel_fingerprint` (`SHA256:…`) épingle
//! la clé du bastion : sans elle, la connexion est coupée avant toute
//! authentification et l'erreur cite l'empreinte vue, à vérifier puis à
//! recopier — jamais de confiance au premier usage.
//!
//! Les sondes UDP (Source, DNS, NTP…) ne passent pas par SSH : refusé.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dumbmonit_proto::{ProbeError, Sample, Target};
use russh::client;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::tags;

/// `utilisateur@bastion[:port]`.
pub const TAG: &str = "ssh_tunnel";
pub const PASSWORD_TAG: &str = "ssh_tunnel_password";
pub const KEY_TAG: &str = "ssh_tunnel_key";
pub const FINGERPRINT_TAG: &str = "ssh_tunnel_fingerprint";
/// Posée par le registre sur la copie de la cible : l'adresse du mandataire
/// local que la sonde HTTP doit utiliser. Jamais saisie par l'utilisateur.
pub const PROXY_TAG: &str = "__ssh_tunnel_proxy";

/// Types de moniteur qui savent passer par un tunnel.
pub const KINDS: &[&str] = &["tcp", "tls", "ssh", "http", "gameserver"];

/// En-tête de requête HTTP lu au plus par le mandataire.
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// Ce que disent les étiquettes d'un moniteur tunnelisé.
#[derive(Clone)]
pub struct Spec {
    pub user: String,
    pub host: String,
    pub port: u16,
    password: Option<String>,
    key: Option<String>,
    pub fingerprint: Option<String>,
}

impl std::fmt::Debug for Spec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spec")
            .field("user", &self.user)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// Le tunnel demandé par la cible, `None` si elle n'en demande pas.
pub fn spec(target: &Target) -> Result<Option<Spec>, ProbeError> {
    let Some(raw) = tags::tag(target, TAG) else { return Ok(None) };
    if !KINDS.contains(&target.kind.as_str()) {
        return Err(ProbeError::Config(format!(
            "the SSH tunnel is available for TCP, TLS, SSH, HTTP and game server monitors, \
             not for \"{}\"",
            target.kind
        )));
    }
    let (user, rest) = raw.split_once('@').ok_or_else(|| {
        ProbeError::Config(format!("\"{TAG}\" must read \"user@bastion[:port]\", got \"{raw}\""))
    })?;
    if user.is_empty() {
        return Err(ProbeError::Config(format!("\"{TAG}\" has no user name")));
    }
    let (host, port) = tags::split_host_port(rest, 22)?;
    let secret = |key: &str| {
        tags::tag(target, key).filter(|value| !value.contains("{$")).map(str::to_string)
    };
    let password = secret(PASSWORD_TAG);
    let key = secret(KEY_TAG);
    if password.is_none() && key.is_none() {
        return Err(ProbeError::Config(format!(
            "the SSH tunnel needs \"{PASSWORD_TAG}\" or \"{KEY_TAG}\", citing a secret variable \
             that exists (Settings, Monitoring, Variables)"
        )));
    }
    Ok(Some(Spec {
        user: user.to_string(),
        host,
        port,
        password,
        key,
        fingerprint: tags::tag(target, FINGERPRINT_TAG).map(str::to_string),
    }))
}

/// Vérification de la clé du bastion contre l'empreinte épinglée.
struct Pinned {
    pinned: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Pinned {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let data = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.key_data(),
            PublicKeyOrCertificate::Certificate(certificate) => certificate.public_key(),
        };
        let fingerprint = data.fingerprint(HashAlg::Sha256).to_string();
        let accepted = self.pinned.as_deref() == Some(fingerprint.as_str());
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(fingerprint);
        }
        Ok(accepted)
    }
}

type Session = Arc<client::Handle<Pinned>>;

fn unreachable(what: &str, error: impl std::fmt::Display) -> ProbeError {
    ProbeError::Unreachable(format!("SSH tunnel: {what}: {error}"))
}

/// Ouvre et authentifie la session vers le bastion.
async fn connect(spec: &Spec, timeout: Duration) -> Result<Session, ProbeError> {
    let seen = Arc::new(Mutex::new(None));
    let handler = Pinned { pinned: spec.fingerprint.clone(), seen: seen.clone() };
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(timeout),
        ..client::Config::default()
    });
    let address = (spec.host.as_str(), spec.port);
    let connected = tokio::time::timeout(timeout, client::connect(config, address, handler)).await;
    let seen = seen.lock().ok().and_then(|seen| seen.clone());
    let mut handle = match connected {
        Err(_) => return Err(ProbeError::Timeout(timeout)),
        Ok(Ok(handle)) => handle,
        Ok(Err(error)) => {
            if let Some(seen) = &seen
                && spec.fingerprint.as_deref() != Some(seen.as_str())
            {
                return Err(ProbeError::Config(match &spec.fingerprint {
                    None => format!(
                        "the host key of the bastion {} is not confirmed: check that its \
                         fingerprint is {seen}, then set \"{FINGERPRINT_TAG}\" to it",
                        spec.host
                    ),
                    Some(_) => format!(
                        "the bastion {} presented another host key ({seen}) than \
                         \"{FINGERPRINT_TAG}\": nothing was sent",
                        spec.host
                    ),
                }));
            }
            return Err(unreachable(&format!("{}:{}", spec.host, spec.port), error));
        }
    };
    if seen.is_none() || seen != spec.fingerprint {
        return Err(ProbeError::Config("the bastion presented no confirmed host key".into()));
    }

    let mut authenticated = false;
    if let Some(pem) = &spec.key {
        let key = russh::keys::decode_secret_key(pem, None).map_err(|error| {
            ProbeError::Config(format!("\"{KEY_TAG}\" is not an OpenSSH private key: {error}"))
        })?;
        if key.algorithm().is_rsa() {
            return Err(ProbeError::Config(
                "RSA keys are not accepted for the SSH tunnel: use Ed25519 or ECDSA".into(),
            ));
        }
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), None);
        let attempt = handle.authenticate_publickey(spec.user.as_str(), key);
        let result = tokio::time::timeout(timeout, attempt)
            .await
            .map_err(|_| ProbeError::Timeout(timeout))?
            .map_err(|error| unreachable("authentication", error))?;
        authenticated = result.success();
    }
    if !authenticated && let Some(password) = &spec.password {
        let attempt = handle.authenticate_password(spec.user.as_str(), password.as_str());
        let result = tokio::time::timeout(timeout, attempt)
            .await
            .map_err(|_| ProbeError::Timeout(timeout))?
            .map_err(|error| unreachable("authentication", error))?;
        authenticated = result.success();
    }
    if !authenticated {
        return Err(ProbeError::Config(format!(
            "the bastion {} refused the user {} with this key or password",
            spec.host, spec.user
        )));
    }
    Ok(Arc::new(handle))
}

/// Un canal vers `host:port`, vu du bastion.
async fn channel(
    session: &Session,
    host: &str,
    port: u16,
) -> std::io::Result<std::pin::Pin<Box<russh::ChannelStream<client::Msg>>>> {
    let channel = session
        .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0)
        .await
        .map_err(std::io::Error::other)?;
    Ok(Box::pin(channel.into_stream()))
}

/// Un tunnel ouvert : l'écouteur local et la tâche qui relaie. Refermé quand
/// il est abandonné.
pub struct Tunnel {
    pub local: SocketAddr,
    task: JoinHandle<()>,
    session: Session,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
        let session = self.session.clone();
        tokio::spawn(async move {
            let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        });
    }
}

async fn listen() -> Result<TcpListener, ProbeError> {
    TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| ProbeError::Config(format!("SSH tunnel: no local port: {error}")))
}

/// Redirection de port : chaque connexion locale part vers `host:port`.
pub async fn forward(
    spec: &Spec,
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<Tunnel, ProbeError> {
    let session = connect(spec, timeout).await?;
    let listener = listen().await?;
    let local = listener.local_addr().map_err(|error| unreachable("local port", error))?;
    let relay = session.clone();
    let host = host.to_string();
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let relay = relay.clone();
            let host = host.clone();
            tokio::spawn(async move {
                if let Ok(mut remote) = channel(&relay, &host, port).await {
                    let _ = tokio::io::copy_bidirectional(&mut socket, &mut remote).await;
                }
            });
        }
    });
    Ok(Tunnel { local, task, session })
}

/// Mandataire HTTP local vers la seule origine `host:port` de l'URL sondée.
pub async fn proxy(
    spec: &Spec,
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<Tunnel, ProbeError> {
    let session = connect(spec, timeout).await?;
    let listener = listen().await?;
    let local = listener.local_addr().map_err(|error| unreachable("local port", error))?;
    let relay = session.clone();
    let allowed = (host.to_ascii_lowercase(), port);
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let relay = relay.clone();
            let allowed = allowed.clone();
            tokio::spawn(async move {
                let _ = serve_proxied(socket, &relay, &allowed).await;
            });
        }
    });
    Ok(Tunnel { local, task, session })
}

/// Ce que le mandataire doit faire d'une requête.
#[derive(Debug, PartialEq, Eq)]
pub struct Proxied {
    pub host: String,
    pub port: u16,
    /// `CONNECT` : répondre 200 puis relayer ; sinon, l'en-tête à envoyer à
    /// l'origine, ligne de requête réécrite en forme d'origine.
    pub forward_head: Option<Vec<u8>>,
}

/// Analyse l'en-tête d'une requête faite à un mandataire.
pub fn parse_proxy_head(head: &[u8]) -> Result<Proxied, String> {
    let text = std::str::from_utf8(head).map_err(|_| "request head is not text")?;
    let (line, rest) = text.split_once("\r\n").ok_or("no request line")?;
    let mut parts = line.splitn(3, ' ');
    let (method, target, version) = match (parts.next(), parts.next(), parts.next()) {
        (Some(method), Some(target), Some(version)) => (method, target, version),
        _ => return Err("malformed request line".into()),
    };
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = tags::split_host_port(target, 443).map_err(|error| error.to_string())?;
        return Ok(Proxied { host: host.to_ascii_lowercase(), port, forward_head: None });
    }
    let url = reqwest::Url::parse(target).map_err(|_| format!("not an absolute URL: {target}"))?;
    if url.scheme() != "http" {
        return Err(format!("only http:// is relayed in clear, got {}", url.scheme()));
    }
    let host = url.host_str().ok_or("no host in the URL")?.trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(80);
    let mut path = url.path().to_string();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let head = format!("{method} {path} {version}\r\n{rest}");
    Ok(Proxied { host: host.to_ascii_lowercase(), port, forward_head: Some(head.into_bytes()) })
}

async fn serve_proxied(
    mut socket: TcpStream,
    session: &Session,
    allowed: &(String, u16),
) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let end = loop {
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        head.extend_from_slice(&chunk[..read]);
        if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if head.len() > MAX_HEAD_BYTES {
            socket.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\n\r\n").await?;
            return Ok(());
        }
    };
    let request = match parse_proxy_head(&head[..end]) {
        Ok(request) if request.host == allowed.0 && request.port == allowed.1 => request,
        _ => {
            socket.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await?;
            return Ok(());
        }
    };
    let mut remote = match channel(session, &request.host, request.port).await {
        Ok(remote) => remote,
        Err(_) => {
            socket.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await?;
            return Ok(());
        }
    };
    match &request.forward_head {
        None => socket.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?,
        Some(forward) => remote.write_all(forward).await?,
    }
    remote.write_all(&head[end..]).await?;
    tokio::io::copy_bidirectional(&mut socket, &mut remote).await?;
    Ok(())
}

/// Port par défaut d'un type tunnelisé quand ni l'adresse ni l'étiquette
/// `port` ne le donnent ; `None` : il est obligatoire.
fn default_port(target: &Target) -> Option<u16> {
    match target.kind.as_str() {
        "tls" => Some(443),
        "ssh" => Some(22),
        "gameserver" => Some(25_565),
        _ => None,
    }
}

/// La destination d'un moniteur à redirection de port : l'hôte et le port qu'il
/// viserait sans tunnel.
pub fn destination(target: &Target) -> Result<(String, u16), ProbeError> {
    let (host, port) = tags::split_host_port(&target.address, default_port(target).unwrap_or(0))?;
    let port = tags::parse_u32(target, "port", u32::from(port), 0..=65_535)? as u16;
    if port == 0 {
        return Err(ProbeError::Config(
            "through an SSH tunnel, give the port in the address (\"host:port\")".into(),
        ));
    }
    if target.kind == "gameserver"
        && tags::tag(target, "protocol").is_none_or(|p| !p.eq_ignore_ascii_case("minecraft"))
    {
        return Err(ProbeError::Config(
            "only Minecraft servers can be queried through an SSH tunnel: the Source query is \
             UDP, which SSH does not carry"
                .into(),
        ));
    }
    Ok((host, port))
}

/// La copie de la cible que la sonde voit, et le tunnel à garder ouvert pendant
/// qu'elle tourne.
pub async fn route(
    target: &Target,
    spec: &Spec,
    timeout: Duration,
) -> Result<(Target, Tunnel, Relabel), ProbeError> {
    let mut routed = target.clone();
    // L'écouteur local est sur la boucle locale : la sonde doit avoir le droit
    // d'y aller. Les secrets du bastion ne la regardent pas.
    routed.tags.insert("allow_private_targets".into(), "true".into());
    for key in [TAG, PASSWORD_TAG, KEY_TAG, FINGERPRINT_TAG] {
        routed.tags.remove(key);
    }
    if target.kind == "http" {
        // La même lecture que la sonde HTTP : sans schéma, c'est du HTTPS.
        let address = target.address.trim();
        let url = match address.contains("://") {
            true => address.to_string(),
            false => format!("https://{address}"),
        };
        let parsed = reqwest::Url::parse(&url)
            .map_err(|_| ProbeError::Config(format!("not a URL: \"{address}\"")))?;
        let host = parsed.host_str().unwrap_or_default().trim_matches(['[', ']']).to_string();
        let port = parsed.port_or_known_default().unwrap_or(80);
        let tunnel = proxy(spec, &host, port, timeout).await?;
        routed.tags.insert(PROXY_TAG.into(), format!("http://{}", tunnel.local));
        return Ok((routed, tunnel, Relabel::default()));
    }
    let (host, port) = destination(target)?;
    let tunnel = forward(spec, &host, port, timeout).await?;
    routed.address = tunnel.local.to_string();
    routed.tags.remove("port");
    if target.kind == "tls" && tags::tag(target, "server_name").is_none() {
        routed.tags.insert("server_name".into(), host.clone());
    }
    let relabel = Relabel { local_port: tunnel.local.port().to_string(), port: port.to_string() };
    Ok((routed, tunnel, relabel))
}

/// Remet dans les étiquettes des échantillons le port de la destination à la
/// place du port local, qui change à chaque sonde : sans cela, chaque mesure
/// ouvrirait une série neuve.
#[derive(Debug, Default)]
pub struct Relabel {
    local_port: String,
    port: String,
}

impl Relabel {
    pub fn apply(&self, samples: &mut [Sample]) {
        if self.local_port.is_empty() {
            return;
        }
        for sample in samples {
            if let Some(value) = sample.labels.get_mut("port")
                && *value == self.local_port
            {
                value.clone_from(&self.port);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uptime::tags::test_support::cible;

    #[test]
    fn a_tunnel_is_read_from_the_tags_and_needs_a_secret() {
        let none = cible("tcp", "db.internal:5432", &[]);
        assert!(spec(&none).unwrap().is_none());

        let full = cible(
            "tcp",
            "db.internal:5432",
            &[
                (TAG, "monitor@bastion.example.com:2222"),
                (KEY_TAG, "-----BEGIN OPENSSH PRIVATE KEY-----"),
                (FINGERPRINT_TAG, "SHA256:abc"),
            ],
        );
        let spec = spec(&full).unwrap().unwrap();
        assert_eq!(spec.user, "monitor");
        assert_eq!((spec.host.as_str(), spec.port), ("bastion.example.com", 2222));
        assert_eq!(spec.fingerprint.as_deref(), Some("SHA256:abc"));

        // Une variable non développée (inconnue) ne vaut pas secret.
        let unresolved = cible("tcp", "x:1", &[(TAG, "u@b"), (PASSWORD_TAG, "{$NOPE}")]);
        assert!(matches!(super::spec(&unresolved), Err(ProbeError::Config(_))));
        let udp = cible("udp", "x:1", &[(TAG, "u@b"), (PASSWORD_TAG, "pw")]);
        assert!(matches!(super::spec(&udp), Err(ProbeError::Config(_))));
        let no_user = cible("tcp", "x:1", &[(TAG, "bastion"), (PASSWORD_TAG, "pw")]);
        assert!(matches!(super::spec(&no_user), Err(ProbeError::Config(_))));
    }

    #[test]
    fn a_destination_needs_a_port_and_tcp() {
        let tcp = cible("tcp", "db.internal:5432", &[]);
        assert_eq!(destination(&tcp).unwrap(), ("db.internal".to_string(), 5432));
        assert!(destination(&cible("tcp", "db.internal", &[])).is_err());
        assert_eq!(destination(&cible("ssh", "host", &[])).unwrap().1, 22);
        let source = cible("gameserver", "cs.lan", &[]);
        assert!(destination(&source).is_err(), "Source is UDP");
        let minecraft = cible("gameserver", "mc.lan", &[("protocol", "minecraft")]);
        assert_eq!(destination(&minecraft).unwrap().1, 25_565);
    }

    #[test]
    fn the_proxy_reads_connect_and_absolute_requests() {
        let connect = parse_proxy_head(b"CONNECT app.internal:8443 HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!(
            connect.unwrap(),
            Proxied { host: "app.internal".into(), port: 8443, forward_head: None }
        );
        let plain = parse_proxy_head(
            b"GET http://App.Internal/health?full=1 HTTP/1.1\r\nHost: App.Internal\r\n\r\n",
        )
        .unwrap();
        assert_eq!((plain.host.as_str(), plain.port), ("app.internal", 80));
        let head = String::from_utf8(plain.forward_head.unwrap()).unwrap();
        let expected = "GET /health?full=1 HTTP/1.1\r\nHost: App.Internal\r\n";
        assert!(head.starts_with(expected), "{head}");
        assert!(parse_proxy_head(b"GET /relative HTTP/1.1\r\n\r\n").is_err());
        assert!(parse_proxy_head(b"garbage").is_err());
    }

    #[test]
    fn the_local_port_is_replaced_by_the_destination_port() {
        let relabel = Relabel { local_port: "40123".into(), port: "5432".into() };
        let mut samples = vec![
            Sample::new("probe_success", 1.0, dumbmonit_proto::MetricKind::Gauge, 0)
                .with_label("port", "40123"),
        ];
        relabel.apply(&mut samples);
        assert_eq!(samples[0].labels["port"], "5432");
    }
}
