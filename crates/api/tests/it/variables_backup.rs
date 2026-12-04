//! Sauvegarde des variables globales et des tables de valeurs : elles partent
//! dans le lot (la valeur d'un secret aussi, le lot étant chiffré par la phrase
//! de passe) et reviennent sur une instance neuve, rechiffrées par sa clé.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::value_maps::{self, Mapping, ValueMap};
use dumbmonit_server::variables::{self, VariableInput};

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

#[tokio::test]
async fn variables_and_value_maps_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    let community = VariableInput {
        name: "SNMP_COMMUNITY".into(),
        description: "Read-only community".into(),
        secret: true,
        value: Some("s3cret-community".into()),
    };
    variables::create(&source, &cipher, &community).await.expect("variable");
    let site =
        VariableInput { name: "SITE".into(), value: Some("paris".into()), ..Default::default() };
    variables::create(&source, &cipher, &site).await.expect("variable");
    let map = ValueMap {
        id: 0,
        name: "UPS status".into(),
        mappings: vec![
            Mapping { value: 1.0, label: "Online".into(), tone: "ok".into() },
            Mapping { value: 2.0, label: "On battery".into(), tone: "warning".into() },
        ],
        metrics: vec!["ups_status".into()],
        updated_at: String::new(),
    }
    .validated()
    .expect("table valide");
    value_maps::create(&source, &map).await.expect("table");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.variables.variables.len(), 2);
    assert_eq!(exported.variables.value_maps.len(), 1);
    assert_eq!(exported.summary().get("variables"), Some(&2));
    assert_eq!(exported.summary().get("value_maps"), Some(&1));
    // Les tables de valeurs ont leur ligne dans la liste des sections.
    let sections = dumbmonit_server::backup::export::sections();
    assert!(sections.contains_key("value_maps"), "{sections:?}");
    assert!(sections.contains_key("variables"));

    let (other, other_cipher, _other_dir) = instance().await;
    let report = restore(&other, &other_cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "variables").expect("section");
    assert_eq!(section.created, 3, "{section:?}");

    // Déchiffrée par la clé de la nouvelle instance.
    let restored = variables::list(&other, &other_cipher).await.expect("lecture");
    let secret = restored.iter().find(|v| v.name == "SNMP_COMMUNITY").expect("variable");
    assert!(secret.secret);
    assert_eq!(secret.value, "s3cret-community");
    assert_eq!(secret.view().value, None, "never shown");
    let maps = value_maps::list(&other).await.expect("lecture");
    assert_eq!(maps[0].metrics, vec!["ups_status"]);
    assert_eq!(maps[0].mappings[1].label, "On battery");

    // Relire le lot remplace sans doubler.
    let again = restore(&other, &other_cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "variables").expect("section");
    assert_eq!((section.created, section.updated), (0, 3), "{section:?}");
    assert_eq!(variables::list(&other, &other_cipher).await.unwrap().len(), 2);
}
