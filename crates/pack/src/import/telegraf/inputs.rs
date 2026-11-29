//! Conversion entrée par entrée : `ping`, `http_response`, `net_response`,
//! `dns_query`, `x509_cert` et `snmp` deviennent des sondes natives ; les
//! entrées locales (`cpu`, `mem`, `disk`…) se rattachent à l'équipement de
//! l'hôte Telegraf ; le reste passe par la réception.

use std::collections::BTreeMap;

use toml::{Table, Value};

use super::{Defaults, HOST_KIND, Ingested, Monitor, Outcome, TelegrafImport, parse_duration};

/// Entrées qui mesurent la machine où tourne Telegraf : aucune sonde distante
/// ne les remplace, elles décrivent l'équipement « hôte Telegraf ».
pub(crate) const HOST_INPUTS: &[&str] = &[
    "cpu",
    "disk",
    "diskio",
    "kernel",
    "mem",
    "net",
    "netstat",
    "processes",
    "swap",
    "system",
    "temp",
];

/// Réglages jamais repris, parce qu'ils portent un secret.
const SECRET_KEYS: &[&str] = &[
    "password",
    "username",
    "bearer_token",
    "bearer_token_string",
    "community",
    "auth_password",
    "priv_password",
    "sec_name",
    "cookie_auth_url",
    "tls_key",
];

/// Note posée quand une adresse portait des identifiants.
const USERINFO_NOTE: &str =
    "Credentials in the address are not imported (user:password@ removed): set them on the device.";

/// L'adresse sans `utilisateur:mot de passe@` ; `None` si elle n'en portait
/// pas. L'autorité s'arrête au premier `/`, `?` ou `#` (RFC 3986) : un `@`
/// plus loin appartient au chemin.
fn without_userinfo(raw: &str) -> Option<String> {
    let (scheme, rest) = match raw.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, raw),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let at = rest[..end].rfind('@')?;
    let tail = &rest[at + 1..];
    Some(match scheme {
        Some(scheme) => format!("{scheme}://{tail}"),
        None => tail.to_string(),
    })
}

/// L'adresse sans identifiants, la note posée s'il y en avait.
fn scrubbed(raw: &str, notes: &mut Vec<String>) -> String {
    match without_userinfo(raw) {
        Some(clean) => {
            notes.push(USERINFO_NOTE.into());
            clean
        }
        None => raw.to_string(),
    }
}

fn text<'a>(section: &'a Table, key: &str) -> Option<&'a str> {
    section.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn texts(section: &Table, key: &str) -> Vec<String> {
    match section.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(one)) if !one.trim().is_empty() => vec![one.trim().to_string()],
        _ => Vec::new(),
    }
}

fn flag(section: &Table, key: &str) -> Option<bool> {
    section.get(key).and_then(Value::as_bool)
}

fn integer(section: &Table, key: &str) -> Option<i64> {
    section.get(key).and_then(|v| v.as_integer().or_else(|| v.as_float().map(|f| f as i64)))
}

/// Délai Telegraf en secondes de sonde (1 à 60).
fn timeout(section: &Table, key: &str) -> Option<String> {
    let secs = match section.get(key)? {
        Value::String(raw) => parse_duration(raw)?,
        Value::Integer(n) => u64::try_from(*n).ok()?,
        Value::Float(f) if *f > 0.0 => f.ceil() as u64,
        _ => return None,
    };
    Some(secs.clamp(1, 60).to_string())
}

fn interval(section: &Table, defaults: &Defaults) -> u64 {
    text(section, "interval").and_then(parse_duration).unwrap_or(defaults.interval_secs)
}

/// Retire un schéma (`udp://`) et renvoie `(hôte, port)` ; un IPv6 entre
/// crochets garde ses crochets.
fn host_port(raw: &str) -> (String, Option<u16>) {
    let raw = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let raw = raw.split(['/', '?', '#']).next().unwrap_or(raw);
    // Jamais d'identifiants dans l'hôte, même si l'appelant ne les a pas ôtés.
    let raw = raw.rsplit_once('@').map_or(raw, |(_, host)| host);
    if let Some(rest) = raw.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
        return (format!("[{host}]"), port);
    }
    match raw.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host.to_string(), port.parse().ok()),
        _ => (raw.to_string(), None),
    }
}

fn is_local(host: &str) -> bool {
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.starts_with("127.")
        || host == "[::1]"
}

/// Les réglages présents que la conversion ne reprend pas, en une note.
fn dropped(section: &Table, keys: &[&str], notes: &mut Vec<String>) {
    let mut secret: Vec<&str> =
        SECRET_KEYS.iter().copied().filter(|key| section.contains_key(*key)).collect();
    secret.sort_unstable();
    if !secret.is_empty() {
        notes.push(format!(
            "Credentials not imported ({}): set them on the device.",
            secret.join(", ")
        ));
    }
    let present: Vec<&str> =
        keys.iter().copied().filter(|key| section.contains_key(*key)).collect();
    if !present.is_empty() {
        notes.push(format!("Not imported: {}.", present.join(", ")));
    }
}

struct Builder<'a> {
    input: &'a str,
    interval_secs: u64,
    common: Vec<String>,
    made: Vec<Monitor>,
}

impl Builder<'_> {
    fn push(
        &mut self,
        kind: &'static str,
        name: String,
        address: String,
        options: BTreeMap<String, String>,
    ) {
        self.made.push(Monitor {
            input: self.input.to_string(),
            name,
            kind,
            address,
            interval_secs: self.interval_secs,
            options,
            notes: Vec::new(),
        });
    }
}

/// Convertit une section `[[inputs.<plugin>]]` et l'inscrit au rapport.
pub(crate) fn convert(
    plugin: &str,
    label: &str,
    section: &Table,
    defaults: &Defaults,
    out: &mut TelegrafImport,
) {
    let mut builder = Builder {
        input: label,
        interval_secs: interval(section, defaults),
        common: Vec::new(),
        made: Vec::new(),
    };
    let done = match plugin {
        "ping" => ping(section, &mut builder),
        "http_response" => http_response(section, &mut builder),
        "net_response" => net_response(section, &mut builder),
        "dns_query" => dns_query(section, &mut builder),
        "x509_cert" => x509_cert(section, &mut builder),
        "snmp" => snmp(section, &mut builder),
        _ => {
            let reason = format!(
                "No native equivalent: its series keep arriving through the Telegraf ingestion \
                 (telegraf_{plugin}_*)."
            );
            out.ingested.push(Ingested { input: label.to_string(), reason: reason.clone() });
            out.entry(label, Outcome::Ignored, reason);
            return;
        }
    };
    if let Err(reason) = done {
        out.entry(label, Outcome::Ignored, reason);
        return;
    }
    if builder.made.is_empty() {
        out.entry(label, Outcome::Ignored, "No address to probe in this section.");
        return;
    }
    // Notes communes à la section, sans doublon, posées sur chaque moniteur.
    let mut seen = std::collections::BTreeSet::new();
    builder.common.retain(|note| seen.insert(note.clone()));
    for monitor in &mut builder.made {
        monitor.notes = builder.common.clone();
    }
    let notes = &builder.common;
    let names: Vec<&str> = builder.made.iter().take(5).map(|m| m.address.as_str()).collect();
    let more = builder.made.len().saturating_sub(names.len());
    let mut what =
        format!("{} {} monitor(s): {}", builder.made.len(), builder.made[0].kind, names.join(", "));
    if more > 0 {
        what.push_str(&format!(" and {more} more"));
    }
    if notes.is_empty() {
        out.entry(label, Outcome::Converted, format!("{what}."));
    } else {
        out.entry(label, Outcome::Partial, format!("{what}. {}", notes.join(" ")));
    }
    out.monitors.extend(builder.made);
}

/// L'équipement qui reçoit les séries locales de l'hôte Telegraf.
pub(crate) fn host_device(plugins: &[String], defaults: &Defaults) -> Monitor {
    let mut notes = vec![format!(
        "Receives {} through the Telegraf ingestion.",
        plugins.iter().map(|p| format!("inputs.{p}")).collect::<Vec<_>>().join(", ")
    )];
    let (name, address) = match &defaults.hostname {
        Some(host) => (host.clone(), host.to_lowercase()),
        None => {
            notes.push(
                "Set the address to the host tag Telegraf sends (its hostname by default).".into(),
            );
            ("Telegraf host".to_string(), "telegraf-host".to_string())
        }
    };
    Monitor {
        input: "inputs (host)".into(),
        name,
        kind: HOST_KIND,
        address,
        interval_secs: 60,
        options: BTreeMap::new(),
        notes,
    }
}

fn ping(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let mut options = BTreeMap::new();
    if let Some(count) = integer(section, "count").filter(|n| *n > 0) {
        options.insert("count".into(), count.clamp(1, 20).to_string());
    }
    let secs = section
        .get("timeout")
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)));
    if let Some(secs) = secs.filter(|secs| *secs > 0.0) {
        options.insert("packet_timeout_ms".into(), ((secs * 1000.0) as u64).to_string());
    }
    if let Some(size) = integer(section, "size").filter(|n| *n > 0) {
        options.insert("payload_bytes".into(), size.to_string());
    }
    if flag(section, "ipv6") == Some(true) {
        options.insert("ip_version".into(), "6".into());
    }
    dropped(
        section,
        &["interface", "arguments", "binary", "deadline", "ping_interval"],
        &mut b.common,
    );
    for url in texts(section, "urls") {
        let url = scrubbed(&url, &mut b.common);
        b.push("ping", url.clone(), url, options.clone());
    }
    Ok(())
}

fn http_response(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let mut options = BTreeMap::new();
    if let Some(method) = text(section, "method").map(str::to_uppercase)
        && method != "GET"
    {
        options.insert("method".into(), method);
    }
    if let Some(secs) = timeout(section, "response_timeout") {
        options.insert("timeout_seconds".into(), secs);
    }
    if flag(section, "insecure_skip_verify") == Some(true) {
        options.insert("insecure_tls".into(), "true".into());
    }
    if let Some(code) = integer(section, "response_status_code").filter(|c| (100..600).contains(c))
    {
        options.insert("accepted_status".into(), code.to_string());
    }
    if let Some(pattern) = text(section, "response_string_match") {
        let literal = !pattern.chars().any(|c| "\\^$.|?*+()[]{}".contains(c));
        if literal {
            options.insert("keyword".into(), pattern.to_string());
        } else {
            b.common.push(format!(
                "The regular expression \"{pattern}\" is not imported: set a keyword instead."
            ));
        }
    }
    dropped(
        section,
        &["headers", "body", "http_proxy", "interface", "cookie_auth_body", "response_body_field"],
        &mut b.common,
    );
    let mut urls = texts(section, "urls");
    if urls.is_empty() {
        urls = texts(section, "address");
    }
    for url in urls {
        let url = scrubbed(&url, &mut b.common);
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let name = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        b.push("http", name.trim_end_matches('/').to_string(), url.clone(), options.clone());
    }
    Ok(())
}

fn net_response(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let protocol = text(section, "protocol").unwrap_or("tcp").to_lowercase();
    let kind = match protocol.as_str() {
        "tcp" => "tcp",
        "udp" => "udp",
        other => return Err(format!("Protocol \"{other}\" has no native probe.")),
    };
    let Some(address) = text(section, "address") else {
        return Err("The section has no address.".into());
    };
    let address = scrubbed(address, &mut b.common);
    let (host, port) = host_port(&address);
    let Some(port) = port else {
        return Err(format!("\"{address}\" has no port."));
    };
    let mut options = BTreeMap::new();
    if let Some(secs) = timeout(section, "timeout") {
        options.insert("timeout_seconds".into(), secs);
    }
    dropped(section, &["send", "expect", "read_timeout"], &mut b.common);
    let host = if is_local(&host) {
        b.common.push(
            "The address points at the Telegraf host itself: replace localhost with its name."
                .into(),
        );
        "localhost".to_string()
    } else {
        host
    };
    let address = format!("{host}:{port}");
    b.push(kind, address.clone(), address, options);
    Ok(())
}

fn dns_query(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let servers = texts(section, "servers");
    let mut domains = texts(section, "domains");
    if domains.is_empty() {
        domains.push(".".into());
    }
    let record = text(section, "record_type").unwrap_or("NS").to_uppercase();
    let port = integer(section, "port").filter(|p| *p != 53);
    let mut base = BTreeMap::new();
    if record != "A" {
        base.insert("record_type".to_string(), record);
    }
    if let Some(secs) = timeout(section, "timeout") {
        base.insert("timeout_seconds".into(), secs);
    }
    dropped(section, &["network", "include_fields"], &mut b.common);
    let mut resolvers: Vec<Option<String>> = Vec::new();
    for server in &servers {
        if server.parse::<std::net::IpAddr>().is_ok() {
            resolvers.push(Some(match port {
                Some(port) if !server.contains(':') => format!("{server}:{port}"),
                _ => server.clone(),
            }));
        } else {
            b.common.push(format!(
                "The resolver \"{server}\" is not an IP address: the system resolver is used."
            ));
            resolvers.push(None);
        }
    }
    if resolvers.is_empty() {
        resolvers.push(None);
    }
    resolvers.dedup();
    for domain in &domains {
        let name = domain.trim_end_matches('.');
        if name.is_empty() {
            b.common.push("The root zone \".\" is not imported: name a domain.".into());
            continue;
        }
        for resolver in &resolvers {
            let mut options = base.clone();
            let label = match resolver {
                Some(resolver) => {
                    options.insert("resolver".into(), resolver.clone());
                    format!("{name} @{resolver}")
                }
                None => name.to_string(),
            };
            b.push("dns", label, name.to_string(), options);
        }
    }
    Ok(())
}

fn x509_cert(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let mut options = BTreeMap::new();
    if let Some(name) = text(section, "server_name").or_else(|| text(section, "tls_server_name")) {
        options.insert("server_name".into(), name.to_string());
    }
    if let Some(secs) = timeout(section, "timeout") {
        options.insert("timeout_seconds".into(), secs);
    }
    if flag(section, "insecure_skip_verify") == Some(true) {
        options.insert("insecure_tls".into(), "true".into());
    }
    dropped(section, &["exclude_root_certs", "proxy_url"], &mut b.common);
    let mut files = 0;
    for source in texts(section, "sources") {
        let source = scrubbed(&source, &mut b.common);
        let lower = source.to_lowercase();
        let network = ["https://", "tcp://", "tcp4://", "tcp6://"]
            .iter()
            .any(|scheme| lower.starts_with(scheme));
        if !network {
            files += 1;
            continue;
        }
        let (host, port) = host_port(&source);
        if host.is_empty() {
            continue;
        }
        let address = format!("{host}:{}", port.unwrap_or(443));
        b.push("tls", address.clone(), address, options.clone());
    }
    if files > 0 {
        b.common.push(format!(
            "{files} local certificate file(s) keep arriving through the Telegraf ingestion."
        ));
    }
    Ok(())
}

fn snmp(section: &Table, b: &mut Builder<'_>) -> Result<(), String> {
    let mut options = BTreeMap::new();
    match integer(section, "version").unwrap_or(2) {
        1 => {
            options.insert("snmp_version".to_string(), "1".to_string());
        }
        3 => b.common.push("SNMPv3: set the user and keys on the device.".into()),
        _ => {}
    }
    if section.contains_key("field") || section.contains_key("table") {
        b.common.push(
            "Custom fields and tables are not imported: the SNMP profile picks the metrics, \
             and these series can keep arriving through the Telegraf ingestion."
                .into(),
        );
    }
    dropped(section, &["timeout", "retries", "agent_host_tag"], &mut b.common);
    let mut agents = texts(section, "agents");
    if agents.is_empty() {
        agents.push("udp://127.0.0.1:161".into());
    }
    for agent in agents {
        let agent = scrubbed(&agent, &mut b.common);
        if agent.to_lowercase().starts_with("tcp://") {
            b.common.push("SNMP over TCP is not supported: UDP is used.".into());
        }
        let (host, port) = host_port(&agent);
        if is_local(&host) {
            b.common.push(
                "The agent points at the Telegraf host itself: replace localhost with its name."
                    .into(),
            );
        }
        let address = match port {
            Some(port) if port != 161 => format!("{host}:{port}"),
            _ => host,
        };
        b.push("snmp", address.clone(), address, options.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{host_port, without_userinfo};

    #[test]
    fn hote_et_port() {
        assert_eq!(host_port("udp://10.0.0.1:161"), ("10.0.0.1".into(), Some(161)));
        assert_eq!(host_port("https://example.org/x"), ("example.org".into(), None));
        assert_eq!(host_port("tcp://[2001:db8::1]:443"), ("[2001:db8::1]".into(), Some(443)));
        assert_eq!(host_port(":80"), (String::new(), Some(80)));
        assert_eq!(host_port("https://u:p@example.org:8443/x"), ("example.org".into(), Some(8443)));
    }

    #[test]
    fn identifiants_retires_des_adresses() {
        assert_eq!(
            without_userinfo("https://admin:s3cr3t@example.org/status").as_deref(),
            Some("https://example.org/status")
        );
        assert_eq!(without_userinfo("u:p@w@10.0.0.1:161").as_deref(), Some("10.0.0.1:161"));
        assert_eq!(
            without_userinfo("https://example.org/users/@me"),
            None,
            "chemin, pas identifiant"
        );
        assert_eq!(without_userinfo("example.org"), None);
    }
}
