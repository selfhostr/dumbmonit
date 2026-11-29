//! Import d'un `telegraf.conf` : sondes natives, équipement de l'hôte et
//! entrées laissées à la réception.
//!
//! Le fichier ci-dessous est écrit pour ces tests (adresses de documentation) :
//! aucun fichier tiers n'est repris.

use dumbmonit_pack::import::Outcome;
use dumbmonit_pack::import::telegraf::{Monitor, TelegrafImport, convert};

const CONF: &str = r#"
# Configuration fictive d'un hôte de supervision.
[global_tags]
  site = "lab"

[agent]
  interval = "30s"
  hostname = "Web01"

[[outputs.influxdb]]
  urls = ["http://dumbmonit.example:8080/api/telegraf"]
  skip_database_creation = true
  username = "telegraf"
  password = "dmi_secret_should_not_leak"

[[inputs.cpu]]
  percpu = true
[[inputs.mem]]
[[inputs.disk]]
  ignore_fs = ["tmpfs"]

[[inputs.ping]]
  urls = ["192.0.2.10", "router.example"]
  count = 3
  timeout = 2.0
  interval = "1m"

[[inputs.http_response]]
  urls = ["https://www.example.org/health", "ftp://nope.example"]
  method = "head"
  response_timeout = "8s"
  response_status_code = 204
  response_string_match = "OK"
  insecure_skip_verify = true
  [inputs.http_response.headers]
    Authorization = "Bearer s3cr3t"

[[inputs.http_response]]
  urls = ["http://intranet.example/"]
  response_string_match = "^ready$"
  username = "admin"
  password = "hunter2"

[[inputs.net_response]]
  protocol = "tcp"
  address = "mail.example:25"
  timeout = "3s"

[[inputs.net_response]]
  protocol = "udp"
  address = "localhost:161"
  send = "ping"

[[inputs.net_response]]
  protocol = "icmp"
  address = "x:1"

[[inputs.dns_query]]
  servers = ["192.0.2.53", "ns.example"]
  domains = ["example.org."]
  record_type = "MX"

[[inputs.x509_cert]]
  sources = ["https://www.example.org:8443", "tcp://mail.example:465", "/etc/ssl/certs/local.pem"]
  tls_server_name = "www.example.org"

[[inputs.snmp]]
  agents = ["udp://192.0.2.1:161", "192.0.2.2:1161"]
  version = 1
  community = "private-community"
  [[inputs.snmp.field]]
    oid = "RFC1213-MIB::sysUpTime.0"
    name = "uptime"

[[inputs.docker]]
  endpoint = "unix:///var/run/docker.sock"

[[inputs.nginx]]
  urls = ["http://localhost/status"]
"#;

fn conf() -> TelegrafImport {
    convert(CONF).expect("telegraf.conf lisible")
}

fn monitors<'a>(import: &'a TelegrafImport, kind: &str) -> Vec<&'a Monitor> {
    import.monitors.iter().filter(|m| m.kind == kind).collect()
}

fn outcome(import: &TelegrafImport, name: &str) -> (Outcome, String) {
    let entry = import
        .report
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} absent du rapport : {:#?}", import.report));
    (entry.outcome, entry.reason.clone())
}

#[test]
fn les_entrees_locales_forment_l_equipement_de_l_hote() {
    let import = conf();
    assert_eq!(import.hostname.as_deref(), Some("Web01"));
    let host = monitors(&import, "telegraf");
    assert_eq!(host.len(), 1);
    assert_eq!(host[0].address, "web01");
    assert_eq!(host[0].name, "Web01");
    let note = host[0].notes.join(" ");
    for input in ["inputs.cpu", "inputs.mem", "inputs.disk"] {
        assert!(note.contains(input), "{note}");
        assert_eq!(outcome(&import, input).0, Outcome::Converted);
    }
    assert_eq!(import.outputs, vec!["outputs.influxdb".to_string()]);
}

#[test]
fn ping_reprend_les_cibles_et_les_reglages() {
    let import = conf();
    let ping = monitors(&import, "ping");
    assert_eq!(ping.len(), 2);
    assert_eq!(ping[0].address, "192.0.2.10");
    assert_eq!(ping[0].interval_secs, 60, "intervalle propre à l'entrée");
    assert_eq!(ping[0].options["count"], "3");
    assert_eq!(ping[0].options["packet_timeout_ms"], "2000");
    assert_eq!(outcome(&import, "inputs.ping").0, Outcome::Converted);
}

#[test]
fn http_response_approche_ce_qu_il_ne_sait_pas_dire() {
    let import = conf();
    let http = monitors(&import, "http");
    assert_eq!(http.len(), 2, "l'URL ftp:// est écartée");
    let first = http.iter().find(|m| m.address == "https://www.example.org/health").unwrap();
    assert_eq!(first.interval_secs, 30, "intervalle de [agent]");
    assert_eq!(first.options["method"], "HEAD");
    assert_eq!(first.options["timeout_seconds"], "8");
    assert_eq!(first.options["accepted_status"], "204");
    assert_eq!(first.options["keyword"], "OK");
    assert_eq!(first.options["insecure_tls"], "true");
    let (state, reason) = outcome(&import, "inputs.http_response #1");
    assert_eq!(state, Outcome::Partial);
    assert!(reason.contains("headers"), "{reason}");

    let second = http.iter().find(|m| m.address == "http://intranet.example/").unwrap();
    assert!(!second.options.contains_key("keyword"), "expression régulière non reprise");
    let (state, reason) = outcome(&import, "inputs.http_response #2");
    assert_eq!(state, Outcome::Partial);
    assert!(reason.contains("Credentials not imported"), "{reason}");
}

#[test]
fn net_response_tcp_udp_et_refus() {
    let import = conf();
    let tcp = monitors(&import, "tcp");
    assert_eq!(tcp[0].address, "mail.example:25");
    assert_eq!(tcp[0].options["timeout_seconds"], "3");
    let udp = monitors(&import, "udp");
    assert_eq!(udp[0].address, "localhost:161");
    assert!(udp[0].notes.iter().any(|n| n.contains("localhost")));
    assert!(udp[0].notes.iter().any(|n| n.contains("send")));
    let (state, reason) = outcome(&import, "inputs.net_response #3");
    assert_eq!(state, Outcome::Ignored);
    assert!(reason.contains("icmp"), "{reason}");
}

#[test]
fn dns_query_un_moniteur_par_domaine_et_resolveur() {
    let import = conf();
    let dns = monitors(&import, "dns");
    assert_eq!(dns.len(), 2);
    assert!(dns.iter().all(|m| m.address == "example.org"));
    assert!(dns.iter().all(|m| m.options["record_type"] == "MX"));
    assert_eq!(dns.iter().filter(|m| m.options.contains_key("resolver")).count(), 1);
    assert_eq!(outcome(&import, "inputs.dns_query").0, Outcome::Partial);
}

#[test]
fn x509_cert_sondes_tls_et_fichiers_laisses() {
    let import = conf();
    let tls = monitors(&import, "tls");
    let addresses: Vec<&str> = tls.iter().map(|m| m.address.as_str()).collect();
    assert_eq!(addresses, ["www.example.org:8443", "mail.example:465"]);
    assert_eq!(tls[0].options["server_name"], "www.example.org");
    let (state, reason) = outcome(&import, "inputs.x509_cert");
    assert_eq!(state, Outcome::Partial);
    assert!(reason.contains("local certificate"), "{reason}");
}

#[test]
fn snmp_sans_communaute() {
    let import = conf();
    let snmp = monitors(&import, "snmp");
    let addresses: Vec<&str> = snmp.iter().map(|m| m.address.as_str()).collect();
    assert_eq!(addresses, ["192.0.2.1", "192.0.2.2:1161"]);
    assert_eq!(snmp[0].options["snmp_version"], "1");
    let (state, reason) = outcome(&import, "inputs.snmp");
    assert_eq!(state, Outcome::Partial);
    assert!(reason.contains("community"), "{reason}");
    assert!(reason.contains("Custom fields"), "{reason}");
}

#[test]
fn le_reste_passe_par_la_reception() {
    let import = conf();
    let names: Vec<&str> = import.ingested.iter().map(|i| i.input.as_str()).collect();
    assert_eq!(names, ["inputs.docker", "inputs.nginx"]);
    let (state, reason) = outcome(&import, "inputs.docker");
    assert_eq!(state, Outcome::Ignored);
    assert!(reason.contains("telegraf_docker_"), "{reason}");
}

#[test]
fn aucun_secret_ne_ressort() {
    let dump = format!("{:?}", conf());
    for secret in ["dmi_secret_should_not_leak", "s3cr3t", "hunter2", "private-community"] {
        assert!(!dump.contains(secret), "{secret} a fuité");
    }
}

#[test]
fn fichiers_refuses() {
    assert!(convert("not = [toml").is_err());
    assert!(convert("[agent]\ninterval = \"10s\"\n").is_err(), "aucune entrée");
    let lone = convert("[inputs.ping]\nurls = [\"192.0.2.1\"]\n").expect("table simple");
    assert_eq!(lone.monitors.len(), 1);
    assert_eq!(lone.monitors[0].interval_secs, 10, "défaut de Telegraf");
}

#[test]
fn hote_sans_nom_a_renseigner() {
    let import = convert("[[inputs.cpu]]\n[[inputs.cpu]]\n").unwrap();
    assert_eq!(import.monitors.len(), 1);
    assert_eq!(import.monitors[0].address, "telegraf-host");
    assert!(import.monitors[0].notes.iter().any(|n| n.contains("host tag")));
}

#[test]
fn identifiants_d_url_jamais_repris() {
    let import = convert(
        r#"
[[inputs.http_response]]
  urls = ["https://admin:pa55word@status.example.org/health"]
[[inputs.x509_cert]]
  sources = ["https://bob:t0ps3cret@cert.example.org:8443"]
[[inputs.net_response]]
  protocol = "tcp"
  address = "tcp://carol:hidd3n@db.example.org:5432"
"#,
    )
    .expect("lecture");
    let dump = format!("{import:?}");
    for secret in ["pa55word", "t0ps3cret", "hidd3n", "admin:", "bob:", "carol:"] {
        assert!(!dump.contains(secret), "{secret} a fuité : {dump}");
    }
    let http = monitors(&import, "http");
    assert_eq!(http[0].name, "status.example.org/health");
    assert_eq!(http[0].address, "https://status.example.org/health");
    assert_eq!(monitors(&import, "tls")[0].address, "cert.example.org:8443");
    assert_eq!(monitors(&import, "tcp")[0].address, "db.example.org:5432");
    let (state, reason) = outcome(&import, "inputs.http_response");
    assert_eq!(state, Outcome::Partial);
    assert!(reason.contains("user:password@ removed"), "{reason}");
}
