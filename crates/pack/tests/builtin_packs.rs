//! Les intégrations livrées sous forme de paquet (`builtin/<id>/`) passent la
//! vérification, sont toutes incorporées au binaire, et leurs fixtures donnent
//! exactement `expected.prom`.
//!
//! `DUMBMONIT_BLESS=1` réécrit les `expected.prom` après un changement voulu.

use std::path::PathBuf;

use dumbmonit_pack::fixture::{self, EXPECTED};
use dumbmonit_pack::{Pack, builtin};

fn reference_dirs() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("builtin");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("répertoire builtin/")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("pack.yaml").is_file())
        .collect();
    dirs.sort();
    dirs
}

#[test]
fn chaque_repertoire_est_incorpore_et_compile() {
    let mut ids: Vec<String> = reference_dirs()
        .iter()
        .map(|dir| dir.file_name().expect("nom").to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let mut embedded: Vec<String> =
        builtin::SOURCES.iter().map(|(id, _)| (*id).to_string()).collect();
    embedded.sort();
    assert_eq!(ids, embedded, "un répertoire builtin/ sans entrée dans builtin::SOURCES");
    assert_eq!(builtin::packs().len(), builtin::SOURCES.len(), "un paquet livré ne compile pas");
    for (id, _) in builtin::SOURCES {
        let pack = builtin::packs().iter().find(|pack| pack.id() == *id).expect("paquet");
        assert!(builtin::is_builtin_kind(pack.kind()), "{id}");
        assert!(!pack.kind().contains('-'), "{id}: type sans tiret, comme les types compilés");
    }
    // Les anciens types compilés gardent leur identifiant : leurs cibles et
    // leurs règles livrées (`meraki_device_offline`…) n'ont rien à changer.
    for kind in ["meraki", "paloalto", "sonicwall", "unifiprotect"] {
        assert!(builtin::is_builtin_kind(kind), "{kind}");
    }
    let meraki = builtin::for_kind("meraki").expect("meraki");
    assert!(meraki.rules().iter().any(|rule| rule.uid == "meraki_device_offline"));
}

#[test]
fn les_paquets_livres_sont_valides_et_rejouent_leurs_fixtures() {
    let dirs = reference_dirs();
    assert_eq!(dirs.len(), 7, "intégrations livrées introuvables : {dirs:?}");
    for dir in dirs {
        let (dir, yaml) = fixture::load(&dir).expect("lecture du paquet");
        let pack = Pack::parse(&yaml).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
        assert!(pack.warnings().is_empty(), "{}: {:?}", dir.display(), pack.warnings());
        assert!(
            !pack.rules().is_empty(),
            "{}: une intégration livrée apporte ses règles",
            dir.display()
        );

        let replay = fixture::replay(&pack, &dir).expect("rejeu des fixtures");
        assert!(replay.notes.is_empty(), "{}: {:?}", dir.display(), replay.notes);
        assert!(!replay.rendered.is_empty(), "{}: aucune mesure extraite", dir.display());

        let expected_path = dir.join(EXPECTED);
        if std::env::var_os("DUMBMONIT_BLESS").is_some() {
            std::fs::write(&expected_path, &replay.rendered).expect("écriture de expected.prom");
        }
        let expected = std::fs::read_to_string(&expected_path).expect("expected.prom");
        let differences = fixture::diff(&expected, &replay.rendered);
        assert!(
            differences.is_empty(),
            "{}: l'extraction a changé (DUMBMONIT_BLESS=1 pour l'accepter)\n{}",
            dir.display(),
            differences.join("\n")
        );

        // Chaque métrique citée par une règle sort bien des fixtures : une règle
        // livrée ne vise pas une série que personne n'a jamais vue.
        for rule in pack.rules() {
            let cited: Vec<&str> =
                pack.metric_names().filter(|name| rule.expr.contains(name)).collect();
            assert!(!cited.is_empty(), "{}: {}", dir.display(), rule.uid);
            for name in cited {
                assert!(
                    replay.rendered.contains(&format!("# TYPE {name} ")),
                    "{}: {} cite {name}, absent des fixtures",
                    dir.display(),
                    rule.uid
                );
            }
        }
    }
}
