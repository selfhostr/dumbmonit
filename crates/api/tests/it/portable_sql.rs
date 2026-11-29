// Garde-fou du SQL portable (phase 1 du plan PostgreSQL) : le code de
// `crates/server/src` et de `crates/api/src` ne doit plus écrire de SQL propre à
// SQLite pour l'heure, les insertions conditionnelles ou la lecture du dernier
// identifiant.
//
// L'heure se calcule en Rust (`db::now()`, `db::now_iso_z()`, `db::now_iso()`,
// `db::shifted`) et se lie en paramètre ; `INSERT OR IGNORE` devient
// `ON CONFLICT DO NOTHING`, `INSERT OR REPLACE` un `ON CONFLICT (...) DO UPDATE`,
// `last_insert_rowid()` un `RETURNING id`.

use std::path::{Path, PathBuf};

/// Motifs refusés, cherchés sans tenir compte de la casse. Ceux qui finissent
/// par une parenthèse ne comptent que s'ils ne prolongent pas un identifiant :
/// `from_local_datetime(` de chrono n'est pas du SQL.
const FORBIDDEN: &[&str] = &["strftime(", "datetime(", "insert or ", "last_insert_rowid"];

/// Exceptions assumées : (fichier relatif à `src`, motif, justification).
/// La liste doit rester aussi courte que possible ; chaque entrée dit pourquoi
/// le motif ne peut pas encore partir.
const ALLOWED: &[(&str, &str, &str)] = &[];

/// Les migrations SQL sont figées : leur historique ne se réécrit pas.
const SKIPPED_DIR: &str = "db/migrations";

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("lecture du dossier source");
    for entry in entries {
        let path = entry.expect("entrée du dossier source").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Vrai si `pattern` apparaît dans `line` (déjà en minuscules) sans
/// prolonger un identifiant.
fn matches(line: &str, pattern: &str) -> bool {
    line.match_indices(pattern).any(|(index, _)| {
        line[..index].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

/// Sources scannées : la bibliothèque du serveur et l'API, qui en dépend.
fn source_roots() -> [PathBuf; 2] {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    [manifest.join("../server/src"), manifest.join("src")]
}

#[test]
fn no_sqlite_only_sql_outside_allow_list() {
    let mut files = Vec::new();
    for src in source_roots() {
        let mut found = Vec::new();
        rust_files(&src, &mut found);
        files.extend(found.into_iter().map(|file| (src.clone(), file)));
    }
    files.sort();
    assert!(files.len() > 100, "le scan doit couvrir les sources du serveur");

    let mut offences = Vec::new();
    let mut used = vec![false; ALLOWED.len()];
    for (src, file) in &files {
        let relative = file.strip_prefix(src).unwrap().to_string_lossy().replace('\\', "/");
        if relative.starts_with(SKIPPED_DIR) {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("lecture d'un fichier source");
        for (number, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            for pattern in FORBIDDEN {
                if !matches(&lower, pattern) {
                    continue;
                }
                let allowed = ALLOWED
                    .iter()
                    .position(|(path, allowed, _)| *path == relative && allowed == pattern);
                match allowed {
                    Some(index) => used[index] = true,
                    None => offences.push(format!(
                        "{}:{}: `{pattern}` : {}",
                        file.display(),
                        number + 1,
                        line.trim()
                    )),
                }
            }
        }
    }

    assert!(
        offences.is_empty(),
        "SQL propre à SQLite (voir docs/development/postgresql-plan.md, phase 1) :\n{}",
        offences.join("\n")
    );
    let stale: Vec<_> = ALLOWED
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|((path, pattern, _), _)| format!("{path} : {pattern}"))
        .collect();
    assert!(stale.is_empty(), "exceptions devenues inutiles, à retirer : {stale:?}");
}

#[test]
fn identifier_suffix_is_not_a_match() {
    assert!(!matches("tz.from_local_datetime(&naive)", "datetime("));
    assert!(matches("set at = datetime('now')", "datetime("));
    assert!(matches("strftime('%s', 'now')", "strftime("));
}

/// Les aides de `db` écrivent exactement les octets que produisait SQLite.
#[tokio::test]
async fn time_helpers_match_sqlite_formats() {
    use chrono::{TimeZone, Utc};
    use dumbmonit_server::db;

    let dir = tempfile::tempdir().unwrap();
    // Référence : le `strftime` de SQLite lui-même, quel que soit le moteur des tests.
    let pool = db::open(&dir.path().join("t.db")).await.unwrap();
    let at = Utc.with_ymd_and_hms(2024, 5, 1, 12, 34, 56).unwrap();
    let cases = [
        ("%Y-%m-%d %H:%M:%S", db::timestamp(at)),
        ("%Y-%m-%dT%H:%M:%SZ", db::timestamp_iso_z(at)),
        ("%Y-%m-%dT%H:%M:%S", db::timestamp_iso(at)),
        ("%Y-%m-%dT%H:%M:%fZ", db::timestamp_iso_millis_z(at)),
    ];
    for (format, ours) in cases {
        let sqlite: String = db::query_scalar("SELECT strftime(?, '2024-05-01 12:34:56')")
            .bind(format)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(ours, sqlite, "motif {format}");
        assert_eq!(db::parse_timestamp(&ours), Some(at), "relecture de {ours}");
    }
    assert_eq!(db::seconds_since(None), None);
    let earlier = db::timestamp(db::shifted(chrono::TimeDelta::seconds(-90)));
    let elapsed = db::seconds_since(Some(&earlier)).unwrap();
    assert!((90..=92).contains(&elapsed), "{elapsed}");
}
