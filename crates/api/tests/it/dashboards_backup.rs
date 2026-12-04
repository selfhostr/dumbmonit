//! Sauvegarde des tableaux de bord personnalisés (migration 0400) : ils partent
//! dans le lot, reviennent sur une instance neuve chez le même compte, relire le
//! même lot ne change rien, et un tableau dont le compte manque est signalé.

use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::dashboards::home::{self, Choice};
use dumbmonit_server::dashboards::{Payload, Widget, store, validate};
use dumbmonit_server::db;
use dumbmonit_server::db::Db;
use serde_json::json;

async fn instance() -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher, tempfile::TempDir)
{
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher, dir)
}

async fn account(pool: &Db, username: &str) -> i64 {
    db::query_scalar("INSERT INTO users (username, role) VALUES (?, 'viewer') RETURNING id")
        .bind(username)
        .fetch_one(pool)
        .await
        .expect("compte")
}

fn widgets() -> Vec<Widget> {
    serde_json::from_value(json!([
        { "id": "cpu", "type": "stat", "x": 0, "y": 0, "w": 3, "h": 2,
          "config": { "query": "avg(dumbmonit_cpu_usage_percent)", "unit": "%", "warn": 80 } },
        { "id": "map", "type": "map", "x": 3, "y": 0, "w": 9, "h": 6 }
    ]))
    .expect("widgets")
}

async fn add(pool: &Db, owner: i64, name: &str, shared: bool) -> i64 {
    let payload = Payload { name: name.into(), shared, range_secs: 86_400, widgets: widgets() };
    let draft = validate(payload).expect("tableau valide");
    store::insert(pool, owner, &draft).await.expect("insertion")
}

#[tokio::test]
async fn les_tableaux_survivent_a_une_sauvegarde() {
    let (source, cipher, _dir) = instance().await;
    let marie = account(&source, "marie").await;
    let paul = account(&source, "paul").await;
    add(&source, marie, "Rack", true).await;
    add(&source, paul, "Rack", false).await;

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.dashboards.len(), 2);
    assert_eq!(exported.summary().get("dashboards"), Some(&2));

    // Sur l'instance neuve, les comptes reviennent avec le lot ; un autre
    // compte créé avant décale les identifiants.
    let (target, cipher, _other) = instance().await;
    account(&target, "someone").await;
    let report = restore(&target, &cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "dashboards").expect("section");
    assert_eq!(section.created, 2, "{section:?}");

    let restored = store::all(&target).await.expect("lecture");
    assert_eq!(restored.len(), 2);
    let shared = restored.iter().find(|d| d.owner == "marie").expect("tableau de marie");
    assert!(shared.shared);
    assert_eq!(shared.range_secs, 86_400);
    assert_eq!(shared.widgets.len(), 2);
    assert_eq!(shared.widgets[0].config["warn"], json!(80.0));
    assert!(!restored.iter().find(|d| d.owner == "paul").expect("tableau de paul").shared);

    // Relire le même lot ne change rien.
    let again = restore(&target, &cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "dashboards").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 0, 2), "{section:?}");
}

#[tokio::test]
async fn un_tableau_sans_son_compte_est_ecarte() {
    let (source, cipher, _dir) = instance().await;
    let marie = account(&source, "marie").await;
    add(&source, marie, "Rack", false).await;
    let mut exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    // Un lot dont le compte a été retiré à la main.
    exported.users.clear();

    let (target, cipher, _other) = instance().await;
    let report = restore(&target, &cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "dashboards").expect("section");
    assert_eq!((section.created, section.skipped), (0, 1), "{section:?}");
    assert!(!section.notes.is_empty());
    assert!(store::all(&target).await.expect("lecture").is_empty());
}

async fn choice_of(pool: &Db, username: &str) -> Choice {
    let id: i64 = db::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_one(pool)
        .await
        .expect("compte");
    home::account(pool, id).await.expect("choix")
}

#[tokio::test]
async fn les_pages_d_accueil_survivent_a_une_sauvegarde() {
    let (source, cipher, _dir) = instance().await;
    let marie = account(&source, "marie").await;
    let paul = account(&source, "paul").await;
    let jean = account(&source, "jean").await;
    let shared = add(&source, marie, "Rack", true).await;
    let own = add(&source, paul, "Mine", false).await;
    home::set_instance(&source, Some(shared)).await.expect("accueil de l'instance");
    home::set_account(&source, paul, Choice::Dashboard(own)).await.expect("choix de paul");
    home::set_account(&source, jean, Choice::Overview).await.expect("choix de jean");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    let homes = &exported.dashboard_homes;
    let instance_ref = homes.instance.as_ref().expect("accueil de l'instance");
    assert_eq!((instance_ref.owner.as_str(), instance_ref.name.as_str()), ("marie", "Rack"));
    assert_eq!(homes.accounts.len(), 2);

    // Instance neuve : des identifiants décalés, les choix retrouvés par nom.
    let (target, cipher, _other) = instance().await;
    account(&target, "someone").await;
    let report = restore(&target, &cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "dashboard_homes").expect("section");
    assert_eq!((section.created, section.skipped), (3, 0), "{section:?}");

    let restored = store::all(&target).await.expect("lecture");
    let id_of = |name: &str| restored.iter().find(|d| d.name == name).expect("tableau").id;
    assert_eq!(home::instance(&target).await.expect("instance"), Some(id_of("Rack")));
    assert_eq!(choice_of(&target, "paul").await, Choice::Dashboard(id_of("Mine")));
    assert_eq!(choice_of(&target, "jean").await, Choice::Overview);
    assert_eq!(choice_of(&target, "marie").await, Choice::Inherit);

    // Relire le même lot ne change rien.
    let again = restore(&target, &cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "dashboard_homes").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 0, 3), "{section:?}");
}
