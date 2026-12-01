//! Récepteur de traps SNMP v1, v2c et v3 (et des « inform » v2c, acquittés).
//!
//! Désactivé par défaut (`DUMBMONIT_TRAPS_ENABLED`). Port non privilégié (1162
//! par défaut : le port officiel, 162, exige des droits que le conteneur n'a
//! pas ; l'équipement émetteur peut viser 1162 ou un redirecteur). Chaque trap
//! devient une entrée de journal `service="trap"` : son nom (traps génériques
//! connues, sinon l'OID décrit par les profils SNMP embarqués), ses varbinds, et
//! la cible de l'émetteur quand l'adresse la désigne. Une règle « motif de
//! journal » sur `service:=trap` en fait une alerte.
//!
//! SNMPv3 (USM) : authentification obligatoire (SHA, SHA-224 à SHA-512),
//! chiffrement AES-128 facultatif, pour les utilisateurs déclarés côté serveur
//! (`trap_users.rs`, secrets chiffrés). Un message d'un utilisateur inconnu,
//! sans authentification, mal signé ou hors de la fenêtre de temps de son
//! moteur est compté comme refusé. Les « inform » v3 ne sont pas acceptés.
//!
//! Réglages : `DUMBMONIT_TRAPS_ENABLED`, `DUMBMONIT_TRAPS_PORT` (1162),
//! `DUMBMONIT_TRAPS_BIND`, `DUMBMONIT_TRAPS_COMMUNITIES` (liste séparée par des
//! virgules ; vide : toutes acceptées).

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};

use tokio::net::UdpSocket;

use super::attach;
use super::central::{self, Entry, central as hub, env_bind, env_flag, env_port};
use super::usm::{self, UsmUser};

pub const DEFAULT_PORT: u16 = 1162;
const MAX_DATAGRAM: usize = 65_535;
/// Longueur maximale du message d'une entrée.
const MAX_MESSAGE: usize = 2_048;
/// Varbinds décodés au plus par trap.
const MAX_VARBINDS: usize = 64;

const TAG_INTEGER: u8 = 0x02;
const TAG_OCTETS: u8 = 0x04;
const TAG_NULL: u8 = 0x05;
const TAG_OID: u8 = 0x06;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_IPADDRESS: u8 = 0x40;
const TAG_COUNTER32: u8 = 0x41;
const TAG_GAUGE32: u8 = 0x42;
const TAG_TIMETICKS: u8 = 0x43;
const TAG_OPAQUE: u8 = 0x44;
const TAG_COUNTER64: u8 = 0x46;
const PDU_TRAP_V1: u8 = 0xA4;
const PDU_INFORM: u8 = 0xA6;
const PDU_TRAP_V2: u8 = 0xA7;
const PDU_RESPONSE: u8 = 0xA2;

/// Un trap décodé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trap {
    /// `v1` ou `v2c`.
    pub version: &'static str,
    pub community: String,
    /// OID de la trap (v2c), ou de l'entreprise (v1).
    pub trap_oid: Vec<u64>,
    /// Nom lisible, quand il est connu.
    pub name: String,
    /// Adresse déclarée par l'agent (v1).
    pub agent_addr: Option<String>,
    pub varbinds: Vec<(String, String)>,
    /// Vrai pour un « inform », qui attend une réponse.
    pub inform: bool,
    /// Position de l'étiquette du PDU dans le datagramme (pour y répondre).
    pub pdu_offset: usize,
}

// --------------------------------------------------------------------------
// BER
// --------------------------------------------------------------------------

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, end: data.len() }
    }

    fn within(data: &'a [u8], start: usize, end: usize) -> Self {
        Self { data, pos: start, end }
    }

    fn done(&self) -> bool {
        self.pos >= self.end
    }

    /// Lit un TLV : `(étiquette, début du contenu, fin du contenu)`.
    fn tlv(&mut self) -> Option<(u8, usize, usize)> {
        if self.pos + 2 > self.end {
            return None;
        }
        let tag = self.data[self.pos];
        if tag & 0x1f == 0x1f {
            return None;
        }
        let first = self.data[self.pos + 1];
        let (length, header) = if first < 0x80 {
            (first as usize, 2)
        } else {
            let count = (first & 0x7f) as usize;
            if count == 0 || count > 4 || self.pos + 2 + count > self.end {
                return None;
            }
            let mut length = 0usize;
            for byte in &self.data[self.pos + 2..self.pos + 2 + count] {
                length = (length << 8) | *byte as usize;
            }
            (length, 2 + count)
        };
        let start = self.pos + header;
        let end = start.checked_add(length)?;
        if end > self.end {
            return None;
        }
        self.pos = end;
        Some((tag, start, end))
    }
}

fn integer(bytes: &[u8]) -> i64 {
    if bytes.is_empty() || bytes.len() > 8 {
        return 0;
    }
    let mut value: i64 = if bytes[0] & 0x80 != 0 { -1 } else { 0 };
    for byte in bytes {
        value = (value << 8) | *byte as i64;
    }
    value
}

fn unsigned(bytes: &[u8]) -> u64 {
    let mut value: u64 = 0;
    for byte in bytes.iter().skip_while(|b| **b == 0).take(8) {
        value = (value << 8) | *byte as u64;
    }
    value
}

/// Les arcs d'un OID encodé.
pub fn decode_oid(bytes: &[u8]) -> Option<Vec<u64>> {
    if bytes.is_empty() {
        return None;
    }
    let mut values: Vec<u64> = Vec::new();
    let mut current: u64 = 0;
    let mut open = false;
    for byte in bytes {
        current = current.checked_mul(128)?.checked_add((byte & 0x7f) as u64)?;
        if byte & 0x80 == 0 {
            values.push(current);
            current = 0;
            open = false;
        } else {
            open = true;
        }
    }
    if open {
        return None;
    }
    let first = values[0];
    let mut arcs = Vec::with_capacity(values.len() + 1);
    if first < 40 {
        arcs.extend([0, first]);
    } else if first < 80 {
        arcs.extend([1, first - 40]);
    } else {
        arcs.extend([2, first - 80]);
    }
    arcs.extend_from_slice(&values[1..]);
    Some(arcs)
}

pub fn dotted(arcs: &[u64]) -> String {
    arcs.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::from("0x");
    for byte in bytes.iter().take(64) {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn text_or_hex(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if text.chars().all(|c| !c.is_control() || c == '\n' || c == '\t') => {
            text.trim().chars().take(256).collect()
        }
        _ => hex(bytes),
    }
}

fn oid_name(arcs: &[u64]) -> String {
    let dotted = dotted(arcs);
    match well_known(arcs)
        .map(str::to_string)
        .or_else(|| dumbmonit_collectors::snmp::describe_oid(arcs))
    {
        Some(name) => format!("{name} ({dotted})"),
        None => dotted,
    }
}

fn value_text(tag: u8, bytes: &[u8]) -> String {
    match tag {
        TAG_INTEGER => integer(bytes).to_string(),
        TAG_OCTETS => text_or_hex(bytes),
        TAG_NULL => "null".to_string(),
        TAG_OID => decode_oid(bytes).map_or_else(|| hex(bytes), |arcs| oid_name(&arcs)),
        TAG_IPADDRESS if bytes.len() == 4 => {
            format!("{}.{}.{}.{}", bytes[0], bytes[1], bytes[2], bytes[3])
        }
        TAG_COUNTER32 | TAG_GAUGE32 | TAG_TIMETICKS | TAG_COUNTER64 => unsigned(bytes).to_string(),
        0x80 => "noSuchObject".to_string(),
        0x81 => "noSuchInstance".to_string(),
        0x82 => "endOfMibView".to_string(),
        TAG_OPAQUE => hex(bytes),
        _ => hex(bytes),
    }
}

/// Traps génériques (RFC 3418, SNMPv2-MIB).
fn well_known(arcs: &[u64]) -> Option<&'static str> {
    const BASE: [u64; 9] = [1, 3, 6, 1, 6, 3, 1, 1, 5];
    if arcs.len() == 10 && arcs[..9] == BASE {
        return match arcs[9] {
            1 => Some("coldStart"),
            2 => Some("warmStart"),
            3 => Some("linkDown"),
            4 => Some("linkUp"),
            5 => Some("authenticationFailure"),
            6 => Some("egpNeighborLoss"),
            _ => None,
        };
    }
    None
}

fn generic_v1(code: i64) -> &'static str {
    match code {
        0 => "coldStart",
        1 => "warmStart",
        2 => "linkDown",
        3 => "linkUp",
        4 => "authenticationFailure",
        5 => "egpNeighborLoss",
        _ => "enterpriseSpecific",
    }
}

/// Un varbind : son OID, sa valeur en texte, et la valeur elle-même quand c'est un OID.
type Varbind = (Vec<u64>, String, Option<Vec<u64>>);

fn read_varbinds(data: &[u8], start: usize, end: usize) -> Option<Vec<Varbind>> {
    let mut list = Reader::within(data, start, end);
    let mut out = Vec::new();
    while !list.done() && out.len() < MAX_VARBINDS {
        let (tag, s, e) = list.tlv()?;
        if tag != TAG_SEQUENCE {
            return None;
        }
        let mut pair = Reader::within(data, s, e);
        let (oid_tag, os, oe) = pair.tlv()?;
        if oid_tag != TAG_OID {
            return None;
        }
        let arcs = decode_oid(&data[os..oe])?;
        let (value_tag, vs, ve) = pair.tlv()?;
        let as_oid = if value_tag == TAG_OID { decode_oid(&data[vs..ve]) } else { None };
        out.push((arcs, value_text(value_tag, &data[vs..ve]), as_oid));
    }
    Some(out)
}

/// Décode un datagramme SNMP v1 ou v2c. `Err` dit pourquoi il est refusé.
pub fn decode(data: &[u8]) -> Result<Trap, &'static str> {
    let mut top = Reader::new(data);
    let (tag, start, end) = top.tlv().ok_or("not an SNMP message")?;
    if tag != TAG_SEQUENCE {
        return Err("not an SNMP message");
    }
    let mut message = Reader::within(data, start, end);
    let (t, s, e) = message.tlv().ok_or("truncated message")?;
    if t != TAG_INTEGER {
        return Err("not an SNMP message");
    }
    let version = integer(&data[s..e]);
    let version_name = match version {
        0 => "v1",
        1 => "v2c",
        3 => return Err("SNMPv3 traps are not supported"),
        _ => return Err("unknown SNMP version"),
    };
    let (t, s, e) = message.tlv().ok_or("truncated message")?;
    if t != TAG_OCTETS {
        return Err("no community");
    }
    let community = String::from_utf8_lossy(&data[s..e]).to_string();
    let pdu_offset = message.pos;
    let (pdu_tag, ps, pe) = message.tlv().ok_or("truncated PDU")?;
    let mut pdu = Reader::within(data, ps, pe);

    match (version, pdu_tag) {
        (0, PDU_TRAP_V1) => {
            let (t, s, e) = pdu.tlv().ok_or("truncated trap")?;
            if t != TAG_OID {
                return Err("malformed trap");
            }
            let enterprise = decode_oid(&data[s..e]).ok_or("malformed enterprise OID")?;
            let (t, s, e) = pdu.tlv().ok_or("truncated trap")?;
            let agent_addr = (t == TAG_IPADDRESS && e - s == 4)
                .then(|| format!("{}.{}.{}.{}", data[s], data[s + 1], data[s + 2], data[s + 3]));
            let (_, s, e) = pdu.tlv().ok_or("truncated trap")?;
            let generic = integer(&data[s..e]);
            let (_, s, e) = pdu.tlv().ok_or("truncated trap")?;
            let specific = integer(&data[s..e]);
            let _ticks = pdu.tlv().ok_or("truncated trap")?;
            let (t, s, e) = pdu.tlv().ok_or("truncated trap")?;
            if t != TAG_SEQUENCE {
                return Err("malformed trap");
            }
            let binds = read_varbinds(data, s, e).ok_or("malformed varbinds")?;
            let name = if generic == 6 {
                format!("enterpriseSpecific {}.{specific}", dotted(&enterprise))
            } else {
                generic_v1(generic).to_string()
            };
            Ok(Trap {
                version: version_name,
                community,
                trap_oid: enterprise,
                name,
                agent_addr,
                varbinds: binds.into_iter().map(|(oid, v, _)| (oid_name(&oid), v)).collect(),
                inform: false,
                pdu_offset,
            })
        }
        (1, PDU_TRAP_V2) | (1, PDU_INFORM) => {
            let (trap_oid, name, varbinds) = v2_trap(data, ps, pe)?;
            Ok(Trap {
                version: version_name,
                community,
                trap_oid,
                name,
                agent_addr: None,
                varbinds,
                inform: pdu_tag == PDU_INFORM,
                pdu_offset,
            })
        }
        _ => Err("not a trap"),
    }
}

/// Une trap au format v2 (SNMPv2-Trap-PDU, partagé par v2c et v3) : l'OID qui
/// la nomme, son nom lisible, et ses varbinds sans `sysUpTime.0` ni
/// `snmpTrapOID.0`. `ps..pe` est le contenu du PDU dans `data`.
fn v2_trap(
    data: &[u8],
    ps: usize,
    pe: usize,
) -> Result<(Vec<u64>, String, Vec<(String, String)>), &'static str> {
    let mut pdu = Reader::within(data, ps, pe);
    for _ in 0..3 {
        pdu.tlv().ok_or("truncated trap")?;
    }
    let (t, s, e) = pdu.tlv().ok_or("truncated trap")?;
    if t != TAG_SEQUENCE {
        return Err("malformed trap");
    }
    let binds = read_varbinds(data, s, e).ok_or("malformed varbinds")?;
    // snmpTrapOID.0 (1.3.6.1.6.3.1.1.4.1.0) nomme la trap.
    let trap_oid_name: [u64; 11] = [1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0];
    let mut trap_oid: Vec<u64> = Vec::new();
    let mut shown: Vec<(String, String)> = Vec::new();
    for (oid, value, as_oid) in binds {
        if oid == trap_oid_name {
            trap_oid = as_oid.unwrap_or_default();
            continue;
        }
        // sysUpTime.0 n'apporte rien au journal.
        if oid == [1, 3, 6, 1, 2, 1, 1, 3, 0] {
            continue;
        }
        shown.push((oid_name(&oid), value));
    }
    let name = if trap_oid.is_empty() { "trap".to_string() } else { oid_name(&trap_oid) };
    Ok((trap_oid, name, shown))
}

/// Version annoncée par un message SNMP, sans rien décoder d'autre.
pub fn version_of(data: &[u8]) -> Option<i64> {
    let mut top = Reader::new(data);
    let (tag, start, end) = top.tlv()?;
    if tag != TAG_SEQUENCE {
        return None;
    }
    let mut message = Reader::within(data, start, end);
    let (t, s, e) = message.tlv()?;
    (t == TAG_INTEGER).then(|| integer(&data[s..e]))
}

/// Horloge connue d'un moteur SNMPv3 émetteur, pour refuser un message rejoué
/// (RFC 3414, § 3.2, étape 7b : fenêtre de 150 secondes).
#[derive(Debug, Clone, Copy)]
pub struct EngineClock {
    boots: u32,
    time: u32,
    seen_at: std::time::Instant,
}

/// Fenêtre d'acceptation d'un message SNMPv3, en secondes (RFC 3414).
const TIME_WINDOW_SECS: u64 = 150;
/// Moteurs suivis au plus : au-delà, le suivi repart de zéro.
const MAX_ENGINES: usize = 10_000;

/// Horloges des moteurs émetteurs, tenues par la boucle de réception.
#[derive(Debug, Default)]
pub struct EngineClocks(HashMap<Vec<u8>, EngineClock>);

impl EngineClocks {
    /// Le message est-il dans la fenêtre de son moteur ? Le premier message
    /// d'un moteur fixe son horloge ; un redémarrage (`boots` plus grand) la
    /// remet à l'heure ; un message d'avant le dernier redémarrage, ou trop
    /// vieux, est refusé.
    pub fn timely(&mut self, engine: &[u8], boots: u32, time: u32) -> bool {
        if boots == i32::MAX as u32 {
            return false;
        }
        let now = std::time::Instant::now();
        let fresh = EngineClock { boots, time, seen_at: now };
        let Some(known) = self.0.get(engine).copied() else {
            if self.0.len() >= MAX_ENGINES {
                self.0.clear();
            }
            self.0.insert(engine.to_vec(), fresh);
            return true;
        };
        if boots > known.boots {
            self.0.insert(engine.to_vec(), fresh);
            return true;
        }
        if boots < known.boots {
            return false;
        }
        let elapsed = now.duration_since(known.seen_at).as_secs();
        let expected = u64::from(known.time) + elapsed;
        if u64::from(time) + TIME_WINDOW_SECS < expected {
            return false;
        }
        if time > known.time {
            self.0.insert(engine.to_vec(), fresh);
        }
        true
    }
}

/// Décode une trap SNMPv3 (USM) : authentification obligatoire (SHA, SHA-2),
/// chiffrement AES-128 facultatif. `Err` dit pourquoi le message est refusé.
///
/// Pour une trap, c'est l'émetteur qui fait autorité (RFC 3414) : les clés
/// sont localisées sur son `msgAuthoritativeEngineID`, sans découverte. Les
/// « inform » v3, qui demanderaient au récepteur de faire autorité, sont
/// refusés.
pub fn decode_v3(
    data: &[u8],
    users: &[UsmUser],
    clocks: &mut EngineClocks,
) -> Result<Trap, &'static str> {
    let mut top = Reader::new(data);
    let (tag, start, end) = top.tlv().ok_or("not an SNMP message")?;
    if tag != TAG_SEQUENCE {
        return Err("not an SNMP message");
    }
    let mut message = Reader::within(data, start, end);
    let (t, s, e) = message.tlv().ok_or("truncated message")?;
    if t != TAG_INTEGER || integer(&data[s..e]) != 3 {
        return Err("not an SNMPv3 message");
    }
    // msgGlobalData : identifiant, taille, drapeaux, modèle de sécurité.
    let (t, gs, ge) = message.tlv().ok_or("truncated message")?;
    if t != TAG_SEQUENCE {
        return Err("malformed SNMPv3 header");
    }
    let mut global = Reader::within(data, gs, ge);
    global.tlv().ok_or("malformed SNMPv3 header")?;
    global.tlv().ok_or("malformed SNMPv3 header")?;
    let (t, fs, fe) = global.tlv().ok_or("malformed SNMPv3 header")?;
    if t != TAG_OCTETS || fe != fs + 1 {
        return Err("malformed SNMPv3 flags");
    }
    let flags = data[fs];
    let (t, ms, me) = global.tlv().ok_or("malformed SNMPv3 header")?;
    if t != TAG_INTEGER || integer(&data[ms..me]) != 3 {
        return Err("only the user-based security model (USM) is supported");
    }
    // msgSecurityParameters : une séquence USM dans une chaîne d'octets.
    let (t, ss, se) = message.tlv().ok_or("truncated message")?;
    if t != TAG_OCTETS {
        return Err("malformed USM parameters");
    }
    let mut wrapper = Reader::within(data, ss, se);
    let (t, us, ue) = wrapper.tlv().ok_or("malformed USM parameters")?;
    if t != TAG_SEQUENCE {
        return Err("malformed USM parameters");
    }
    let mut params = Reader::within(data, us, ue);
    let mut octets = |what: &'static str| match params.tlv() {
        Some((TAG_OCTETS, s, e)) => Ok((s, e)),
        _ => Err(what),
    };
    let (es, ee) = octets("malformed engine ID")?;
    let boots = match params.tlv() {
        Some((TAG_INTEGER, s, e)) => integer(&data[s..e]),
        _ => return Err("malformed engine boots"),
    };
    let time = match params.tlv() {
        Some((TAG_INTEGER, s, e)) => integer(&data[s..e]),
        _ => return Err("malformed engine time"),
    };
    let mut octets = |what: &'static str| match params.tlv() {
        Some((TAG_OCTETS, s, e)) => Ok((s, e)),
        _ => Err(what),
    };
    let (ns, ne) = octets("malformed user name")?;
    let (auth_start, auth_end) = octets("malformed authentication parameters")?;
    let (vs, ve) = octets("malformed privacy parameters")?;

    if flags & 0x01 == 0 {
        return Err("SNMPv3 traps without authentication are not accepted");
    }
    let private = flags & 0x02 != 0;
    let engine = &data[es..ee];
    if engine.is_empty() {
        return Err("SNMPv3 message without engine ID");
    }
    let name = String::from_utf8_lossy(&data[ns..ne]).to_string();
    let user = users.iter().find(|user| user.name == name).ok_or("unknown SNMPv3 user")?;
    let (Ok(boots), Ok(time)) = (u32::try_from(boots), u32::try_from(time)) else {
        return Err("malformed engine clock");
    };
    if !usm::verify(user, engine, data, auth_start, auth_end) {
        return Err("SNMPv3 authentication failed");
    }
    if !clocks.timely(engine, boots, time) {
        return Err("SNMPv3 message outside the time window");
    }

    let (t, ds, de) = message.tlv().ok_or("truncated message")?;
    let scoped = if private {
        if t != TAG_OCTETS {
            return Err("malformed encrypted PDU");
        }
        usm::decrypt(user, engine, boots, time, &data[vs..ve], &data[ds..de])
            .ok_or("SNMPv3 privacy failed: AES-128 expected for this user")?
    } else {
        if t != TAG_SEQUENCE {
            return Err("malformed scoped PDU");
        }
        data[ds..de].to_vec()
    };
    // ScopedPDU : contexte (moteur, nom), puis le PDU. Déchiffré, c'est une
    // séquence complète ; en clair, on a déjà son contenu.
    let content = if private {
        let mut outer = Reader::new(&scoped);
        match outer.tlv() {
            Some((TAG_SEQUENCE, s, e)) => (s, e),
            _ => return Err("SNMPv3 privacy failed: wrong key or protocol"),
        }
    } else {
        (0, scoped.len())
    };
    let mut scope = Reader::within(&scoped, content.0, content.1);
    scope.tlv().ok_or("malformed scoped PDU")?;
    scope.tlv().ok_or("malformed scoped PDU")?;
    let (pdu_tag, ps, pe) = scope.tlv().ok_or("truncated PDU")?;
    match pdu_tag {
        PDU_TRAP_V2 => {
            let (trap_oid, name, varbinds) = v2_trap(&scoped, ps, pe)?;
            Ok(Trap {
                version: "v3",
                community: user.name.clone(),
                trap_oid,
                name,
                agent_addr: None,
                varbinds,
                inform: false,
                pdu_offset: 0,
            })
        }
        PDU_INFORM => Err("SNMPv3 informs are not supported: send traps"),
        _ => Err("not a trap"),
    }
}

/// La réponse à un « inform » : le même message, avec un PDU `Response`.
pub fn inform_response(data: &[u8], trap: &Trap) -> Option<Vec<u8>> {
    if !trap.inform || trap.pdu_offset >= data.len() {
        return None;
    }
    let mut reply = data.to_vec();
    reply[trap.pdu_offset] = PDU_RESPONSE;
    Some(reply)
}

/// Niveau d'une trap, d'après son nom.
fn level_of(trap: &Trap) -> &'static str {
    if trap.name.starts_with("linkDown") || trap.name.starts_with("authenticationFailure") {
        "warn"
    } else {
        "info"
    }
}

/// L'entrée de journal d'une trap reçue de `peer`.
pub fn entry(trap: &Trap, peer: IpAddr, now_ms: i64) -> (Entry, bool) {
    let origin_ip = trap
        .agent_addr
        .as_deref()
        .and_then(|addr| addr.parse::<IpAddr>().ok())
        .filter(|ip| !ip.is_unspecified());
    let found = attach::resolver()
        .lookup(peer, None)
        .or_else(|| origin_ip.and_then(|ip| attach::resolver().lookup(ip, None)));
    let mut message = trap.name.clone();
    for (name, value) in &trap.varbinds {
        message.push(' ');
        message.push_str(name);
        message.push('=');
        message.push_str(value);
        if message.len() >= MAX_MESSAGE {
            break;
        }
    }
    let mut end = message.len().min(MAX_MESSAGE);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message.truncate(end);
    let mut extra = BTreeMap::new();
    extra.insert("snmp_version".to_string(), trap.version.to_string());
    extra.insert("peer".to_string(), peer.to_canonical().to_string());
    if !trap.trap_oid.is_empty() {
        extra.insert("trap_oid".to_string(), dotted(&trap.trap_oid));
    }
    let attached = found.is_some();
    (
        Entry {
            ts_ms: now_ms,
            service: "trap",
            level: central::normalise_level(level_of(trap)),
            host: origin_ip.unwrap_or(peer).to_canonical().to_string(),
            origin: format!("trap:{}", peer.to_canonical()),
            message,
            target: found,
            extra,
        },
        attached,
    )
}

fn communities() -> Vec<String> {
    std::env::var("DUMBMONIT_TRAPS_COMMUNITIES")
        .unwrap_or_default()
        .split(',')
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

/// Lance le récepteur si l'environnement le demande.
pub fn spawn() {
    if !env_flag("DUMBMONIT_TRAPS_ENABLED", false) {
        return;
    }
    let address = SocketAddr::new(
        env_bind("DUMBMONIT_TRAPS_BIND"),
        env_port("DUMBMONIT_TRAPS_PORT", DEFAULT_PORT),
    );
    let allowed = communities();
    let input = central::traps_input();
    tokio::spawn(async move {
        let socket = match UdpSocket::bind(address).await {
            Ok(socket) => socket,
            Err(error) => {
                tracing::warn!(%address, %error, "SNMP trap port unavailable");
                input.set_error(Some(format!("UDP {address}: {error}")));
                return;
            }
        };
        tracing::info!(%address, "SNMP trap receiver listening (v1, v2c, v3)");
        input.set_listening(vec![format!("udp/{}", address.port())]);
        let mut buffer = vec![0u8; MAX_DATAGRAM];
        let mut clocks = EngineClocks::default();
        loop {
            let (length, from) = match socket.recv_from(&mut buffer).await {
                Ok(received) => received,
                Err(error) => {
                    tracing::debug!(%error, "trap receive failed");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            };
            let datagram = &buffer[..length];
            // SNMPv3 : l'utilisateur USM tient lieu de communauté, la liste
            // `DUMBMONIT_TRAPS_COMMUNITIES` ne s'y applique pas.
            let v3 = version_of(datagram) == Some(3);
            let decoded = if v3 {
                decode_v3(datagram, &usm::users(), &mut clocks)
            } else {
                decode(datagram)
            };
            let trap = match decoded {
                Ok(trap) => trap,
                Err(why) => {
                    tracing::debug!(%from, why, "SNMP datagram refused");
                    input.note_rejected();
                    continue;
                }
            };
            if !v3 && !allowed.is_empty() && !allowed.contains(&trap.community) {
                input.note_rejected();
                continue;
            }
            input.note_received();
            let (entry, attached) = entry(&trap, from.ip(), chrono::Utc::now().timestamp_millis());
            if !attached {
                input.note_unmatched();
            }
            hub().push(entry);
            if let Some(reply) = inform_response(datagram, &trap) {
                let _ = socket.send_to(&reply, from).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TLV court (longueur < 128).
    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag, content.len() as u8];
        out.extend_from_slice(content);
        out
    }

    fn oid(arcs: &[u64]) -> Vec<u8> {
        let mut bytes = vec![(arcs[0] * 40 + arcs[1]) as u8];
        for arc in &arcs[2..] {
            let mut chunk = vec![(*arc & 0x7f) as u8];
            let mut rest = *arc >> 7;
            while rest > 0 {
                chunk.push(((rest & 0x7f) as u8) | 0x80);
                rest >>= 7;
            }
            chunk.reverse();
            bytes.extend(chunk);
        }
        tlv(TAG_OID, &bytes)
    }

    fn v2c_link_down(version: u8, pdu: u8) -> Vec<u8> {
        let uptime =
            [oid(&[1, 3, 6, 1, 2, 1, 1, 3, 0]), tlv(TAG_TIMETICKS, &[0x01, 0x00])].concat();
        let trap = [oid(&[1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0]), oid(&[1, 3, 6, 1, 6, 3, 1, 1, 5, 3])]
            .concat();
        let if_index = [oid(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 1, 2]), tlv(TAG_INTEGER, &[2])].concat();
        let binds = [tlv(0x30, &uptime), tlv(0x30, &trap), tlv(0x30, &if_index)].concat();
        let body = [
            tlv(TAG_INTEGER, &[1]),
            tlv(TAG_INTEGER, &[0]),
            tlv(TAG_INTEGER, &[0]),
            tlv(0x30, &binds),
        ]
        .concat();
        let message =
            [tlv(TAG_INTEGER, &[version]), tlv(TAG_OCTETS, b"public"), tlv(pdu, &body)].concat();
        tlv(0x30, &message)
    }

    #[test]
    fn a_v2c_link_down_trap_is_named_and_its_varbinds_kept() {
        let data = v2c_link_down(1, PDU_TRAP_V2);
        let trap = decode(&data).unwrap();
        assert_eq!(trap.version, "v2c");
        assert_eq!(trap.community, "public");
        assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
        assert_eq!(dotted(&trap.trap_oid), "1.3.6.1.6.3.1.1.5.3");
        assert_eq!(trap.varbinds.len(), 1, "sysUpTime and snmpTrapOID are not repeated");
        assert!(trap.varbinds[0].1 == "2");
        assert!(!trap.inform);
        assert_eq!(level_of(&trap), "warn");
    }

    #[test]
    fn an_inform_is_answered_with_a_response_pdu() {
        let data = v2c_link_down(1, PDU_INFORM);
        let trap = decode(&data).unwrap();
        assert!(trap.inform);
        let reply = inform_response(&data, &trap).unwrap();
        assert_eq!(reply.len(), data.len());
        assert_eq!(reply[trap.pdu_offset], PDU_RESPONSE);
        assert_eq!(&reply[..trap.pdu_offset], &data[..trap.pdu_offset]);
        let plain = decode(&v2c_link_down(1, PDU_TRAP_V2)).unwrap();
        assert!(inform_response(&data, &plain).is_none());
    }

    #[test]
    fn a_v1_trap_is_decoded() {
        let enterprise = oid(&[1, 3, 6, 1, 4, 1, 8072, 3, 2, 10]);
        let binds = tlv(
            0x30,
            &tlv(0x30, &[oid(&[1, 3, 6, 1, 2, 1, 1, 5, 0]), tlv(TAG_OCTETS, b"core-sw")].concat()),
        );
        let body = [
            enterprise,
            tlv(TAG_IPADDRESS, &[10, 0, 0, 9]),
            tlv(TAG_INTEGER, &[6]),
            tlv(TAG_INTEGER, &[17]),
            tlv(TAG_TIMETICKS, &[5]),
            binds,
        ]
        .concat();
        let message =
            [tlv(TAG_INTEGER, &[0]), tlv(TAG_OCTETS, b"lab"), tlv(PDU_TRAP_V1, &body)].concat();
        let trap = decode(&tlv(0x30, &message)).unwrap();
        assert_eq!(trap.version, "v1");
        assert_eq!(trap.agent_addr.as_deref(), Some("10.0.0.9"));
        assert!(trap.name.contains("1.3.6.1.4.1.8072.3.2.10.17"), "{}", trap.name);
        assert_eq!(trap.varbinds[0].1, "core-sw");
    }

    #[test]
    fn v3_and_garbage_are_refused_without_panicking() {
        let v3 = tlv(0x30, &[tlv(TAG_INTEGER, &[3]), tlv(0x30, &[])].concat());
        assert_eq!(decode(&v3).unwrap_err(), "SNMPv3 traps are not supported");
        assert_eq!(version_of(&v3), Some(3));
        assert!(decode_v3(&v3, &[], &mut EngineClocks::default()).is_err());
        assert!(decode(&[]).is_err());
        assert!(decode(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]).is_err());
        let good = v2c_link_down(1, PDU_TRAP_V2);
        for cut in 0..good.len() {
            let _ = decode(&good[..cut]);
        }
    }

    /// TLV de toute longueur (forme longue au-delà de 127 octets).
    fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        match content.len() {
            len @ 0..=127 => out.push(len as u8),
            len @ 128..=255 => out.extend([0x81, len as u8]),
            len => out.extend([0x82, (len >> 8) as u8, len as u8]),
        }
        out.extend_from_slice(content);
        out
    }

    /// Une trap SNMPv3 linkDown de l'utilisateur `alice` (HMAC-SHA-256), en
    /// clair ou chiffrée en AES-128-CFB, telle que l'enverrait un équipement.
    fn v3_link_down(private: bool, boots: u32, time: u32) -> Vec<u8> {
        use aes::cipher::{BlockCipherEncrypt, KeyInit as _};
        use hmac::{Hmac, KeyInit, Mac};

        let protocol = usm::AuthProtocol::Sha256;
        let engine = b"\x80\x00\x1f\x88\x80switch-01";
        let trap = [oid(&[1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0]), oid(&[1, 3, 6, 1, 6, 3, 1, 1, 5, 3])]
            .concat();
        let if_index = [oid(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 1, 2]), tlv(TAG_INTEGER, &[7])].concat();
        let binds = der(0x30, &[der(0x30, &trap), der(0x30, &if_index)].concat());
        let fields =
            [tlv(TAG_INTEGER, &[9]), tlv(TAG_INTEGER, &[0]), tlv(TAG_INTEGER, &[0]), binds];
        let pdu = der(PDU_TRAP_V2, &fields.concat());
        let scoped = der(0x30, &[der(TAG_OCTETS, engine), der(TAG_OCTETS, b""), pdu].concat());
        let salt = [9u8, 8, 7, 6, 5, 4, 3, 2];
        let data = if private {
            let master = usm::password_to_key(protocol, b"privacy-pass");
            let key = usm::localize(protocol, &master, engine);
            let cipher = aes::Aes128::new_from_slice(&key[..16]).unwrap();
            let mut feedback = [0u8; 16];
            feedback[..4].copy_from_slice(&boots.to_be_bytes());
            feedback[4..8].copy_from_slice(&time.to_be_bytes());
            feedback[8..].copy_from_slice(&salt);
            let mut encrypted = Vec::new();
            for chunk in scoped.chunks(16) {
                let mut stream = aes::Block::from(feedback);
                cipher.encrypt_block(&mut stream);
                let block: Vec<u8> = chunk.iter().zip(stream.iter()).map(|(b, k)| b ^ k).collect();
                if block.len() == 16 {
                    feedback.copy_from_slice(&block);
                }
                encrypted.extend(block);
            }
            der(TAG_OCTETS, &encrypted)
        } else {
            scoped
        };
        let flags = if private { 0x03 } else { 0x01 };
        let header = [
            tlv(TAG_INTEGER, &[1]),
            tlv(TAG_INTEGER, &[0x05, 0xdc]),
            tlv(TAG_OCTETS, &[flags]),
            tlv(TAG_INTEGER, &[3]),
        ];
        let global = der(0x30, &header.concat());
        let marker = [0xaau8; 24];
        let salt_param: &[u8] = if private { &salt } else { &[] };
        let fields = [
            der(TAG_OCTETS, engine),
            der(TAG_INTEGER, &boots.to_be_bytes()),
            der(TAG_INTEGER, &time.to_be_bytes()),
            der(TAG_OCTETS, b"alice"),
            der(TAG_OCTETS, &marker),
            der(TAG_OCTETS, salt_param),
        ];
        let params = der(0x30, &fields.concat());
        let mut message =
            der(0x30, &[tlv(TAG_INTEGER, &[3]), global, der(TAG_OCTETS, &params), data].concat());
        let at = message.windows(24).position(|w| w == marker).unwrap();
        message[at..at + 24].fill(0);
        let master = usm::password_to_key(protocol, b"authentication");
        let key = usm::localize(protocol, &master, engine);
        let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).unwrap();
        mac.update(&message);
        let signature = mac.finalize().into_bytes();
        message[at..at + 24].copy_from_slice(&signature[..24]);
        message
    }

    fn alice(privacy: bool) -> Vec<usm::UsmUser> {
        let password = privacy.then_some("privacy-pass");
        vec![usm::UsmUser::new("alice", usm::AuthProtocol::Sha256, "authentication", password)]
    }

    #[test]
    fn an_authenticated_v3_trap_is_decoded() {
        let data = v3_link_down(false, 3, 1000);
        assert_eq!(version_of(&data), Some(3));
        let trap = decode_v3(&data, &alice(false), &mut EngineClocks::default()).unwrap();
        assert_eq!(trap.version, "v3");
        assert_eq!(trap.community, "alice");
        assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
        assert_eq!(trap.varbinds.len(), 1);
        assert_eq!(trap.varbinds[0].1, "7");
    }

    #[test]
    fn an_encrypted_v3_trap_is_decrypted() {
        let data = v3_link_down(true, 3, 1000);
        let trap = decode_v3(&data, &alice(true), &mut EngineClocks::default()).unwrap();
        assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
        // Sans le mot de passe de chiffrement, le message est refusé.
        let refused = decode_v3(&data, &alice(false), &mut EngineClocks::default());
        assert!(refused.is_err());
    }

    #[test]
    fn a_forged_unknown_or_replayed_v3_trap_is_refused() {
        let mut data = v3_link_down(false, 3, 1000);
        let mut clocks = EngineClocks::default();
        assert_eq!(decode_v3(&data, &[], &mut clocks).unwrap_err(), "unknown SNMPv3 user");
        let wrong = vec![usm::UsmUser::new("alice", usm::AuthProtocol::Sha256, "other-pass", None)];
        let error = decode_v3(&data, &wrong, &mut clocks).unwrap_err();
        assert_eq!(error, "SNMPv3 authentication failed");
        let last = data.len() - 1;
        data[last] ^= 1;
        assert!(decode_v3(&data, &alice(false), &mut clocks).is_err(), "tampered");

        // Fenêtre de temps : une trap fraîche, puis une trap vieille de dix minutes.
        let mut clocks = EngineClocks::default();
        assert!(decode_v3(&v3_link_down(false, 3, 1000), &alice(false), &mut clocks).is_ok());
        let old = v3_link_down(false, 3, 400);
        let error = decode_v3(&old, &alice(false), &mut clocks).unwrap_err();
        assert_eq!(error, "SNMPv3 message outside the time window");
        let before_reboot = v3_link_down(false, 2, 5000);
        assert!(decode_v3(&before_reboot, &alice(false), &mut clocks).is_err());
        let after_reboot = v3_link_down(false, 4, 10);
        assert!(decode_v3(&after_reboot, &alice(false), &mut clocks).is_ok());
    }

    #[test]
    fn oids_and_integers_decode() {
        assert_eq!(decode_oid(&[0x2b, 6, 1]).unwrap(), vec![1, 3, 6, 1]);
        assert_eq!(decode_oid(&[0x2b, 0x86, 0x48]).unwrap(), vec![1, 3, 840]);
        assert!(decode_oid(&[0x2b, 0x86]).is_none());
        assert_eq!(integer(&[0xff]), -1);
        assert_eq!(integer(&[0x01, 0x00]), 256);
        assert_eq!(unsigned(&[0x00, 0xff, 0xff]), 65_535);
    }

    #[test]
    fn the_entry_names_the_trap_and_carries_the_sender() {
        let trap = decode(&v2c_link_down(1, PDU_TRAP_V2)).unwrap();
        let (entry, attached) = entry(&trap, "10.0.0.7".parse().unwrap(), 9);
        assert!(!attached);
        assert_eq!(entry.service, "trap");
        assert_eq!(entry.level, "warn");
        assert_eq!(entry.host, "10.0.0.7");
        assert!(entry.message.starts_with("linkDown"));
        assert_eq!(entry.extra["trap_oid"], "1.3.6.1.6.3.1.1.5.3");
    }
}
