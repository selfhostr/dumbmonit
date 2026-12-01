//! Récepteur de traps SNMP v1, v2c et v3 (et des « inform » v2c et v3, acquittés).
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
//! chiffrement facultatif (AES-128, AES-192, AES-256 avec l'extension de clé
//! de Blumenthal ou de Reeder, DES), pour les utilisateurs déclarés côté
//! serveur (`trap_users.rs`, secrets chiffrés). Un message d'un utilisateur
//! inconnu, sans authentification, mal signé ou hors de la fenêtre de temps de
//! son moteur est compté comme refusé. Les « inform » v3 se localisent sur le
//! moteur du récepteur ([`usm::local_engine_id`]) : découverte, horloge et
//! réponse suivent la RFC 3414 (voir [`decode_v3`]).
//!
//! Réglages : `DUMBMONIT_TRAPS_ENABLED`, `DUMBMONIT_TRAPS_PORT` (1162),
//! `DUMBMONIT_TRAPS_BIND`, `DUMBMONIT_TRAPS_COMMUNITIES` (liste séparée par des
//! virgules ; vide : toutes acceptées).

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};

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
#[allow(clippy::type_complexity)]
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

/// Drapeaux SNMPv3 (`msgFlags`, RFC 3412).
const FLAG_AUTH: u8 = 0x01;
const FLAG_PRIV: u8 = 0x02;
const FLAG_REPORTABLE: u8 = 0x04;
/// `msgMaxSize` annoncé dans nos réponses : un datagramme UDP entier.
const REPLY_MAX_SIZE: i64 = 65_507;
const PDU_REPORT: u8 = 0xA8;
/// `usmStatsNotInTimeWindows.0` et `usmStatsUnknownEngineIDs.0` (RFC 3414).
const NOT_IN_TIME_WINDOWS: [u64; 11] = [1, 3, 6, 1, 6, 3, 15, 1, 1, 2, 0];
const UNKNOWN_ENGINE_IDS: [u64; 11] = [1, 3, 6, 1, 6, 3, 15, 1, 1, 4, 0];

/// Compteurs des rapports envoyés, la valeur que le rapport porte.
static NOT_IN_TIME_WINDOWS_COUNT: AtomicU32 = AtomicU32::new(0);
static UNKNOWN_ENGINE_IDS_COUNT: AtomicU32 = AtomicU32::new(0);

/// Ce qu'un message SNMPv3 accepté demande.
#[derive(Debug)]
pub enum V3Message {
    /// Une trap, ou un « inform », à journaliser ; `reply` : la réponse à
    /// renvoyer à l'émetteur (inform).
    Trap { trap: Trap, reply: Option<Vec<u8>> },
    /// Rien à journaliser, un rapport à renvoyer : la découverte du moteur
    /// local par l'émetteur d'un inform (`rejected` faux), ou son horloge à
    /// remettre à l'heure (`rejected` vrai : le message est refusé).
    Report { reply: Vec<u8>, why: &'static str, rejected: bool },
}

/// Décode un message SNMPv3 (USM) : trap ou inform, authentification
/// obligatoire (SHA, SHA-2), chiffrement facultatif (AES-128, -192, -256,
/// DES). `local` : l'identifiant du moteur du récepteur, pour les inform.
/// `Err` dit pourquoi le message est refusé.
///
/// Pour une trap, c'est l'émetteur qui fait autorité (RFC 3414) : les clés
/// sont localisées sur son `msgAuthoritativeEngineID`, sans découverte, et
/// son horloge est suivie par `clocks`. Pour un inform, c'est le récepteur :
/// l'émetteur découvre d'abord notre identifiant (message sans identifiant,
/// à qui l'on répond par un rapport `usmStatsUnknownEngineIDs`), localise ses
/// clés dessus et suit notre horloge ([`usm::local_time`]) ; un écart de plus
/// de 150 secondes reçoit un rapport `usmStatsNotInTimeWindows` signé qui la
/// lui redonne. L'inform accepté reçoit sa réponse, signée et chiffrée comme
/// lui.
pub fn decode_v3(
    data: &[u8],
    users: &[UsmUser],
    clocks: &mut EngineClocks,
    local: Option<&[u8]>,
) -> Result<V3Message, &'static str> {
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
    let msg_id = match global.tlv() {
        Some((TAG_INTEGER, s, e)) => integer(&data[s..e]),
        _ => return Err("malformed SNMPv3 header"),
    };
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
    let private = flags & FLAG_PRIV != 0;
    let engine = &data[es..ee];

    if engine.is_empty() {
        // Découverte (RFC 3414, § 4) : l'émetteur d'un inform demande
        // l'identifiant du moteur qui fait autorité, le nôtre. Seulement
        // quand des utilisateurs SNMPv3 sont déclarés : sans eux, le
        // récepteur ne répond rien à personne.
        let Some(local) = local.filter(|_| !users.is_empty()) else {
            return Err("SNMPv3 message without engine ID");
        };
        if flags & FLAG_REPORTABLE == 0 {
            return Err("SNMPv3 message without engine ID");
        }
        let request_id = match message.tlv() {
            Some((TAG_SEQUENCE, s, e)) if !private => request_id_of(data, s, e).unwrap_or(0),
            _ => 0,
        };
        let count = UNKNOWN_ENGINE_IDS_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let reply = Outgoing {
            msg_id,
            flags: 0,
            engine: local,
            boots: usm::LOCAL_BOOTS,
            time: usm::local_time(),
            user_name: &data[ns..ne],
            mac_len: 0,
            salt: &[],
            data: report_scoped(local, request_id, &UNKNOWN_ENGINE_IDS, count),
        }
        .encode()
        .0;
        return Ok(V3Message::Report { reply, why: "SNMPv3 engine discovery", rejected: false });
    }

    if flags & FLAG_AUTH == 0 {
        return Err("SNMPv3 traps without authentication are not accepted");
    }
    let name = String::from_utf8_lossy(&data[ns..ne]).to_string();
    let user = users.iter().find(|user| user.name == name).ok_or("unknown SNMPv3 user")?;
    let (Ok(boots), Ok(time)) = (u32::try_from(boots), u32::try_from(time)) else {
        return Err("malformed engine clock");
    };
    if !usm::verify(user, engine, data, auth_start, auth_end) {
        return Err("SNMPv3 authentication failed");
    }
    // Le récepteur fait-il autorité (inform) ? Sinon, c'est l'émetteur (trap).
    let ours = local.filter(|local| *local == engine);
    if let Some(local) = ours {
        // RFC 3414, § 3.2, étape 7a : notre horloge à nous.
        let now = usm::local_time();
        if boots != usm::LOCAL_BOOTS || u64::from(time.abs_diff(now)) > TIME_WINDOW_SECS {
            let count = NOT_IN_TIME_WINDOWS_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            let (mut reply, at) = Outgoing {
                msg_id,
                flags: FLAG_AUTH,
                engine: local,
                boots: usm::LOCAL_BOOTS,
                time: now,
                user_name: user.name.as_bytes(),
                mac_len: user.auth.mac_len(),
                salt: &[],
                data: report_scoped(local, 0, &NOT_IN_TIME_WINDOWS, count),
            }
            .encode();
            if !usm::sign(user, local, &mut reply, at, at + user.auth.mac_len()) {
                return Err("SNMPv3 message outside the time window");
            }
            return Ok(V3Message::Report {
                reply,
                why: "SNMPv3 message outside the time window",
                rejected: true,
            });
        }
    } else if !clocks.timely(engine, boots, time) {
        return Err("SNMPv3 message outside the time window");
    }

    let scoped_at = message.pos;
    let (t, ds, de) = message.tlv().ok_or("truncated message")?;
    // Le scopedPDU entier (une séquence), en clair.
    let scoped = if private {
        if t != TAG_OCTETS {
            return Err("malformed encrypted PDU");
        }
        let mut plain = usm::decrypt(user, engine, boots, time, &data[vs..ve], &data[ds..de])
            .ok_or("SNMPv3 privacy failed: this user has no privacy password")?;
        // Ce qui suit la séquence (bourrage de DES) est écarté.
        let parsed = Reader::new(&plain).tlv();
        match parsed {
            Some((TAG_SEQUENCE, _, e)) => plain.truncate(e),
            _ => return Err("SNMPv3 privacy failed: wrong key or protocol"),
        }
        plain
    } else {
        if t != TAG_SEQUENCE {
            return Err("malformed scoped PDU");
        }
        data[scoped_at..de].to_vec()
    };
    // ScopedPDU : contexte (moteur, nom), puis le PDU.
    let (_, cs, ce) = Reader::new(&scoped).tlv().ok_or("malformed scoped PDU")?;
    let mut scope = Reader::within(&scoped, cs, ce);
    scope.tlv().ok_or("malformed scoped PDU")?;
    scope.tlv().ok_or("malformed scoped PDU")?;
    let pdu_at = scope.pos;
    let (pdu_tag, ps, pe) = scope.tlv().ok_or("truncated PDU")?;
    let inform = match pdu_tag {
        PDU_TRAP_V2 => false,
        PDU_INFORM => true,
        _ => return Err("not a trap"),
    };
    let (trap_oid, trap_name, varbinds) = v2_trap(&scoped, ps, pe)?;
    let trap = Trap {
        version: "v3",
        community: user.name.clone(),
        trap_oid,
        name: trap_name,
        agent_addr: None,
        varbinds,
        inform,
        pdu_offset: 0,
    };
    if !inform {
        return Ok(V3Message::Trap { trap, reply: None });
    }
    // Un inform se localise sur le moteur du récepteur : un identifiant
    // étranger veut dire que l'émetteur ne nous a pas découverts.
    let Some(local) = ours else {
        return Err("SNMPv3 inform keyed on another engine ID: let the device discover ours");
    };
    // La réponse : le même scopedPDU (contexte, identifiant de requête,
    // varbinds), avec un PDU `Response` (RFC 3416, § 4.2.7).
    let mut answer = scoped;
    answer[pdu_at] = PDU_RESPONSE;
    let now = usm::local_time();
    let salt = if private { usm::next_salt(user, usm::LOCAL_BOOTS).to_vec() } else { Vec::new() };
    let payload = if private {
        let encrypted = usm::encrypt(user, local, usm::LOCAL_BOOTS, now, &salt, &answer)
            .ok_or("SNMPv3 privacy failed: this user has no privacy password")?;
        ber(TAG_OCTETS, &encrypted)
    } else {
        answer
    };
    let flags = if private { FLAG_AUTH | FLAG_PRIV } else { FLAG_AUTH };
    let (mut reply, at) = Outgoing {
        msg_id,
        flags,
        engine: local,
        boots: usm::LOCAL_BOOTS,
        time: now,
        user_name: user.name.as_bytes(),
        mac_len: user.auth.mac_len(),
        salt: &salt,
        data: payload,
    }
    .encode();
    if !usm::sign(user, local, &mut reply, at, at + user.auth.mac_len()) {
        return Err("SNMPv3 authentication failed");
    }
    Ok(V3Message::Trap { trap, reply: Some(reply) })
}

/// `request-id` du PDU d'un scopedPDU en clair (`start..end` : son contenu).
fn request_id_of(data: &[u8], start: usize, end: usize) -> Option<i64> {
    let mut scope = Reader::within(data, start, end);
    scope.tlv()?;
    scope.tlv()?;
    let (_, ps, pe) = scope.tlv()?;
    match Reader::within(data, ps, pe).tlv()? {
        (TAG_INTEGER, s, e) => Some(integer(&data[s..e])),
        _ => None,
    }
}

// --------------------------------------------------------------------------
// Encodage BER des messages émis (rapports, réponses aux inform)
// --------------------------------------------------------------------------

/// Longueur de l'en-tête (étiquette et longueur) d'un TLV de `len` octets.
fn header_len(len: usize) -> usize {
    match len {
        0..=127 => 2,
        128..=255 => 3,
        256..=65_535 => 4,
        _ => 5,
    }
}

fn ber(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(header_len(content.len()) + content.len());
    out.push(tag);
    match content.len() {
        len @ 0..=127 => out.push(len as u8),
        len @ 128..=255 => out.extend([0x81, len as u8]),
        len @ 256..=65_535 => out.extend([0x82, (len >> 8) as u8, len as u8]),
        len => out.extend([0x83, (len >> 16) as u8, (len >> 8) as u8, len as u8]),
    }
    out.extend_from_slice(content);
    out
}

/// Contenu d'un INTEGER : complément à deux, au plus court.
fn ber_int(value: i64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let mut start = 0;
    while start < 7
        && ((bytes[start] == 0x00 && bytes[start + 1] & 0x80 == 0)
            || (bytes[start] == 0xff && bytes[start + 1] & 0x80 != 0))
    {
        start += 1;
    }
    bytes[start..].to_vec()
}

/// Contenu d'un OBJECT IDENTIFIER.
fn encode_oid(arcs: &[u64]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut push = |value: u64| {
        let mut chunk = vec![(value & 0x7f) as u8];
        let mut rest = value >> 7;
        while rest > 0 {
            chunk.push(((rest & 0x7f) as u8) | 0x80);
            rest >>= 7;
        }
        chunk.reverse();
        out.extend(chunk);
    };
    match arcs {
        [first, second, rest @ ..] => {
            push(first * 40 + second);
            for arc in rest {
                push(*arc);
            }
        }
        [first] => push(first * 40),
        [] => {}
    }
    out
}

/// Le scopedPDU d'un rapport : notre contexte, un PDU `Report` d'un seul
/// varbind (le compteur USM en cause et sa valeur).
fn report_scoped(local: &[u8], request_id: i64, oid: &[u64], count: u32) -> Vec<u8> {
    let bind = [ber(TAG_OID, &encode_oid(oid)), ber(TAG_COUNTER32, &ber_int(i64::from(count)))];
    let binds = ber(TAG_SEQUENCE, &ber(TAG_SEQUENCE, &bind.concat()));
    let pdu = [
        ber(TAG_INTEGER, &ber_int(request_id)),
        ber(TAG_INTEGER, &[0]),
        ber(TAG_INTEGER, &[0]),
        binds,
    ];
    let pdu = ber(PDU_REPORT, &pdu.concat());
    ber(TAG_SEQUENCE, &[ber(TAG_OCTETS, local), ber(TAG_OCTETS, b""), pdu].concat())
}

/// Un message SNMPv3 à émettre, avant signature.
struct Outgoing<'a> {
    msg_id: i64,
    flags: u8,
    engine: &'a [u8],
    boots: u32,
    time: u32,
    user_name: &'a [u8],
    /// Longueur de la signature (zéros, remplis par [`usm::sign`]) ; 0 :
    /// message non authentifié.
    mac_len: usize,
    salt: &'a [u8],
    /// Le scopedPDU en clair (séquence), ou chiffré (chaîne d'octets).
    data: Vec<u8>,
}

impl Outgoing<'_> {
    /// Le message encodé, et la position de la signature à remplir.
    fn encode(self) -> (Vec<u8>, usize) {
        let version = ber(TAG_INTEGER, &[3]);
        let header = [
            ber(TAG_INTEGER, &ber_int(self.msg_id)),
            ber(TAG_INTEGER, &ber_int(REPLY_MAX_SIZE)),
            ber(TAG_OCTETS, &[self.flags]),
            ber(TAG_INTEGER, &[3]),
        ];
        let global = ber(TAG_SEQUENCE, &header.concat());
        let global_len = global.len();
        let before_auth = [
            ber(TAG_OCTETS, self.engine),
            ber(TAG_INTEGER, &ber_int(i64::from(self.boots))),
            ber(TAG_INTEGER, &ber_int(i64::from(self.time))),
            ber(TAG_OCTETS, self.user_name),
        ]
        .concat();
        let before_len = before_auth.len();
        let fields = [
            before_auth,
            ber(TAG_OCTETS, &vec![0u8; self.mac_len]),
            ber(TAG_OCTETS, self.salt),
        ]
        .concat();
        let params = ber(TAG_SEQUENCE, &fields);
        let body = [version, global, ber(TAG_OCTETS, &params), self.data].concat();
        // Position de la signature : en-tête du message, version, en-tête
        // global, puis l'enveloppe des paramètres, leur séquence, les champs
        // d'avant et l'en-tête de la signature elle-même.
        let at = header_len(body.len())
            + 3
            + global_len
            + header_len(params.len())
            + header_len(fields.len())
            + before_len
            + header_len(self.mac_len);
        (ber(TAG_SEQUENCE, &body), at)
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
                let local = usm::local_engine_id();
                decode_v3(datagram, &usm::users(), &mut clocks, local.as_deref().map(Vec::as_slice))
            } else {
                decode(datagram).map(|trap| {
                    let reply = inform_response(datagram, &trap);
                    V3Message::Trap { trap, reply }
                })
            };
            let (trap, reply) = match decoded {
                Ok(V3Message::Trap { trap, reply }) => (trap, reply),
                Ok(V3Message::Report { reply, why, rejected }) => {
                    // Découverte du moteur ou horloge à remettre à l'heure :
                    // rien à journaliser, un rapport à renvoyer.
                    tracing::debug!(%from, why, "SNMPv3 report sent");
                    if rejected {
                        input.note_rejected();
                    }
                    let _ = socket.send_to(&reply, from).await;
                    continue;
                }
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
            if let Some(reply) = reply {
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
        assert!(v3_trap(&v3, &[], &mut EngineClocks::default()).is_err());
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
        use aes::cipher::BlockCipherEncrypt;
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
        let password = privacy.then_some((usm::PrivProtocol::Aes128, "privacy-pass"));
        vec![usm::UsmUser::new("alice", usm::AuthProtocol::Sha256, "authentication", password)]
    }

    /// Une trap SNMPv3 reçue sans moteur local (pas d'inform possible).
    fn v3_trap(
        data: &[u8],
        users: &[usm::UsmUser],
        clocks: &mut EngineClocks,
    ) -> Result<Trap, &'static str> {
        match decode_v3(data, users, clocks, None)? {
            V3Message::Trap { trap, reply: None } => Ok(trap),
            other => panic!("a trap was expected: {other:?}"),
        }
    }

    #[test]
    fn an_authenticated_v3_trap_is_decoded() {
        let data = v3_link_down(false, 3, 1000);
        assert_eq!(version_of(&data), Some(3));
        let trap = v3_trap(&data, &alice(false), &mut EngineClocks::default()).unwrap();
        assert_eq!(trap.version, "v3");
        assert_eq!(trap.community, "alice");
        assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
        assert_eq!(trap.varbinds.len(), 1);
        assert_eq!(trap.varbinds[0].1, "7");
    }

    #[test]
    fn an_encrypted_v3_trap_is_decrypted() {
        let data = v3_link_down(true, 3, 1000);
        let trap = v3_trap(&data, &alice(true), &mut EngineClocks::default()).unwrap();
        assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
        // Sans le mot de passe de chiffrement, le message est refusé.
        let refused = v3_trap(&data, &alice(false), &mut EngineClocks::default());
        assert!(refused.is_err());
    }

    #[test]
    fn a_forged_unknown_or_replayed_v3_trap_is_refused() {
        let mut data = v3_link_down(false, 3, 1000);
        let mut clocks = EngineClocks::default();
        assert_eq!(v3_trap(&data, &[], &mut clocks).unwrap_err(), "unknown SNMPv3 user");
        let wrong = vec![usm::UsmUser::new("alice", usm::AuthProtocol::Sha256, "other-pass", None)];
        let error = v3_trap(&data, &wrong, &mut clocks).unwrap_err();
        assert_eq!(error, "SNMPv3 authentication failed");
        let last = data.len() - 1;
        data[last] ^= 1;
        assert!(v3_trap(&data, &alice(false), &mut clocks).is_err(), "tampered");

        // Fenêtre de temps : une trap fraîche, puis une trap vieille de dix minutes.
        let mut clocks = EngineClocks::default();
        assert!(v3_trap(&v3_link_down(false, 3, 1000), &alice(false), &mut clocks).is_ok());
        let old = v3_link_down(false, 3, 400);
        let error = v3_trap(&old, &alice(false), &mut clocks).unwrap_err();
        assert_eq!(error, "SNMPv3 message outside the time window");
        let before_reboot = v3_link_down(false, 2, 5000);
        assert!(v3_trap(&before_reboot, &alice(false), &mut clocks).is_err());
        let after_reboot = v3_link_down(false, 4, 10);
        assert!(v3_trap(&after_reboot, &alice(false), &mut clocks).is_ok());
    }

    /// Le scopedPDU (séquence entière) d'une trap ou d'un inform linkDown.
    fn link_down_scoped(context_engine: &[u8], pdu_tag: u8) -> Vec<u8> {
        let trap = [oid(&[1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0]), oid(&[1, 3, 6, 1, 6, 3, 1, 1, 5, 3])]
            .concat();
        let if_index = [oid(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 1, 2]), tlv(TAG_INTEGER, &[7])].concat();
        let binds = ber(0x30, &[ber(0x30, &trap), ber(0x30, &if_index)].concat());
        let fields =
            [tlv(TAG_INTEGER, &[9]), tlv(TAG_INTEGER, &[0]), tlv(TAG_INTEGER, &[0]), binds];
        let pdu = ber(pdu_tag, &fields.concat());
        ber(0x30, &[ber(TAG_OCTETS, context_engine), ber(TAG_OCTETS, b""), pdu].concat())
    }

    /// Un message SNMPv3 signé (et chiffré si `private`) par `user`, ses clés
    /// localisées sur `engine`, comme l'enverrait un équipement.
    fn signed(
        user: &usm::UsmUser,
        engine: &[u8],
        (boots, time): (u32, u32),
        pdu_tag: u8,
        private: bool,
    ) -> Vec<u8> {
        let scoped = link_down_scoped(engine, pdu_tag);
        let salt = if private { usm::next_salt(user, boots).to_vec() } else { Vec::new() };
        let data = if private {
            ber(TAG_OCTETS, &usm::encrypt(user, engine, boots, time, &salt, &scoped).unwrap())
        } else {
            scoped
        };
        let reportable = if pdu_tag == PDU_INFORM { FLAG_REPORTABLE } else { 0 };
        let privacy = if private { FLAG_PRIV } else { 0 };
        let flags = FLAG_AUTH | reportable | privacy;
        let (mut message, at) = Outgoing {
            msg_id: 4242,
            flags,
            engine,
            boots,
            time,
            user_name: user.name.as_bytes(),
            mac_len: user.auth.mac_len(),
            salt: &salt,
            data,
        }
        .encode();
        assert!(usm::sign(user, engine, &mut message, at, at + user.auth.mac_len()));
        message
    }

    /// Les champs d'un message SNMPv3 émis par le récepteur.
    struct Parsed {
        msg_id: i64,
        flags: u8,
        engine: Vec<u8>,
        boots: u32,
        time: u32,
        user: Vec<u8>,
        auth: (usize, usize),
        salt: Vec<u8>,
        data_tag: u8,
        data: Vec<u8>,
    }

    fn parse(message: &[u8]) -> Parsed {
        let (_, s, e) = Reader::new(message).tlv().unwrap();
        let mut body = Reader::within(message, s, e);
        let (_, vs, ve) = body.tlv().unwrap();
        assert_eq!(integer(&message[vs..ve]), 3);
        let (_, gs, ge) = body.tlv().unwrap();
        let mut global = Reader::within(message, gs, ge);
        let (_, is, ie) = global.tlv().unwrap();
        global.tlv().unwrap();
        let (_, fs, _) = global.tlv().unwrap();
        let (_, ws, we) = body.tlv().unwrap();
        let (_, ps, pe) = Reader::within(message, ws, we).tlv().unwrap();
        let mut params = Reader::within(message, ps, pe);
        let mut next = || {
            let (_, s, e) = params.tlv().unwrap();
            (s, e)
        };
        let (es, ee) = next();
        let (bs, be) = next();
        let (ts, te) = next();
        let (us, ue) = next();
        let auth = next();
        let (ss, se) = next();
        let (data_tag, ds, de) = body.tlv().unwrap();
        Parsed {
            msg_id: integer(&message[is..ie]),
            flags: message[fs],
            engine: message[es..ee].to_vec(),
            boots: integer(&message[bs..be]) as u32,
            time: integer(&message[ts..te]) as u32,
            user: message[us..ue].to_vec(),
            auth,
            salt: message[ss..se].to_vec(),
            data_tag,
            data: message[ds..de].to_vec(),
        }
    }

    /// Étiquette et `request-id` du PDU d'un scopedPDU (son contenu).
    fn pdu_in(scoped: &[u8]) -> (u8, i64) {
        let mut scope = Reader::new(scoped);
        scope.tlv().unwrap();
        scope.tlv().unwrap();
        let (tag, ps, pe) = scope.tlv().unwrap();
        let (_, rs, re) = Reader::within(scoped, ps, pe).tlv().unwrap();
        (tag, integer(&scoped[rs..re]))
    }

    const LOCAL: &[u8] = b"\x80\x00\x00\x00\x05dumbmonit-test";

    fn received(result: Result<V3Message, &'static str>) -> (Trap, Option<Vec<u8>>) {
        match result {
            Ok(V3Message::Trap { trap, reply }) => (trap, reply),
            other => panic!("a trap was expected: {other:?}"),
        }
    }

    #[test]
    fn every_privacy_protocol_decrypts_a_trap() {
        let engine = b"\x80\x00\x1f\x88\x80switch-02";
        for protocol in usm::PrivProtocol::ALL {
            for auth in [usm::AuthProtocol::Sha1, usm::AuthProtocol::Sha256] {
                let privacy = Some((protocol, "privacy-pass"));
                let users = vec![usm::UsmUser::new("bob", auth, "authentication", privacy)];
                let data = signed(&users[0], engine, (5, 300), PDU_TRAP_V2, true);
                let mut clocks = EngineClocks::default();
                let (trap, reply) = received(decode_v3(&data, &users, &mut clocks, Some(LOCAL)));
                assert!(trap.name.starts_with("linkDown"), "{protocol:?}: {}", trap.name);
                assert_eq!(trap.varbinds[0].1, "7");
                assert!(reply.is_none(), "a trap is not answered");
                // Le même mot de passe sous un autre protocole ne déchiffre pas.
                let other = if protocol == usm::PrivProtocol::Des {
                    usm::PrivProtocol::Aes128
                } else {
                    usm::PrivProtocol::Des
                };
                let other = Some((other, "privacy-pass"));
                let wrong = vec![usm::UsmUser::new("bob", auth, "authentication", other)];
                let mut clocks = EngineClocks::default();
                let refused = decode_v3(&data, &wrong, &mut clocks, Some(LOCAL));
                assert!(refused.is_err(), "{protocol:?}");
            }
        }
    }

    #[test]
    fn an_inform_sender_discovers_the_local_engine() {
        // Découverte : aucun identifiant, pas d'authentification, « reportable ».
        let scoped = link_down_scoped(b"", 0xA0);
        let probe = |flags: u8| {
            Outgoing {
                msg_id: 77,
                flags,
                engine: &[],
                boots: 0,
                time: 0,
                user_name: b"",
                mac_len: 0,
                salt: &[],
                data: scoped.clone(),
            }
            .encode()
            .0
        };
        let users = alice(true);
        let mut clocks = EngineClocks::default();
        let reply = match decode_v3(&probe(FLAG_REPORTABLE), &users, &mut clocks, Some(LOCAL)) {
            Ok(V3Message::Report { reply, rejected: false, .. }) => reply,
            other => panic!("a discovery report was expected: {other:?}"),
        };
        let parsed = parse(&reply);
        assert_eq!(parsed.msg_id, 77, "the report answers the same message");
        assert_eq!(parsed.flags, 0, "noAuthNoPriv, not reportable");
        assert_eq!(parsed.engine, LOCAL);
        assert_eq!(parsed.boots, usm::LOCAL_BOOTS);
        assert!(parsed.time.abs_diff(usm::local_time()) <= 1);
        assert_eq!(parsed.data_tag, TAG_SEQUENCE);
        assert_eq!(pdu_in(&parsed.data), (PDU_REPORT, 9));
        let counter = encode_oid(&UNKNOWN_ENGINE_IDS);
        assert!(reply.windows(counter.len()).any(|w| w == counter));

        // Sans « reportable », sans utilisateur ou sans moteur local : rien.
        assert!(decode_v3(&probe(0), &users, &mut clocks, Some(LOCAL)).is_err());
        assert!(decode_v3(&probe(FLAG_REPORTABLE), &[], &mut clocks, Some(LOCAL)).is_err());
        assert!(decode_v3(&probe(FLAG_REPORTABLE), &users, &mut clocks, None).is_err());
    }

    #[test]
    fn an_inform_is_answered_signed_and_encrypted() {
        for protocol in [usm::PrivProtocol::Aes256Reeder, usm::PrivProtocol::Des] {
            let privacy = Some((protocol, "privacy-pass"));
            let auth = usm::AuthProtocol::Sha1;
            let users = vec![usm::UsmUser::new("bob", auth, "authentication", privacy)];
            let user = &users[0];
            let clock = (usm::LOCAL_BOOTS, usm::local_time());
            let data = signed(user, LOCAL, clock, PDU_INFORM, true);
            let mut clocks = EngineClocks::default();
            let (trap, reply) = received(decode_v3(&data, &users, &mut clocks, Some(LOCAL)));
            assert!(trap.inform);
            assert!(trap.name.starts_with("linkDown"), "{}", trap.name);
            let reply = reply.expect("an inform is answered");
            let parsed = parse(&reply);
            assert_eq!(parsed.msg_id, 4242);
            assert_eq!(parsed.flags, FLAG_AUTH | FLAG_PRIV);
            assert_eq!(parsed.engine, LOCAL);
            assert_eq!(parsed.user, b"bob");
            assert!(usm::verify(user, LOCAL, &reply, parsed.auth.0, parsed.auth.1), "signed");
            assert_eq!(parsed.data_tag, TAG_OCTETS);
            let plain =
                usm::decrypt(user, LOCAL, parsed.boots, parsed.time, &parsed.salt, &parsed.data)
                    .unwrap();
            let (_, s, e) = Reader::new(&plain).tlv().unwrap();
            assert_eq!(pdu_in(&plain[s..e]), (PDU_RESPONSE, 9), "same request-id");
        }
    }

    #[test]
    fn an_authenticated_inform_is_answered_in_clear() {
        let users = alice(false);
        let clock = (usm::LOCAL_BOOTS, usm::local_time());
        let data = signed(&users[0], LOCAL, clock, PDU_INFORM, false);
        let mut clocks = EngineClocks::default();
        let (_, reply) = received(decode_v3(&data, &users, &mut clocks, Some(LOCAL)));
        let reply = reply.unwrap();
        let parsed = parse(&reply);
        assert_eq!(parsed.flags, FLAG_AUTH);
        assert!(parsed.salt.is_empty());
        assert!(usm::verify(&users[0], LOCAL, &reply, parsed.auth.0, parsed.auth.1));
        assert_eq!(pdu_in(&parsed.data), (PDU_RESPONSE, 9));
    }

    #[test]
    fn a_late_inform_gets_the_local_clock_back() {
        let users = alice(true);
        let late = (usm::LOCAL_BOOTS, usm::local_time().saturating_sub(1_000));
        let data = signed(&users[0], LOCAL, late, PDU_INFORM, true);
        let mut clocks = EngineClocks::default();
        let reply = match decode_v3(&data, &users, &mut clocks, Some(LOCAL)) {
            Ok(V3Message::Report { reply, rejected: true, .. }) => reply,
            other => panic!("a time window report was expected: {other:?}"),
        };
        let parsed = parse(&reply);
        assert_eq!(parsed.flags, FLAG_AUTH, "authNoPriv (RFC 3414, 3.2, 7a)");
        assert!(parsed.time.abs_diff(usm::local_time()) <= 1);
        assert!(usm::verify(&users[0], LOCAL, &reply, parsed.auth.0, parsed.auth.1));
        assert_eq!(pdu_in(&parsed.data).0, PDU_REPORT);
        let counter = encode_oid(&NOT_IN_TIME_WINDOWS);
        assert!(reply.windows(counter.len()).any(|w| w == counter));
        // Un autre nombre de démarrages aussi.
        let rebooted = signed(&users[0], LOCAL, (7, usm::local_time()), PDU_INFORM, true);
        assert!(matches!(
            decode_v3(&rebooted, &users, &mut clocks, Some(LOCAL)),
            Ok(V3Message::Report { rejected: true, .. })
        ));
    }

    #[test]
    fn an_inform_keyed_on_another_engine_is_refused() {
        let users = alice(true);
        let foreign = b"\x80\x00\x1f\x88\x80switch-03";
        let data = signed(&users[0], foreign, (3, 1000), PDU_INFORM, true);
        let mut clocks = EngineClocks::default();
        let error = decode_v3(&data, &users, &mut clocks, Some(LOCAL)).unwrap_err();
        assert!(error.contains("another engine ID"), "{error}");
        // Une trap localisée sur le moteur local reste une trap.
        let clock = (usm::LOCAL_BOOTS, usm::local_time());
        let trap = signed(&users[0], LOCAL, clock, PDU_TRAP_V2, true);
        let mut clocks = EngineClocks::default();
        let (trap, reply) = received(decode_v3(&trap, &users, &mut clocks, Some(LOCAL)));
        assert!(!trap.inform && reply.is_none());
    }

    #[test]
    fn truncated_v3_messages_never_panic() {
        let users = alice(true);
        let clock = (usm::LOCAL_BOOTS, usm::local_time());
        let data = signed(&users[0], LOCAL, clock, PDU_INFORM, true);
        for cut in 0..data.len() {
            let _ = decode_v3(&data[..cut], &users, &mut EngineClocks::default(), Some(LOCAL));
        }
    }

    #[test]
    fn ber_integers_and_oids_encode_minimally() {
        assert_eq!(ber_int(0), [0]);
        assert_eq!(ber_int(127), [0x7f]);
        assert_eq!(ber_int(128), [0x00, 0x80]);
        assert_eq!(ber_int(256), [0x01, 0x00]);
        assert_eq!(ber_int(-1), [0xff]);
        assert_eq!(ber_int(-129), [0xff, 0x7f]);
        assert_eq!(ber_int(65_507), [0x00, 0xff, 0xe3]);
        assert_eq!(decode_oid(&encode_oid(&UNKNOWN_ENGINE_IDS)).unwrap(), UNKNOWN_ENGINE_IDS);
        let arcs = [1, 3, 6, 1, 4, 1, 8072];
        assert_eq!(decode_oid(&encode_oid(&arcs)).unwrap(), arcs);
        for len in [0, 127, 128, 255, 256, 70_000] {
            assert_eq!(ber(TAG_OCTETS, &vec![0; len]).len(), header_len(len) + len);
        }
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
