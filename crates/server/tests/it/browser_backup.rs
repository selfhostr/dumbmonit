//! Sauvegarde d'un scénario de navigateur : les étapes (étiquette `steps`) et
//! l'identifiant `web_login` (graine TOTP comprise) reviennent à l'identique ;
//! le dernier passage et sa capture, eux, restent sur l'instance d'origine.

use dumbmonit_proto::Credential;
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::db::Db;
use serde_json::json;

const SECRET: &str = "secret-de-test-suffisamment-long";

async fn instance() -> (Db, dumbmonit_server::crypto::Cipher, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = db::open(&dir.path().join("dumbmonit.db")).await.expect("base");
    let cipher = db::init_cipher(&pool, SECRET).await.expect("clé");
    (pool, cipher, dir)
}

#[tokio::test]
async fn browser_steps_and_web_login_survive_a_backup() {
    let (source, cipher, _dir) = instance().await;
    let steps = json!([
        { "action": "goto", "url": "https://app.example.com/login", "name": "Login" },
        { "action": "fill", "selector": "#user", "value": "{{secret.username}}" },
        { "action": "fill", "selector": "#otp", "value": "{{secret.totp}}" },
        { "action": "assert_url", "contains": "/home" }
    ])
    .to_string();
    let credential = Credential::WebLogin {
        username: "alice".into(),
        password: "pw-de-test".into(),
        totp_secret: "JBSWY3DPEHPK3PXP".into(),
    };
    let tags = [
        ("steps".to_string(), steps.clone()),
        ("timeout_seconds".to_string(), "90".to_string()),
        ("viewport".to_string(), "1920x1080".to_string()),
    ]
    .into_iter()
    .collect();
    let id = db::targets::create(
        &source,
        &cipher,
        &db::targets::TargetInput {
            name: "app login".into(),
            address: "https://app.example.com".into(),
            kind: "browser".into(),
            profile_id: None,
            parent_id: None,
            via_agent: None,
            interval: std::time::Duration::from_secs(300),
            enabled: true,
            tags,
            credential: Some(credential.clone()),
            group_name: String::new(),
        },
    )
    .await
    .expect("cible");
    db::query(
        "INSERT INTO browser_screenshots (target_id, taken_at, step, mime, image)
         VALUES (?, '2026-11-28 10:00:00', 2, 'image/jpeg', ?)",
    )
    .bind(id)
    .bind(vec![0xFF_u8, 0xD8])
    .execute(&source)
    .await
    .expect("capture");

    let exported = collect(&source, &cipher, ExportOptions::default()).await.expect("export");

    let (target, cipher, _other) = instance().await;
    restore(&target, &cipher, &exported, true).await.expect("restauration");
    let restored = db::targets::list(&target, &cipher)
        .await
        .expect("cibles")
        .into_iter()
        .find(|t| t.name == "app login")
        .expect("moniteur restauré");
    assert_eq!(restored.kind, "browser");
    assert_eq!(restored.address, "https://app.example.com");
    assert_eq!(restored.tags.get("steps"), Some(&steps));
    assert_eq!(restored.tags.get("timeout_seconds").map(String::as_str), Some("90"));
    assert_eq!(restored.tags.get("viewport").map(String::as_str), Some("1920x1080"));
    assert_eq!(restored.credential, credential);

    let screenshots: i64 = db::query_scalar("SELECT COUNT(*) FROM browser_screenshots")
        .fetch_one(&target)
        .await
        .expect("comptage");
    assert_eq!(screenshots, 0, "runs and screenshots are not part of a backup");
}
