//! Sonde de serveur de jeu (`kind = "gameserver"`) : un serveur répond-il à la
//! requête de statut de son moteur, et combien de joueurs a-t-il ?
//!
//! Deux protocoles, écrits ici sans bibliothèque :
//!
//! * **Source** (`A2S_INFO`, UDP) : les jeux de Valve et tous ceux qui parlent la
//!   requête Steam — Counter-Strike, Team Fortress 2, Garry's Mod, Rust, ARK,
//!   Valheim, Palworld, 7 Days to Die… La requête `TSource Engine Query` reçoit
//!   soit la réponse `I`, soit un défi `A` (depuis 2020) qu'on renvoie tel quel.
//!   L'ancienne réponse GoldSource `m` est lue aussi.
//! * **Minecraft** (Server List Ping, TCP, Java 1.7 et suivants) : poignée de
//!   main en état « status », requête de statut (JSON), puis `ping`/`pong` pour
//!   la latence — exactement ce que fait le client dans la liste des serveurs.
//!
//! Un serveur muet, qui refuse ou qui répond hors protocole est une mesure à
//! zéro (`probe_success = 0`), pas une erreur : seules une option invalide ou
//! une adresse refusée par le garde-fou le sont.
//!
//! # Adresse et étiquettes
//!
//! Adresse : `hôte`, `hôte:port` ou `[ipv6]:port`.
//!
//! | Étiquette | Défaut | Rôle |
//! |---|---|---|
//! | `protocol` | `source` | `source` (A2S, UDP) ou `minecraft` (SLP, TCP). |
//! | `port` | 27015 / 25565 | Port de requête, si l'adresse n'en précise pas. |
//! | `allow_private_targets` | `false` | Autorise la boucle locale (voir `guard`). |
//! | `timeout_seconds` | `5` | Délai propre à la sonde (1 à 60). |
//!
//! # Métriques
//!
//! `probe_gameserver_players`, `probe_gameserver_max_players`,
//! `probe_gameserver_bots` (Source), `probe_gameserver_latency_seconds` (aller-retour
//! de la requête, ou du `ping` Minecraft) et `probe_gameserver_info` (étiquettes
//! `name`, `game`, `version`).

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dumbmonit_proto::{Collector, MetricKind, ProbeError, Sample, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tracing::debug;

use super::guard;
use super::outcome::{Failure, PREFIX, Report};
use super::tags;

/// Port de requête Source par défaut.
pub const SOURCE_PORT: u16 = 27015;
/// Port Minecraft par défaut.
pub const MINECRAFT_PORT: u16 = 25565;
/// Longueur maximale d'un texte recopié en étiquette (nom de serveur…).
const MAX_LABEL_CHARS: usize = 120;
/// Taille maximale d'un statut Minecraft (icône comprise, elle pèse vite 10 Kio).
const MAX_STATUS_BYTES: usize = 256 * 1024;
/// Version de protocole annoncée dans la poignée de main : -1 dit « je ne sais
/// pas », ce que tous les serveurs acceptent pour une requête de statut.
const ANY_PROTOCOL: i32 = -1;

const A2S_HEADER: [u8; 4] = [0xFF; 4];
const A2S_INFO: &[u8] = b"TSource Engine Query\0";

/// Protocole de requête.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Source,
    Minecraft,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Self::Source => SOURCE_PORT,
            Self::Minecraft => MINECRAFT_PORT,
        }
    }

    /// Lu dans l'étiquette `protocol` ; `source` par défaut.
    pub fn from_target(target: &Target) -> Result<Self, ProbeError> {
        match tags::tag(target, "protocol").map(str::to_ascii_lowercase).as_deref() {
            None | Some("source" | "a2s" | "steam") => Ok(Self::Source),
            Some("minecraft" | "slp") => Ok(Self::Minecraft),
            Some(other) => Err(ProbeError::Config(format!(
                "\"protocol\" must be \"source\" or \"minecraft\", got \"{other}\""
            ))),
        }
    }
}

#[derive(Debug, Clone)]
struct Options {
    protocol: Protocol,
    host: String,
    port: u16,
    timeout: Duration,
    allow_private: bool,
}

impl Options {
    fn from_target(target: &Target) -> Result<Self, ProbeError> {
        let protocol = Protocol::from_target(target)?;
        let (host, port) = tags::split_host_port(&target.address, protocol.default_port())?;
        let port = tags::parse_u32(target, "port", u32::from(port), 1..=65_535)? as u16;
        Ok(Self {
            protocol,
            host,
            port,
            timeout: tags::parse_timeout(target, "timeout_seconds")?,
            allow_private: guard::allowed(target)?,
        })
    }
}

/// Ce que le serveur dit de lui.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub name: String,
    pub game: String,
    pub version: String,
    pub players: u32,
    pub max_players: u32,
    pub bots: Option<u32>,
}

/// Collecteur de disponibilité des serveurs de jeu.
#[derive(Default)]
pub struct GameServerCollector;

impl GameServerCollector {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Collector for GameServerCollector {
    fn kind(&self) -> &'static str {
        "gameserver"
    }

    async fn probe(&self, target: &Target) -> Result<Vec<Sample>, ProbeError> {
        let options = Options::from_target(target)?;
        let protocol = match options.protocol {
            Protocol::Source => "source",
            Protocol::Minecraft => "minecraft",
        };
        let mut report = Report::new(self.kind())
            .label("port", options.port.to_string())
            .label("protocol", protocol);

        let started = Instant::now();
        let Some(address) = resolve(&mut report, &options).await? else {
            return Ok(report.finish());
        };
        let remaining = options.timeout.saturating_sub(started.elapsed());
        let outcome = match options.protocol {
            Protocol::Source => tokio::time::timeout(remaining, query_source(address)).await,
            Protocol::Minecraft => {
                let host = options.host.clone();
                tokio::time::timeout(remaining, query_minecraft(address, &host, options.port)).await
            }
        };
        match outcome {
            Err(_) => report.fail(Failure::Timeout, format!("{address}: no answer in time")),
            Ok(Err(Query::Connect(error))) => {
                report.fail(Failure::Connect, format!("{address}: {error}"));
            }
            Ok(Err(Query::Protocol(why))) => {
                report.fail(Failure::Protocol, format!("{address}: {why}"));
            }
            Ok(Ok((status, latency))) => record(&mut report, &status, latency),
        }

        if let Some(detail) = report.detail() {
            debug!(target_id = target.id, host = %options.host, detail, "sonde de jeu en échec");
        }
        Ok(report.finish())
    }
}

/// Résolution et garde-fou. `Ok(None)` : la résolution a échoué, c'est consigné.
async fn resolve(
    report: &mut Report,
    options: &Options,
) -> Result<Option<SocketAddr>, ProbeError> {
    let resolved = tokio::time::timeout(
        options.timeout,
        tokio::net::lookup_host((options.host.as_str(), options.port)),
    )
    .await;
    let addresses: Vec<SocketAddr> = match resolved {
        Err(_) => {
            report.fail(Failure::Timeout, "name resolution too slow");
            return Ok(None);
        }
        Ok(Err(error)) => {
            report.fail(Failure::Dns, format!("{}: {error}", options.host));
            return Ok(None);
        }
        Ok(Ok(addresses)) => addresses.collect(),
    };
    guard::vet(&options.host, &addresses, options.allow_private)?;
    let first = addresses.first().copied();
    if first.is_none() {
        report.fail(Failure::Dns, format!("{} resolves to no address", options.host));
    }
    Ok(first)
}

fn clip(text: &str) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(MAX_LABEL_CHARS).collect()
}

fn record(report: &mut Report, status: &Status, latency: Duration) {
    report.gauge("gameserver_players", f64::from(status.players));
    report.gauge("gameserver_max_players", f64::from(status.max_players));
    if let Some(bots) = status.bots {
        report.gauge("gameserver_bots", f64::from(bots));
    }
    report.gauge("gameserver_latency_seconds", latency.as_secs_f64());
    let info = Sample::new(
        format!("{PREFIX}gameserver_info"),
        1.0,
        MetricKind::Gauge,
        report.timestamp_ms(),
    )
    .with_label("name", clip(&status.name))
    .with_label("game", clip(&status.game))
    .with_label("version", clip(&status.version));
    report.push(info);
}

/// Pourquoi une requête n'a pas abouti.
#[derive(Debug)]
enum Query {
    Connect(std::io::Error),
    Protocol(String),
}

impl From<std::io::Error> for Query {
    fn from(error: std::io::Error) -> Self {
        Self::Connect(error)
    }
}

// ------------------------------------------------------------------ Source

/// La requête `A2S_INFO`, défi éventuel compris.
pub fn a2s_request(challenge: Option<[u8; 4]>) -> Vec<u8> {
    let mut packet = A2S_HEADER.to_vec();
    packet.extend_from_slice(A2S_INFO);
    if let Some(challenge) = challenge {
        packet.extend_from_slice(&challenge);
    }
    packet
}

/// Ce qu'une réponse Source demande de faire.
#[derive(Debug, PartialEq)]
pub enum A2sReply {
    Info(Status),
    Challenge([u8; 4]),
}

/// Lecteur d'octets d'une réponse A2S.
struct Bytes<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bytes<'_> {
    fn u8(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(byte)
    }

    fn cstr(&mut self) -> Option<String> {
        let rest = self.data.get(self.pos..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        self.pos += end + 1;
        Some(String::from_utf8_lossy(&rest[..end]).to_string())
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        (self.pos + count <= self.data.len()).then(|| self.pos += count)
    }
}

/// Analyse une réponse Source : `I` (moderne), `m` (GoldSource) ou défi `A`.
pub fn parse_a2s(data: &[u8]) -> Result<A2sReply, String> {
    if data.len() < 5 || data[..4] != A2S_HEADER {
        if data.len() >= 4 && data[..4] == [0xFE, 0xFF, 0xFF, 0xFF] {
            return Err("split answers are not supported for A2S_INFO".into());
        }
        return Err("not a Source query answer".into());
    }
    let mut bytes = Bytes { data, pos: 5 };
    let truncated = || "truncated A2S_INFO answer".to_string();
    match data[4] {
        b'A' => {
            let raw = data.get(5..9).ok_or_else(truncated)?;
            let challenge: [u8; 4] = raw.try_into().map_err(|_| truncated())?;
            Ok(A2sReply::Challenge(challenge))
        }
        b'I' => {
            bytes.u8().ok_or_else(truncated)?; // protocole
            let name = bytes.cstr().ok_or_else(truncated)?;
            let _map = bytes.cstr().ok_or_else(truncated)?;
            let folder = bytes.cstr().ok_or_else(truncated)?;
            let game = bytes.cstr().ok_or_else(truncated)?;
            bytes.skip(2).ok_or_else(truncated)?; // identifiant Steam du jeu
            let players = bytes.u8().ok_or_else(truncated)?;
            let max_players = bytes.u8().ok_or_else(truncated)?;
            let bots = bytes.u8().ok_or_else(truncated)?;
            // Type, plateforme, visibilité, VAC.
            bytes.skip(4).ok_or_else(truncated)?;
            let version = bytes.cstr().unwrap_or_default();
            Ok(A2sReply::Info(Status {
                name,
                game: if game.is_empty() { folder } else { game },
                version,
                players: u32::from(players),
                max_players: u32::from(max_players),
                bots: Some(u32::from(bots)),
            }))
        }
        b'm' => {
            let _address = bytes.cstr().ok_or_else(truncated)?;
            let name = bytes.cstr().ok_or_else(truncated)?;
            let _map = bytes.cstr().ok_or_else(truncated)?;
            let folder = bytes.cstr().ok_or_else(truncated)?;
            let game = bytes.cstr().ok_or_else(truncated)?;
            let players = bytes.u8().ok_or_else(truncated)?;
            let max_players = bytes.u8().ok_or_else(truncated)?;
            Ok(A2sReply::Info(Status {
                name,
                game: if game.is_empty() { folder } else { game },
                version: String::new(),
                players: u32::from(players),
                max_players: u32::from(max_players),
                bots: None,
            }))
        }
        other => Err(format!("unexpected A2S answer type 0x{other:02x}")),
    }
}

async fn query_source(address: SocketAddr) -> Result<(Status, Duration), Query> {
    let bind = if address.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let socket = UdpSocket::bind(bind).await?;
    socket.connect(address).await?;
    let mut buffer = vec![0u8; 1400];
    let mut challenge = None;
    // Une requête, éventuellement un défi, puis la vraie réponse.
    for _ in 0..3 {
        let sent = Instant::now();
        socket.send(&a2s_request(challenge)).await?;
        let read = socket.recv(&mut buffer).await?;
        let latency = sent.elapsed();
        match parse_a2s(&buffer[..read]).map_err(Query::Protocol)? {
            A2sReply::Info(status) => return Ok((status, latency)),
            A2sReply::Challenge(value) => challenge = Some(value),
        }
    }
    Err(Query::Protocol("the server keeps answering with a new challenge".into()))
}

// --------------------------------------------------------------- Minecraft

/// Un entier au format VarInt du protocole Minecraft.
pub fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut value = value as u32;
    loop {
        if value & !0x7F == 0 {
            out.push(value as u8);
            return;
        }
        out.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
}

/// Lit un VarInt au début de `data` : la valeur et le nombre d'octets lus.
pub fn read_varint(data: &[u8]) -> Option<(i32, usize)> {
    let mut value: u32 = 0;
    for (index, byte) in data.iter().take(5).enumerate() {
        value |= u32::from(byte & 0x7F) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value as i32, index + 1));
        }
    }
    None
}

/// Un paquet : longueur, identifiant, charge.
fn packet(id: i32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(payload.len() + 5);
    write_varint(&mut body, id);
    body.extend_from_slice(payload);
    let mut out = Vec::with_capacity(body.len() + 5);
    write_varint(&mut out, body.len() as i32);
    out.extend_from_slice(&body);
    out
}

/// La poignée de main (état suivant : statut) puis la requête de statut.
pub fn minecraft_hello(host: &str, port: u16) -> Vec<u8> {
    let mut handshake = Vec::new();
    write_varint(&mut handshake, ANY_PROTOCOL);
    let host = host.as_bytes();
    write_varint(&mut handshake, host.len() as i32);
    handshake.extend_from_slice(host);
    handshake.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut handshake, 1);
    let mut out = packet(0x00, &handshake);
    out.extend(packet(0x00, &[]));
    out
}

/// Le statut JSON d'un serveur Minecraft.
pub fn parse_minecraft_status(json: &str) -> Result<Status, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("status is not JSON: {error}"))?;
    let players = &value["players"];
    let count = |key: &str| players[key].as_u64().map(|n| n.min(u64::from(u32::MAX)) as u32);
    let online = count("online").ok_or("the status has no player count")?;
    let description = match &value["description"] {
        serde_json::Value::String(text) => text.clone(),
        object => flatten_chat(object),
    };
    Ok(Status {
        name: description,
        game: "Minecraft".into(),
        version: value["version"]["name"].as_str().unwrap_or_default().to_string(),
        players: online,
        max_players: count("max").unwrap_or_default(),
        bots: None,
    })
}

/// Le texte brut d'un composant de discussion (`text` et ses `extra`), codes
/// de mise en forme (`§x`) retirés.
fn flatten_chat(value: &serde_json::Value) -> String {
    let mut out = String::new();
    fn walk(value: &serde_json::Value, out: &mut String) {
        if let Some(text) = value["text"].as_str() {
            out.push_str(text);
        }
        if let Some(extra) = value["extra"].as_array() {
            for item in extra {
                match item {
                    serde_json::Value::String(text) => out.push_str(text),
                    other => walk(other, out),
                }
            }
        }
    }
    walk(value, &mut out);
    let mut clean = String::with_capacity(out.len());
    let mut chars = out.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            clean.push(c);
        }
    }
    clean
}

/// Lit un paquet entier : `(identifiant, charge)`.
async fn read_packet(stream: &mut TcpStream) -> Result<(i32, Vec<u8>), Query> {
    let mut header = Vec::with_capacity(5);
    let length = loop {
        let byte = stream.read_u8().await?;
        header.push(byte);
        if let Some((length, _)) = read_varint(&header) {
            break length;
        }
        if header.len() >= 5 {
            return Err(Query::Protocol("malformed packet length".into()));
        }
    };
    let length = usize::try_from(length).map_err(|_| Query::Protocol("negative length".into()))?;
    if length == 0 || length > MAX_STATUS_BYTES {
        return Err(Query::Protocol(format!("unexpected packet length {length}")));
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await?;
    let (id, used) = read_varint(&body).ok_or_else(|| Query::Protocol("malformed packet".into()))?;
    Ok((id, body[used..].to_vec()))
}

async fn query_minecraft(
    address: SocketAddr,
    host: &str,
    port: u16,
) -> Result<(Status, Duration), Query> {
    let mut stream = TcpStream::connect(address).await?;
    let sent = Instant::now();
    stream.write_all(&minecraft_hello(host, port)).await?;
    let (id, payload) = read_packet(&mut stream).await?;
    let status_latency = sent.elapsed();
    if id != 0x00 {
        return Err(Query::Protocol(format!("unexpected packet 0x{id:02x} instead of the status")));
    }
    let (length, used) =
        read_varint(&payload).ok_or_else(|| Query::Protocol("malformed status".into()))?;
    let text = usize::try_from(length)
        .ok()
        .and_then(|length| payload.get(used..used + length))
        .ok_or_else(|| Query::Protocol("truncated status".into()))?;
    let status = parse_minecraft_status(&String::from_utf8_lossy(text)).map_err(Query::Protocol)?;

    // Le ping : la latence que la liste des serveurs affiche. Un serveur qui ne
    // répond pas au ping a tout de même répondu au statut : on garde ce délai.
    let token: i64 = 0x0D0E_5EED;
    let pinged = Instant::now();
    let latency = match stream.write_all(&packet(0x01, &token.to_be_bytes())).await {
        Ok(()) => match read_packet(&mut stream).await {
            Ok((0x01, pong)) if pong == token.to_be_bytes() => pinged.elapsed(),
            _ => status_latency,
        },
        Err(_) => status_latency,
    };
    Ok((status, latency))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uptime::tags::test_support::cible;

    #[test]
    fn the_collector_announces_its_kind_and_reads_its_options() {
        assert_eq!(GameServerCollector::new().kind(), "gameserver");
        let source = Options::from_target(&cible("gameserver", "cs.lan", &[])).unwrap();
        assert_eq!((source.protocol, source.port), (Protocol::Source, SOURCE_PORT));
        let minecraft =
            Options::from_target(&cible("gameserver", "mc.lan", &[("protocol", "minecraft")]))
                .unwrap();
        assert_eq!(minecraft.port, MINECRAFT_PORT);
        let explicit =
            Options::from_target(&cible("gameserver", "mc.lan:25570", &[("protocol", "SLP")]))
                .unwrap();
        assert_eq!(explicit.port, 25570);
        let error = Options::from_target(&cible("gameserver", "x", &[("protocol", "quake")]));
        assert!(matches!(error, Err(ProbeError::Config(_))));
    }

    fn a2s_info() -> Vec<u8> {
        let mut data = A2S_HEADER.to_vec();
        data.push(b'I');
        data.push(17);
        for text in ["My server", "de_dust2", "cstrike", "Counter-Strike 2"] {
            data.extend_from_slice(text.as_bytes());
            data.push(0);
        }
        data.extend_from_slice(&730u16.to_le_bytes());
        data.extend_from_slice(&[12, 32, 2, b'd', b'l', 0, 1]);
        data.extend_from_slice(b"1.40.2.1\0");
        data
    }

    #[test]
    fn an_a2s_info_answer_and_a_challenge_are_read() {
        let reply = parse_a2s(&a2s_info()).unwrap();
        let A2sReply::Info(status) = reply else { panic!("{reply:?}") };
        assert_eq!(status.name, "My server");
        assert_eq!(status.game, "Counter-Strike 2");
        assert_eq!((status.players, status.max_players, status.bots), (12, 32, Some(2)));
        assert_eq!(status.version, "1.40.2.1");

        let challenge = [0xFF, 0xFF, 0xFF, 0xFF, b'A', 1, 2, 3, 4];
        assert_eq!(parse_a2s(&challenge).unwrap(), A2sReply::Challenge([1, 2, 3, 4]));
        let request = a2s_request(Some([1, 2, 3, 4]));
        assert_eq!(&request[request.len() - 4..], &[1, 2, 3, 4]);
        assert!(request.starts_with(&[0xFF, 0xFF, 0xFF, 0xFF, b'T']));

        assert!(parse_a2s(&a2s_info()[..20]).is_err(), "truncated");
        assert!(parse_a2s(b"garbage").is_err());
        assert!(parse_a2s(&[0xFE, 0xFF, 0xFF, 0xFF, 0]).is_err(), "split");
    }

    #[test]
    fn varints_round_trip() {
        for value in [0, 1, 127, 128, 255, 25565, 2_097_151, i32::MAX, -1] {
            let mut out = Vec::new();
            write_varint(&mut out, value);
            assert_eq!(read_varint(&out), Some((value, out.len())), "{value}");
        }
        assert_eq!(read_varint(&[0x80, 0x80]), None, "unfinished");
        let hello = minecraft_hello("mc.lan", 25565);
        assert_eq!(hello[1], 0x00, "handshake packet id");
        assert!(hello.ends_with(&[0x01, 0x00]), "then the status request");
    }

    #[test]
    fn a_minecraft_status_is_read_with_its_chat_description() {
        let json = r#"{"version":{"name":"1.21.4","protocol":769},
            "players":{"max":20,"online":3},
            "description":{"text":"§aHello ","extra":[{"text":"world"},"!"]}}"#;
        let status = parse_minecraft_status(json).unwrap();
        assert_eq!(status.name, "Hello world!");
        assert_eq!(status.version, "1.21.4");
        assert_eq!((status.players, status.max_players), (3, 20));
        assert!(parse_minecraft_status("{}").is_err());
        assert!(parse_minecraft_status("not json").is_err());
    }

    /// De bout en bout sur la boucle locale : un faux serveur Source qui pose
    /// d'abord un défi, puis répond.
    #[tokio::test]
    async fn a_source_server_behind_a_challenge_is_measured() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut buf = [0u8; 1400];
            let (_, peer) = server.recv_from(&mut buf).await.unwrap();
            server.send_to(&[0xFF, 0xFF, 0xFF, 0xFF, b'A', 9, 9, 9, 9], peer).await.unwrap();
            let (read, peer) = server.recv_from(&mut buf).await.unwrap();
            assert_eq!(&buf[read - 4..read], &[9, 9, 9, 9]);
            server.send_to(&a2s_info(), peer).await.unwrap();
        });
        let target = cible(
            "gameserver",
            &format!("127.0.0.1:{port}"),
            &[("allow_private_targets", "true"), ("timeout_seconds", "3")],
        );
        let samples = GameServerCollector::new().probe(&target).await.unwrap();
        let value = |name: &str| samples.iter().find(|s| s.metric == name).map(|s| s.value);
        assert_eq!(value("probe_success"), Some(1.0));
        assert_eq!(value("probe_gameserver_players"), Some(12.0));
        assert_eq!(value("probe_gameserver_max_players"), Some(32.0));
        let info = samples.iter().find(|s| s.metric == "probe_gameserver_info").unwrap();
        assert_eq!(info.labels.get("name").map(String::as_str), Some("My server"));
    }

    #[tokio::test]
    async fn a_silent_server_is_a_zero_not_an_error() {
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port();
        let target = cible(
            "gameserver",
            &format!("127.0.0.1:{port}"),
            &[("allow_private_targets", "true"), ("timeout_seconds", "1")],
        );
        let samples = GameServerCollector::new().probe(&target).await.unwrap();
        let success = samples.iter().find(|s| s.metric == "probe_success").unwrap();
        assert_eq!(success.value, 0.0);
        drop(silent);
    }
}
