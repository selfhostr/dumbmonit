//! Utilisateurs SNMPv3 du récepteur de traps : la route ne renvoie jamais de
//! mot de passe, refuse ce qui ne tient pas (protocole, longueur, chiffrement
//! sans mot de passe), remet l'ensemble au récepteur à chaque écriture, et la
//! sauvegarde les emporte rechiffrés.

use axum::http::StatusCode;
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::logs::{trap_users, usm};
use serde_json::json;

use crate::common::TestApp;

#[tokio::test]
async fn trap_users_are_managed_without_ever_returning_a_password() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let reply = app
        .post(
            "/api/traps/users",
            json!({
                "name": "switches",
                "auth_protocol": "SHA-256",
                "auth_password": "auth-secret-1",
                "privacy": true,
                "priv_password": "priv-secret-1"
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body[0]["name"], json!("switches"));
    assert_eq!(reply.body[0]["auth_protocol"], json!("sha256"));
    assert_eq!(reply.body[0]["priv_protocol"], json!("aes"));
    let text = reply.body.to_string();
    assert!(!text.contains("auth-secret-1") && !text.contains("priv-secret-1"), "{text}");
    let id = reply.body[0]["id"].as_i64().unwrap();
    // Remis au récepteur sans redémarrage.
    assert!(usm::users().iter().any(|user| user.name == "switches" && user.has_privacy()));

    for (body, why) in [
        (json!({ "name": "a", "auth_protocol": "md5", "auth_password": "long-enough" }), "md5"),
        (json!({ "name": "a", "auth_protocol": "sha", "auth_password": "short" }), "short"),
        (json!({ "name": "a", "auth_protocol": "sha" }), "no password"),
        (
            json!({ "name": "a", "auth_protocol": "sha", "auth_password": "long-enough",
                    "privacy": true }),
            "privacy without password",
        ),
    ] {
        let reply = app.post("/api/traps/users", body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{why}: {}", reply.body);
    }

    // Retirer le chiffrement sans ressaisir le mot de passe d'authentification.
    let reply = app
        .put(
            &format!("/api/traps/users/{id}"),
            json!({ "name": "switches", "auth_protocol": "sha512", "privacy": false }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body[0]["priv_protocol"], json!(""));
    assert_eq!(reply.body[0]["auth_protocol"], json!("sha512"));

    let viewer = app.viewer_cookie(&admin).await;
    assert_eq!(app.get("/api/traps/users", Some(&viewer)).await.status, StatusCode::FORBIDDEN);

    let reply = app.delete(&format!("/api/traps/users/{id}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    let entries = audit.body.as_array().unwrap();
    let actions: Vec<_> = entries.iter().map(|e| e["action"].clone()).collect();
    assert!(actions.contains(&json!("trap_user.created")), "{actions:?}");
    assert!(actions.contains(&json!("trap_user.deleted")), "{actions:?}");
}

#[tokio::test]
async fn trap_users_survive_a_backup() {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    let input = trap_users::TrapUserInput {
        name: "core".into(),
        auth_protocol: "sha".into(),
        auth_password: Some("auth-secret-2".into()),
        privacy: true,
        priv_password: Some("priv-secret-2".into()),
    }
    .validated(true)
    .expect("saisie valide");
    trap_users::create(&pool, &cipher, &input).await.expect("utilisateur");

    let exported = collect(&pool, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.snmp_trap_users.len(), 1);
    assert_eq!(exported.summary().get("snmp_trap_users"), Some(&1));

    let other_dir = tempfile::tempdir().expect("répertoire temporaire");
    let other = crate::common::open_db(&other_dir.path().join("dumbmonit.db")).await;
    let other_cipher =
        db::init_cipher(&other, "une-autre-cle-tout-aussi-longue").await.expect("clé");
    let report = restore(&other, &other_cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "snmp_trap_users").expect("section");
    assert_eq!(section.created, 1, "{section:?}");
    let restored = trap_users::secrets(&other, &other_cipher).await.expect("lecture");
    assert_eq!(restored[0].auth_password, "auth-secret-2");
    assert_eq!(restored[0].priv_password.as_deref(), Some("priv-secret-2"));
}
