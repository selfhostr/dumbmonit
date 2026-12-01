//! Sauvegarde des moniteurs enfants automatiques (migration 0440) : le réglage
//! du parent et les enfants connus, avec leur clé d'origine, reviennent sur une
//! instance neuve par référence ; relire le même lot ne crée rien de plus.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::db::Db;
use dumbmonit_server::db::auto_children::{self as store, NewLink, Rules};

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

async fn target(pool: &Db, name: &str, address: &str, kind: &str) -> i64 {
    db::query_scalar("INSERT INTO targets (name, address, kind) VALUES (?, ?, ?) RETURNING id")
        .bind(name)
        .bind(address)
        .bind(kind)
        .fetch_one(pool)
        .await
        .expect("équipement")
}

#[tokio::test]
async fn the_settings_and_the_known_children_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    // Un premier équipement décale les identifiants : la restauration doit
    // retrouver chacun par sa référence.
    target(&source, "spare", "10.0.0.9", "ping").await;
    let root = target(&source, "pve", "https://10.0.0.2:8006", "proxmox").await;
    let web = target(&source, "web", "10.0.0.50", "ping").await;
    let rules = Rules { exclude: vec!["test-*".into()], grace_days: 3, ..Rules::default() };
    store::save(&source, root, true, &rules).await.expect("réglage");
    let link = NewLink {
        origin_key: "proxmox/cluster=lab/guest/100",
        source_id: Some(root),
        target_id: Some(web),
        item_kind: "vm",
        external_name: "web",
        address: "10.0.0.50",
        adopted: false,
        parent_set: Some(root),
        missing_since: None,
    };
    assert!(store::insert_link(&source, &link).await.expect("enfant"));
    // Le même enfant une seconde fois : refusé par la base, pas d'erreur.
    assert!(!store::insert_link(&source, &link).await.expect("doublon"));
    let dismissed = NewLink {
        origin_key: "proxmox/cluster=lab/guest/101",
        target_id: None,
        external_name: "gone",
        address: "",
        ..link.clone()
    };
    assert!(store::insert_link(&source, &dismissed).await.expect("écarté"));

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.auto_children.settings.len(), 1);
    assert_eq!(exported.auto_children.links.len(), 2);
    assert_eq!(exported.summary().get("auto_children"), Some(&1));

    let (restored, cipher, _other) = instance().await;
    let report = restore(&restored, &cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "auto_children").expect("section");
    assert_eq!(section.created, 3, "{section:?}");

    let pool = restored.db();
    let new_root: i64 = db::query_scalar("SELECT id FROM targets WHERE kind = 'proxmox'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let new_web: i64 = db::query_scalar("SELECT id FROM targets WHERE address = '10.0.0.50'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let settings = store::get(&restored, new_root).await.unwrap().expect("réglage restauré");
    assert!(settings.enabled);
    assert_eq!(settings.rules, rules);
    let links = store::links(&restored).await.unwrap();
    let web_link = links.iter().find(|l| l.origin_key.ends_with("/100")).expect("enfant");
    assert_eq!(web_link.target_id, Some(new_web));
    assert_eq!(web_link.source_id, Some(new_root));
    assert_eq!(web_link.parent_set, Some(new_root));
    assert!(!web_link.adopted);
    let gone = links.iter().find(|l| l.origin_key.ends_with("/101")).expect("écarté");
    assert_eq!(gone.target_id, None);

    // Relire le même lot ne crée rien de plus.
    let again = restore(&restored, &cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "auto_children").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 1, 2), "{section:?}");
    assert_eq!(store::links(&restored).await.unwrap().len(), 2);
}
