//! Robustesse des convertisseurs d'import face à des entrées hostiles ou
//! malformées (LibreNMS, Zabbix, Telegraf) : chaque cas doit rendre une erreur
//! propre ou un résultat borné, sans panique, sans allocation sans limite et
//! vite. Les fichiers sont écrits pour ces tests (équipement fictif).

use std::time::{Duration, Instant};

use dumbmonit_pack::Pack;
use dumbmonit_pack::import::telegraf;
use dumbmonit_pack::import::{
    Conversion, ImportError, ImportOptions, MAX_INPUT_BYTES, convert, convert_many,
};

/// Délai généreux : un cas sain tient en quelques millisecondes.
const BUDGET: Duration = Duration::from_secs(10);

const LIBRENMS_OS: &str = r#"
os: acmeos
text: 'Acme Power Unit'
type: power
discovery:
  - sysObjectId:
      - .1.3.6.1.4.1.99999.1.
"#;

const LIBRENMS_DISCOVERY: &str = r#"
mib: ACME-MIB
modules:
  sensors:
    temperature:
      data:
        - oid: acmeTempTable
          value: acmeTempValue
          num_oid: '.1.3.6.1.4.1.99999.2.1.3.{{ $index }}'
          descr: 'Probe {{ $acmeTempName }}'
          divisor: 10
          high_limit: 80
    state:
      data:
        - oid: acmeState
          num_oid: '.1.3.6.1.4.1.99999.2.2.0'
          descr: 'State'
          states:
            - { value: 1, generic: 0, descr: ok }
            - { value: 2, generic: 2, descr: fail }
  mempools:
    data:
      - total: .1.3.6.1.4.1.99999.2.3.0
        used: .1.3.6.1.4.1.99999.2.4.0
        descr: Memory
"#;

const ZABBIX: &str = r#"
zabbix_export:
  version: '6.0'
  templates:
    - template: 'Acme UPS'
      name: 'Acme UPS'
      items:
        - name: 'Charge'
          type: SNMP_AGENT
          snmp_oid: '1.3.6.1.4.1.99999.3.1.0'
          key: acme.charge
          units: '%'
          preprocessing:
            - type: MULTIPLIER
              parameters: ['0.1']
          triggers:
            - expression: 'last(/Acme UPS/acme.charge)<20'
              name: 'Low'
              priority: HIGH
"#;

const TELEGRAF: &str = r#"
[agent]
  interval = "30s"
  hostname = "web01"
[[inputs.cpu]]
[[inputs.ping]]
  urls = ["192.0.2.1"]
[[inputs.http_response]]
  urls = ["http://192.0.2.2/"]
"#;

/// Vérifie la cohérence d'un résultat : un paquet annoncé installable se relit.
fn check(result: Result<Conversion, ImportError>) -> Option<Conversion> {
    let conversion = result.ok()?;
    if conversion.is_installable() {
        Pack::parse(&conversion.yaml).expect("un paquet annoncé installable doit se relire");
    }
    Some(conversion)
}

/// Lance un cas, borne sa durée et vérifie la cohérence du résultat.
fn run_text(text: &str) -> Option<Conversion> {
    let start = Instant::now();
    let result = convert(text, &ImportOptions::default());
    assert!(start.elapsed() < BUDGET, "conversion trop lente : {:?}", start.elapsed());
    check(result)
}

fn run_telegraf(text: &str) -> Option<telegraf::TelegrafImport> {
    let start = Instant::now();
    let result = telegraf::convert(text).ok();
    assert!(start.elapsed() < BUDGET, "conversion trop lente : {:?}", start.elapsed());
    result
}

/// Passe un texte dans tous les convertisseurs.
fn run_all(text: &str) {
    run_text(text);
    run_telegraf(text);
    check(convert_many(&[text, text], &ImportOptions::default()));
}

fn librenms(sensors: &str) -> String {
    format!("mib: X\nmodules:\n  sensors:\n{sensors}")
}

#[test]
fn les_fixtures_saines_convertissent() {
    assert!(run_text(ZABBIX).is_some());
    assert!(run_text(LIBRENMS_DISCOVERY).is_some());
    assert!(convert_many(&[LIBRENMS_OS, LIBRENMS_DISCOVERY], &ImportOptions::default()).is_ok());
    assert!(run_telegraf(TELEGRAF).is_some());
}

#[test]
fn entrees_vides_ou_triviales() {
    for text in [
        "", " ", "\n\n", "\u{feff}", "---", "null", "~", "[]", "{}", "42", "\"x\"", "<", "<a/>",
        "[[", "=",
    ] {
        run_all(text);
    }
    assert!(convert_many(&[], &ImportOptions::default()).is_err());
}

#[test]
fn juste_au_dessus_de_la_limite_est_refuse() {
    let big = "a".repeat(MAX_INPUT_BYTES + 1);
    assert!(convert(&big, &ImportOptions::default()).is_err());
    assert!(telegraf::convert(&big).is_err());
    let half = "b".repeat(MAX_INPUT_BYTES / 2 + 1);
    assert!(convert_many(&[&half, &half], &ImportOptions::default()).is_err());
}

#[test]
fn juste_a_la_limite_reste_borne() {
    let pad = "#".repeat(MAX_INPUT_BYTES - ZABBIX.len() - 1);
    run_text(&format!("{pad}\n{ZABBIX}"));
    let pad = "#".repeat(MAX_INPUT_BYTES - TELEGRAF.len() - 1);
    run_telegraf(&format!("{pad}\n{TELEGRAF}"));
    run_text(&"a".repeat(MAX_INPUT_BYTES));
    run_text(&"<a></a>".repeat(MAX_INPUT_BYTES / 7));
}

#[test]
fn imbrication_profonde_yaml_en_flux() {
    for depth in [100, 1_000, 100_000] {
        run_all(&format!("{}{}", "[".repeat(depth), "]".repeat(depth)));
    }
}

#[test]
fn imbrication_profonde_yaml_en_table() {
    for depth in [100, 1_000, 100_000] {
        let map = format!("{}1{}", "{a: ".repeat(depth), "}".repeat(depth));
        run_all(&map);
        run_all(&format!("zabbix_export: {map}"));
        run_all(&format!("modules: {{sensors: {map}}}"));
    }
    let block: String = (0..2_000).map(|i| format!("{}k:\n", " ".repeat(i))).collect();
    run_all(&block);
}

#[test]
fn imbrication_profonde_toml() {
    for depth in [100, 1_000, 100_000] {
        let toml = format!("inputs = {}1{}", "[".repeat(depth), "]".repeat(depth));
        run_telegraf(&toml);
        let table = format!("[inputs]\ncpu = {}", "{a=".repeat(depth.min(5_000)));
        run_telegraf(&table);
    }
}

#[test]
fn imbrication_profonde_xml() {
    for depth in [16, 64] {
        run_text(&format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth)));
        run_text(&format!("<zabbix_export>{}", "<a>".repeat(depth)));
    }
}

/// Un XML trop imbriqué est refusé proprement avant l'analyse (sans quoi la
/// pile déborderait), quelle que soit la façon d'écrire les balises.
#[test]
fn imbrication_xml_extreme() {
    let refuse = |text: String| {
        let error = convert(&text, &ImportOptions::default()).expect_err("doit être refusé");
        assert!(error.to_string().contains("nested"), "{error}");
    };
    for depth in [500, 10_000, 100_000, MAX_INPUT_BYTES / 8] {
        refuse(format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth)));
        refuse(format!("<zabbix_export>{}", "<a>".repeat(depth)));
    }
    // Commentaires, CDATA, instructions et DOCTYPE ne masquent pas les balises.
    let deep = "<a>".repeat(1_000);
    refuse(format!("<!-- <a> --><?x <a> ?><![CDATA[ <a> ]]>{deep}"));
    refuse(format!("<!DOCTYPE z [ <!-- ' --> <!ENTITY e \"'\"> ]>{deep}"));
    refuse(format!("{}{}", "<a b='>' c=\"/>\">".repeat(1_000), "</a>".repeat(1_000)));
    // Les balises autonomes et les commentaires ne comptent pas comme niveaux.
    let flat = format!("<zabbix_export>{}</zabbix_export>", "<a/><!-- <b> -->".repeat(100_000));
    run_text(&flat);
    let ok = format!("<zabbix_export>{}{}</zabbix_export>", "<a>".repeat(30), "</a>".repeat(30));
    run_text(&ok);
}

/// Des milliers de noms identiques ne coûtent pas un temps quadratique.
#[test]
fn noms_identiques_par_zabbix() {
    let head = "zabbix_export:\n  version: '6.0'\n  templates:\n    - template: t\n      items:\n";
    let mut snmp = String::from(head);
    let mut http = String::from(head);
    for i in 0..12_000 {
        snmp.push_str(&format!(
            "        - {{name: Same, type: SNMP_AGENT, snmp_oid: '1.3.6.1.4.1.9.{}.0', key: same}}\n",
            i % 100
        ));
        http.push_str(&format!(
            "        - {{name: Same, type: HTTP_AGENT, key: same{}, url: 'http://192.0.2.1/{{$M{i}}}'}}\n",
            i % 10
        ));
    }
    for text in [&snmp, &http] {
        assert!(text.len() <= MAX_INPUT_BYTES);
        assert!(run_text(text).is_some());
    }
}

#[test]
fn bombes_d_alias_yaml() {
    let mut bomb = String::from("a: &a [x, x, x, x, x, x, x, x, x]\n");
    for (prev, name) in ('a'..='i').zip('b'..='j') {
        let refs = format!("*{prev}, ").repeat(9);
        bomb.push_str(&format!("{name}: &{name} [{refs}]\n"));
    }
    run_all(&bomb);
    run_all(&format!("zabbix_export:\n  templates: *j\n{bomb}"));
    run_all(&format!("modules:\n  sensors: *j\n{bomb}"));
    // Alias récursif.
    run_all("a: &a [*a]\n");
    run_all("&a {b: *a}\n");
    // Beaucoup d'alias vers un même nœud.
    let mut many = String::from("base: &b {k: v}\nl:\n");
    for _ in 0..100_000 {
        many.push_str("  - *b\n");
    }
    run_all(&many);
}

#[test]
fn utf8_invalide_et_caracteres_etranges() {
    let mut raw = ZABBIX.as_bytes().to_vec();
    raw.splice(40..40, [0xff, 0xfe, 0xc0, 0x80, 0xed, 0xa0, 0x80]);
    run_all(&String::from_utf8_lossy(&raw));
    run_all("\u{0}\u{1}\u{7f}\u{ffff}\u{202e}");
    run_all("os: \"\u{0}\"\ntext: \u{202e}x\ndiscovery: []\n");
    run_all(&"é".repeat(100_000));
    run_all("zabbix_export: {templates: [{template: \"\\u0000\\ud800\"}]}");
}

#[test]
fn types_inattendus_partout() {
    let values = [
        "null", "true", "1", "-1e999", "'x'", "[]", "[1, [2]]", "{}", "{a: 1}", "[{}]", ".nan",
        ".inf", "-.inf",
    ];
    for v in values {
        let bodies = [
            format!("os: {v}\ntext: {v}\ndiscovery: {v}\n"),
            format!("os: acme\ndiscovery: [{{sysObjectId: {v}, sysDescr: {v}}}]\n"),
            format!("modules: {v}\n"),
            format!("modules:\n  sensors: {v}\n"),
            format!("modules:\n  sensors:\n    temperature: {v}\n"),
            format!("modules:\n  sensors:\n    temperature:\n      data: {v}\n"),
            format!("modules:\n  sensors:\n    temperature:\n      data: [{v}]\n"),
            format!(
                "modules:\n  sensors:\n    state:\n      data: [{{num_oid: {v}, oid: {v}, value: {v}, descr: {v}, states: {v}}}]\n"
            ),
            format!(
                "modules:\n  sensors:\n    state:\n      data: [{{num_oid: .1.3.6.1.4.1.1.0, states: [{v}, {{value: {v}, generic: {v}, descr: {v}}}]}}]\n"
            ),
            format!(
                "modules:\n  sensors:\n    power:\n      data: [{{num_oid: .1.3.6.1.4.1.1.0, divisor: {v}, multiplier: {v}, high_limit: {v}, low_limit: {v}, warn_limit: {v}, low_warn_limit: {v}}}]\n"
            ),
            format!("modules:\n  mempools: {v}\n"),
            format!("modules:\n  mempools:\n    data: {v}\n"),
            format!(
                "modules:\n  mempools:\n    data: [{{total: {v}, used: {v}, free: {v}, precision: {v}, descr: {v}}}]\n"
            ),
            format!(
                "modules:\n  processors:\n    data: [{{oid: {v}, num_oid: {v}, precision: {v}, descr: {v}}}]\n"
            ),
            format!("zabbix_export: {v}\n"),
            format!("zabbix_export:\n  templates: {v}\n"),
            format!("zabbix_export:\n  templates: [{v}]\n"),
            format!(
                "zabbix_export:\n  templates:\n    - template: {v}\n      items: {v}\n      macros: {v}\n      discovery_rules: {v}\n"
            ),
            format!(
                "zabbix_export:\n  templates:\n    - template: t\n      items: [{{name: {v}, key: {v}, type: {v}, snmp_oid: {v}, units: {v}, preprocessing: {v}, triggers: {v}, valuemap: {v}}}]\n"
            ),
            format!(
                "zabbix_export:\n  templates:\n    - template: t\n      items: [{{name: n, type: SNMP_AGENT, snmp_oid: 1.3.6.1.4.1.1.0, key: k, preprocessing: [{{type: MULTIPLIER, parameters: {v}}}, {v}], triggers: [{{expression: {v}, name: {v}, priority: {v}}}]}}]\n"
            ),
            format!(
                "zabbix_export:\n  templates:\n    - template: t\n      discovery_rules: [{{name: {v}, key: {v}, snmp_oid: {v}, item_prototypes: {v}}}]\n"
            ),
            format!("zabbix_export:\n  value_maps: {v}\n  templates: []\n"),
            format!("modules: {{m: {{walk: {v}, metrics: {v}}}}}\n"),
            format!(
                "auths: {v}\nmodules: {{m: {{metrics: [{{name: {v}, oid: {v}, type: {v}, indexes: {v}, lookups: {v}}}]}}}}\n"
            ),
        ];
        for body in &bodies {
            run_text(body);
            check(convert_many(&[body, LIBRENMS_DISCOVERY], &ImportOptions::default()));
        }
    }
    // Telegraf : types inattendus dans le TOML.
    let toml_values = [
        "1",
        "-1",
        "1e999",
        "\"x\"",
        "[]",
        "[1, 2]",
        "{}",
        "{a = 1}",
        "true",
        "nan",
        "inf",
        "-inf",
        "1979-05-27T07:32:00Z",
        "[[1]]",
        "[{a = 1}]",
    ];
    let inputs = [
        "cpu",
        "mem",
        "disk",
        "ping",
        "http_response",
        "net_response",
        "dns_query",
        "x509_cert",
        "snmp",
        "docker",
        "exec",
        "procstat",
        "systemd_units",
        "unknown",
    ];
    let keys = [
        "urls", "url", "interval", "timeout", "address", "servers", "hosts", "name", "port",
        "protocol", "tags", "fields", "agents",
    ];
    for v in toml_values {
        for input in inputs {
            for key in keys {
                run_telegraf(&format!("[[inputs.{input}]]\n  {key} = {v}\n"));
            }
        }
        run_telegraf(&format!("[agent]\n  interval = {v}\n  hostname = {v}\n[[inputs.cpu]]\n"));
        run_telegraf(&format!("agent = {v}\n[[inputs.cpu]]\n"));
        run_telegraf(&format!("inputs = {v}\n"));
        run_telegraf(&format!("[inputs]\ncpu = {v}\n"));
        run_telegraf(&format!("[inputs]\ncpu = [{v}]\n"));
    }
}

#[test]
fn des_milliers_de_capteurs() {
    for n in [1_000, 20_000] {
        let mut text = String::from("modules:\n  sensors:\n    temperature:\n      data:\n");
        for i in 0..n {
            text.push_str(&format!(
                "        - {{num_oid: '.1.3.6.1.4.1.99999.{i}.0', descr: 'S{i}', high_limit: {i}}}\n"
            ));
        }
        if text.len() <= MAX_INPUT_BYTES
            && let Some(c) = run_text(&text)
        {
            assert!(c.report.len() <= 3 * n + 100, "rapport non borné : {}", c.report.len());
        }
        // Mêmes noms partout : les noms de mesure restent uniques ou sont refusés.
        let mut same = String::from("modules:\n  sensors:\n    temperature:\n      data:\n");
        for _ in 0..n {
            same.push_str("        - {num_oid: '.1.3.6.1.4.1.99999.1.0', descr: 'Same'}\n");
        }
        run_text(&same);
    }
    let mut zabbix = String::from(
        "zabbix_export:\n  version: '6.0'\n  templates:\n    - template: t\n      items:\n",
    );
    for i in 0..10_000 {
        zabbix.push_str(&format!(
            "        - {{name: 'I{i}', type: SNMP_AGENT, snmp_oid: '1.3.6.1.4.1.99999.{i}.0', key: 'k{i}'}}\n"
        ));
    }
    run_text(&zabbix);
    let mut conf = String::new();
    for i in 0..20_000 {
        conf.push_str(&format!("[[inputs.ping]]\n  urls = [\"192.0.2.{}\"]\n", i % 250));
    }
    if let Some(import) = run_telegraf(&conf) {
        assert!(import.monitors.len() <= telegraf::MAX_MONITORS);
    }
}

#[test]
fn nombres_absurdes() {
    let numbers = [
        "0",
        "-0",
        "0.0",
        ".nan",
        ".inf",
        "-.inf",
        "NaN",
        "nan",
        "inf",
        "-inf",
        "Infinity",
        "1e308",
        "-1e308",
        "1e-308",
        "5e-324",
        "1e400",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551616",
        "340282366920938463463374607431768211456",
        "0x7fffffff",
        "1_000",
        "'1e308'",
        "'NaN'",
        "'inf'",
        "'-inf'",
        "'0'",
    ];
    for divisor in numbers {
        for multiplier in numbers {
            run_text(&format!(
                "modules:\n  sensors:\n    temperature:\n      data:\n        - {{num_oid: '.1.3.6.1.4.1.99999.1.0', descr: t, divisor: {divisor}, multiplier: {multiplier}, high_limit: {divisor}, low_limit: {multiplier}, warn_limit: {divisor}}}\n"
            ));
        }
        run_text(&librenms(&format!(
            "    state:\n      data:\n        - {{num_oid: '.1.3.6.1.4.1.99999.1.0', descr: s, states: [{{value: {divisor}, generic: {divisor}, descr: x}}, {{value: 1, generic: 1}}]}}\n"
        )));
        run_text(&format!(
            "zabbix_export:\n  version: '6.0'\n  templates:\n    - template: t\n      items:\n        - {{name: n, type: SNMP_AGENT, snmp_oid: 1.3.6.1.4.1.1.0, key: k, preprocessing: [{{type: MULTIPLIER, parameters: ['{divisor}']}}, {{type: SIMPLE_CHANGE}}], triggers: [{{expression: 'last(/t/k)>{divisor}', name: x, priority: HIGH}}]}}\n"
        ));
        for key in ["interval", "timeout"] {
            run_telegraf(&format!(
                "[[inputs.ping]]\n  {key} = {divisor}\n  urls = [\"192.0.2.1\"]\n"
            ));
        }
        run_telegraf(&format!(
            "[agent]\n  interval = \"{divisor}\"\n[[inputs.ping]]\n  urls = [\"192.0.2.1\"]\n"
        ));
    }
}

#[test]
fn l_echelle_ne_produit_jamais_un_nombre_non_fini() {
    for (multiplier, divisor) in
        [("1e308", "1e-308"), ("1e308", "1"), ("1", "1e-320"), ("-1e308", "1e-300")]
    {
        let text = format!(
            "modules:\n  sensors:\n    temperature:\n      data:\n        - {{num_oid: '.1.3.6.1.4.1.99999.1.0', descr: t, divisor: {divisor}, multiplier: {multiplier}}}\n"
        );
        if let Some(c) = run_text(&text) {
            assert!(!c.yaml.contains("inf") && !c.yaml.contains("NaN"), "{}", c.yaml);
        }
    }
}

#[test]
fn oid_avec_des_ordures() {
    let garbage = [
        "",
        ".",
        "..",
        "....",
        ".1.3.6.1.4.1.99999.{{ $index }}.{{ $index }}",
        "{{",
        "}}",
        "{{ $index }}",
        ".1.3.6.1.4.1.99999.{{ $index",
        ".1.3.6.1.4.1.99999.-1.0",
        ".1.3.6.1.4.1.99999.99999999999999999999.0",
        ".1.3.6.1.4.1.99999.0x10.0",
        ".1.3.6.1.4.1.99999. 5.0",
        "1.3.6.1.4.1.99999.1.0\n.1.3.0",
        "'; DROP TABLE x;--",
        "../../etc/passwd",
        "ACME-MIB::acmeTable.0",
        "::",
        "A::B::C::D.0",
        "\u{0}",
        "%s%n",
        "${jndi:ldap://x}",
        "{{ $index }}{{ $index }}{{ $index }}",
        "{{{{{{{{{{",
        "}}}}}}}}}}",
    ];
    let long = format!(".1.3.6.{}.0", "1.".repeat(100_000));
    let long_template = format!(".1.3.6.{}{{{{ $index }}}}", "{{ $x }}".repeat(50_000));
    for oid in garbage.iter().map(|s| s.to_string()).chain([long, long_template]) {
        let quoted = format!("{oid:?}");
        run_text(&librenms(&format!(
            "    temperature:\n      data:\n        - {{num_oid: {quoted}, oid: {quoted}, value: {quoted}, descr: {quoted}}}\n"
        )));
        run_text(&librenms(&format!(
            "    state:\n      data:\n        - {{num_oid: {quoted}, descr: {quoted}, states: [{{value: {quoted}, generic: 1, descr: {quoted}}}]}}\n"
        )));
        run_text(&format!(
            "modules:\n  mempools:\n    data:\n      - {{total: {quoted}, used: {quoted}, free: {quoted}, descr: {quoted}}}\n  processors:\n    data:\n      - {{oid: {quoted}, num_oid: {quoted}}}\n"
        ));
        run_text(&format!(
            "zabbix_export:\n  version: '6.0'\n  templates:\n    - template: t\n      items:\n        - {{name: n, type: SNMP_AGENT, snmp_oid: {quoted}, key: {quoted}}}\n"
        ));
        let options = ImportOptions { sysobjectid: vec![oid.clone()], ..ImportOptions::default() };
        check(convert(LIBRENMS_DISCOVERY, &options));
        let options =
            ImportOptions { id: Some(oid.clone()), label: Some(oid.clone()), sysobjectid: vec![] };
        check(convert(LIBRENMS_DISCOVERY, &options));
        check(convert(ZABBIX, &options));
    }
}

#[test]
fn mini_fuzz_deterministe() {
    // Générateur congruentiel : mêmes mutations à chaque exécution.
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |bound: usize| {
        state =
            state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) as usize) % bound.max(1)
    };
    let seeds = [ZABBIX, LIBRENMS_OS, LIBRENMS_DISCOVERY, TELEGRAF];
    let tokens: [&[u8]; 14] = [
        b"[",
        b"]",
        b"{",
        b"}",
        b"&a ",
        b"*a",
        b"\n",
        b": ",
        b"- ",
        b"-1e999",
        b".nan",
        b"\xff",
        b"{{ $index }}",
        b"<a>",
    ];
    let start = Instant::now();
    for round in 0..1_500 {
        let mut data = seeds[round % seeds.len()].as_bytes().to_vec();
        for _ in 0..=next(6) {
            if data.is_empty() {
                break;
            }
            let at = next(data.len());
            match next(5) {
                0 => data[at] = next(256) as u8,
                1 => {
                    data.remove(at);
                }
                2 => {
                    let token = tokens[next(tokens.len())];
                    data.splice(at..at, token.iter().copied());
                }
                3 => data.truncate(at),
                _ => {
                    let end = (at + next(40)).min(data.len());
                    let chunk = data[at..end].to_vec();
                    data.splice(at..at, chunk);
                }
            }
        }
        run_all(&String::from_utf8_lossy(&data));
    }
    assert!(start.elapsed() < BUDGET * 3, "mini-fuzz trop lent : {:?}", start.elapsed());
}
