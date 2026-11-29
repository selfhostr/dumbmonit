//! Les deux arborescences de migrations avancent ensemble : au-delà du schéma
//! PostgreSQL de référence, chaque migration SQLite a sa jumelle PostgreSQL,
//! même numéro et même nom, et inversement.

use std::collections::BTreeSet;
use std::path::Path;

use dumbmonit_server::db;

/// `(version, nom)` des fichiers `NNNN_nom.sql` d'un répertoire de migrations.
fn migrations(dir: &str) -> BTreeSet<(i64, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    std::fs::read_dir(&path)
        .unwrap_or_else(|e| panic!("lecture de {}: {e}", path.display()))
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter_map(|file| {
            let stem = file.strip_suffix(".sql")?;
            let (version, name) = stem.split_once('_')?;
            Some((version.parse().ok()?, name.to_string()))
        })
        .collect()
}

#[test]
fn pg_schema_versions_match_sqlite() {
    let sqlite = migrations("../migrations/sqlite");
    let pg = migrations("../migrations/postgres");
    let &(baseline, ref name) = pg.first().expect("au moins le schéma de référence");
    assert_eq!(name, "baseline", "la première migration PostgreSQL est le schéma de référence");
    assert!(
        sqlite.iter().any(|(version, _)| *version == baseline),
        "le schéma de référence {baseline} reprend une version SQLite existante"
    );

    let sqlite_after: BTreeSet<_> = sqlite.iter().filter(|(v, _)| *v > baseline).collect();
    let pg_after: BTreeSet<_> = pg.iter().filter(|(v, _)| *v > baseline).collect();
    let missing_pg: Vec<_> = sqlite_after.difference(&pg_after).collect();
    let missing_sqlite: Vec<_> = pg_after.difference(&sqlite_after).collect();
    assert!(
        missing_pg.is_empty() && missing_sqlite.is_empty(),
        "chaque migration s'écrit deux fois, même numéro et même nom ; \
         sans jumelle PostgreSQL : {missing_pg:?} ; sans jumelle SQLite : {missing_sqlite:?}"
    );

    // Le migrateur embarqué voit les mêmes fichiers que le répertoire.
    let embedded: BTreeSet<i64> = db::MIGRATOR_PG.iter().map(|m| m.version).collect();
    let on_disk: BTreeSet<i64> = pg.iter().map(|(v, _)| *v).collect();
    assert_eq!(embedded, on_disk);
}
