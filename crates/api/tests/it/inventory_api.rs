//! Fiche d'inventaire : lecture par équipement et globale, historique des
//! changements, export CSV et droits.

use crate::common;

use axum::http::StatusCode;
use common::TestApp;
use dumbmonit_proto::InventoryFact;
use dumbmonit_server::inventory::store;
use serde_json::{Value, json};

async fn lab() -> (TestApp, crate::common::TestDb) {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let config = common::base_config(dir.path());
    let pool = crate::common::open_db(&config.database_path()).await;
    let app = common::build(dir, config, pool.clone()).await;
    app.create_admin().await;
    (app, pool)
}

async fn create_target(app: &TestApp, admin: &str, name: &str, address: &str) -> i64 {
    let body = json!({ "name": name, "address": address, "kind": "dummy" });
    let reply = app.post("/api/targets", body, Some(admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "création : {}", reply.body);
    reply.body["id"].as_i64().expect("id")
}

fn first_read() -> Vec<InventoryFact> {
    vec![
        InventoryFact::new("system", "model", "Model", "PowerEdge R640"),
        InventoryFact::new("system", "serial_number", "Serial number", "ABC1234"),
        InventoryFact::new("firmware", "bios", "BIOS", "2.19.1"),
        InventoryFact::named("disk", "Drive 0", "WD Red · 4 TB · SN WX1"),
    ]
}

fn second_read() -> Vec<InventoryFact> {
    vec![
        InventoryFact::new("system", "model", "Model", "PowerEdge R640"),
        InventoryFact::new("system", "serial_number", "Serial number", "ABC1234"),
        InventoryFact::new("firmware", "bios", "BIOS", "2.20.0"),
        InventoryFact::named("disk", "Drive 0", "WD Red · 4 TB · SN WX2"),
        InventoryFact::named("package", "openssl", "3.0.15"),
    ]
}

fn kinds(body: &Value) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = body["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .map(|c| {
            (c["kind"].as_str().unwrap().to_string(), c["label"].as_str().unwrap().to_string())
        })
        .collect();
    found.sort();
    found
}

#[tokio::test]
async fn la_fiche_garde_la_reference_puis_note_chaque_changement() {
    let (app, pool) = lab().await;
    let admin = app.admin_cookie().await;
    let id = create_target(&app, &admin, "srv-rack", "10.0.0.5").await;

    // Premier relevé : la référence, sans historique.
    let first = store::sync(&pool, id, "probe", &first_read()).await.unwrap();
    assert!(first.baseline);
    assert_eq!(first.changes, 0);
    let sheet = app.get(&format!("/api/targets/{id}/inventory"), Some(&admin)).await;
    assert_eq!(sheet.status, StatusCode::OK, "{}", sheet.body);
    assert_eq!(sheet.body["total"], json!(4));
    assert_eq!(sheet.body["items"][0]["target_name"], json!("srv-rack"));
    assert!(sheet.body["synced_at"].is_string());
    let counts: Vec<(String, i64)> = sheet.body["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["category"].as_str().unwrap().to_string(), c["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        counts,
        vec![("system".to_string(), 2), ("firmware".to_string(), 1), ("disk".to_string(), 1)]
    );
    let none = app.get(&format!("/api/targets/{id}/inventory/changes"), Some(&admin)).await;
    assert_eq!(none.status, StatusCode::OK);
    assert!(none.body["changes"].as_array().unwrap().is_empty());

    // Second relevé : BIOS mis à jour, disque remplacé, paquet ajouté.
    let second = store::sync(&pool, id, "probe", &second_read()).await.unwrap();
    assert!(!second.baseline);
    assert_eq!(second.changes, 3);
    let changes = app.get(&format!("/api/targets/{id}/inventory/changes"), Some(&admin)).await;
    assert_eq!(
        kinds(&changes.body),
        vec![
            ("added".to_string(), "openssl".to_string()),
            ("changed".to_string(), "BIOS".to_string()),
            ("changed".to_string(), "Drive 0".to_string()),
        ]
    );
    let bios = changes.body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["label"] == json!("BIOS"))
        .unwrap();
    assert_eq!(bios["old_value"], json!("2.19.1"));
    assert_eq!(bios["new_value"], json!("2.20.0"));

    // Un disque retiré est noté, et la fiche s'allège.
    store::sync(&pool, id, "probe", &second_read()[..3]).await.unwrap();
    let removed = app.get("/api/inventory/changes?kind=removed", Some(&admin)).await;
    assert_eq!(
        kinds(&removed.body),
        vec![
            ("removed".to_string(), "Drive 0".to_string()),
            ("removed".to_string(), "openssl".to_string())
        ]
    );
    let bad_kind = app.get("/api/inventory/changes?kind=weird", Some(&admin)).await;
    assert_eq!(bad_kind.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn la_vue_globale_se_filtre_et_s_exporte() {
    let (app, pool) = lab().await;
    let admin = app.admin_cookie().await;
    let a = create_target(&app, &admin, "alpha", "10.0.0.1").await;
    let b = create_target(&app, &admin, "bravo", "10.0.0.2").await;
    store::sync(&pool, a, "probe", &first_read()).await.unwrap();
    store::sync(&pool, b, "agent", &[InventoryFact::named("package", "nginx", "1.26")])
        .await
        .unwrap();

    let all = app.get("/api/inventory", Some(&admin)).await;
    assert_eq!(all.body["total"], json!(5));
    assert_eq!(all.body["items"][0]["target_name"], json!("alpha"));

    let disks = app.get("/api/inventory?category=disk", Some(&admin)).await;
    assert_eq!(disks.body["total"], json!(1));
    // Les comptes par catégorie ignorent le filtre de catégorie.
    assert_eq!(disks.body["categories"].as_array().unwrap().len(), 4);

    let search = app.get("/api/inventory?q=NGINX", Some(&admin)).await;
    assert_eq!(search.body["total"], json!(1));
    assert_eq!(search.body["items"][0]["target_id"], json!(b));

    // Le caractère générique d'un LIKE n'est qu'un caractère.
    let wildcard = app.get("/api/inventory?q=%25", Some(&admin)).await;
    assert_eq!(wildcard.body["total"], json!(0));

    let page = app.get("/api/inventory?limit=2&offset=1", Some(&admin)).await;
    assert_eq!(page.body["items"].as_array().unwrap().len(), 2);
    assert_eq!(page.body["total"], json!(5));

    let bad = app.get("/api/inventory?category=bogus", Some(&admin)).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let csv = app.get("/api/inventory/export.csv?category=disk", Some(&admin)).await;
    assert_eq!(csv.status, StatusCode::OK);
}

#[tokio::test]
async fn l_inventaire_a_ses_droits_et_ses_absents() {
    let (app, pool) = lab().await;
    let admin = app.admin_cookie().await;
    let id = create_target(&app, &admin, "alpha", "10.0.0.1").await;
    store::sync(&pool, id, "probe", &first_read()).await.unwrap();

    let missing = app.get("/api/targets/9999/inventory", Some(&admin)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let anonymous = app.get("/api/inventory", None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);

    let viewer = app.viewer_cookie(&admin).await;
    let read = app.get("/api/inventory", Some(&viewer)).await;
    assert_eq!(read.status, StatusCode::OK);
    let refused = app.post("/api/inventory/refresh", json!({}), Some(&viewer)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let accepted = app.post("/api/inventory/refresh", json!({}), Some(&admin)).await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn supprimer_l_equipement_efface_sa_fiche_et_son_historique() {
    let (app, pool) = lab().await;
    let admin = app.admin_cookie().await;
    let id = create_target(&app, &admin, "alpha", "10.0.0.1").await;
    store::sync(&pool, id, "probe", &first_read()).await.unwrap();
    store::sync(&pool, id, "probe", &second_read()).await.unwrap();
    let gone = app.delete(&format!("/api/targets/{id}"), Some(&admin)).await;
    assert!(gone.status.is_success(), "{}", gone.body);
    let all = app.get("/api/inventory", Some(&admin)).await;
    assert_eq!(all.body["total"], json!(0));
    let changes = app.get("/api/inventory/changes", Some(&admin)).await;
    assert!(changes.body["changes"].as_array().unwrap().is_empty());
}
