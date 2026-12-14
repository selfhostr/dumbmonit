//! Robustesse de l'import Telegraf face à des entrées hostiles ou malformées :
//! chaque cas doit rendre une erreur propre ou un résultat borné, sans panique,
//! sans allocation sans limite et vite. Les fichiers sont écrits pour ces tests
//! (équipement fictif).

use std::time::{Duration, Instant};

use dumbmonit_pack::import::MAX_INPUT_BYTES;
use dumbmonit_pack::import::telegraf;

/// Délai généreux : un cas sain tient en quelques millisecondes.
const BUDGET: Duration = Duration::from_secs(10);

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

fn run_telegraf(text: &str) -> Option<telegraf::TelegrafImport> {
    let start = Instant::now();
    let result = telegraf::convert(text).ok();
    assert!(start.elapsed() < BUDGET, "conversion trop lente : {:?}", start.elapsed());
    result
}

#[test]
fn le_fichier_sain_convertit() {
    assert!(run_telegraf(TELEGRAF).is_some());
}

#[test]
fn entrees_vides_ou_triviales() {
    for text in [
        "", " ", "\n\n", "\u{feff}", "---", "null", "~", "[]", "{}", "42", "\"x\"", "<", "<a/>",
        "[[", "=",
    ] {
        run_telegraf(text);
    }
}

#[test]
fn juste_au_dessus_de_la_limite_est_refuse() {
    let big = "a".repeat(MAX_INPUT_BYTES + 1);
    assert!(telegraf::convert(&big).is_err());
}

#[test]
fn juste_a_la_limite_reste_borne() {
    let pad = "#".repeat(MAX_INPUT_BYTES - TELEGRAF.len() - 1);
    run_telegraf(&format!("{pad}\n{TELEGRAF}"));
    run_telegraf(&"a".repeat(MAX_INPUT_BYTES));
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
fn utf8_invalide_et_caracteres_etranges() {
    let mut raw = TELEGRAF.as_bytes().to_vec();
    raw.splice(20..20, [0xff, 0xfe, 0xc0, 0x80, 0xed, 0xa0, 0x80]);
    run_telegraf(&String::from_utf8_lossy(&raw));
    run_telegraf("\u{0}\u{1}\u{7f}\u{ffff}\u{202e}");
    run_telegraf(&"é".repeat(100_000));
}

#[test]
fn types_inattendus_partout() {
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
fn des_milliers_d_entrees() {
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
        "nan",
        "inf",
        "-inf",
        "1e308",
        "-1e308",
        "1e-308",
        "5e-324",
        "1e400",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551616",
        "0x7fffffff",
        "1_000",
        "'1e308'",
        "'NaN'",
        "'0'",
    ];
    for number in numbers {
        for key in ["interval", "timeout"] {
            run_telegraf(&format!(
                "[[inputs.ping]]\n  {key} = {number}\n  urls = [\"192.0.2.1\"]\n"
            ));
        }
        run_telegraf(&format!(
            "[agent]\n  interval = \"{number}\"\n[[inputs.ping]]\n  urls = [\"192.0.2.1\"]\n"
        ));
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
    let tokens: [&[u8]; 12] = [
        b"[",
        b"]",
        b"{",
        b"}",
        b"[[",
        b"]]",
        b"\n",
        b" = ",
        b"\"",
        b"-1e999",
        b"nan",
        b"\xff",
    ];
    let start = Instant::now();
    for _ in 0..1_500 {
        let mut data = TELEGRAF.as_bytes().to_vec();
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
        run_telegraf(&String::from_utf8_lossy(&data));
    }
    assert!(start.elapsed() < BUDGET * 3, "mini-fuzz trop lent : {:?}", start.elapsed());
}
