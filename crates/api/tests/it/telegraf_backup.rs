//! Sauvegarde de la réception Telegraf : les jetons (empreintes) et la table
//! des hôtes partent dans le lot et reviennent sur une instance neuve, l'hôte
//! rattaché retrouvé par la référence de son équipement.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::db::Db;
use dumbmonit_server::telegraf::{self, HostMapping, Settings, tokens};

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

async fn target(pool: &Db, address: &str) -> i64 {
    db::query_scalar(
        "INSERT INTO targets (name, address, kind, group_name) VALUES (?, ?, 'telegraf', '')
         RETURNING id",
    )
    .bind(address)
    .bind(address)
    .fetch_one(pool)
    .await
    .expect("équipement")
}

#[tokio::test]
async fn tokens_and_host_mappings_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    target(&source, "spare").await;
    let nas = target(&source, "nas").await;
    let (_, secret) = tokens::create(&source, "lab", "admin").await.expect("jeton");
    let settings =
        Settings { hosts: vec![HostMapping { host: "nas-telegraf".into(), target_id: nas }] };
    telegraf::save(&source, &settings).await.expect("réglage");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.telegraf.tokens.len(), 1);
    assert_eq!(exported.telegraf.hosts[0].target, "telegraf|nas");
    assert_eq!(exported.summary().get("telegraf"), Some(&2));
    assert!(!serde_json::to_string(&exported).unwrap().contains(&secret), "jeton en clair");

    let (other, cipher, _other_dir) = instance().await;
    let new_nas = target(&other, "nas").await;
    let report = restore(&other, &cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "telegraf").expect("section");
    assert_eq!((section.created, section.updated), (1, 1), "{section:?}");

    // Le même jeton fonctionne, l'hôte pointe vers le nouvel équipement.
    let found = tokens::authenticate(&other, &secret, None).await.expect("vérification");
    assert_eq!(found.map(|(_, name)| name).as_deref(), Some("lab"));
    let restored = telegraf::load(&other).await.expect("lecture");
    assert_eq!(
        restored.hosts,
        vec![HostMapping { host: "nas-telegraf".into(), target_id: new_nas }]
    );
    assert_eq!(telegraf::resolve(&other, &restored, "NAS-Telegraf").await.unwrap(), Some(new_nas));

    // Relire le lot ne double pas le jeton.
    let again = restore(&other, &cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "telegraf").expect("section");
    assert_eq!(section.created, 0, "{section:?}");
    assert_eq!(tokens::count(&other).await.unwrap(), 1);
}
