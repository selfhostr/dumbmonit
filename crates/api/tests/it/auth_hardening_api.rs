//! Tests d'intégration de la passe sécurité d'avant lancement : seau de
//! tentatives par compte (attaque répartie sur de nombreuses adresses),
//! ressaisie du mot de passe avant les gestes sensibles, délai d'inactivité
//! des sessions.

use crate::common;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{Duration, SecondsFormat, Utc};
use common::{NEW_PASSWORD, PASSWORD, TestApp};
use dumbmonit_server::db;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Une requête depuis une adresse donnée, avec un cookie et des en-têtes au choix.
async fn send(
    app: &TestApp,
    method: &str,
    uri: &str,
    body: Option<Value>,
    cookie: Option<&str>,
    peer: Option<&str>,
    headers: &[(&str, &str)],
) -> (StatusCode, Value, Option<String>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie).header("x-requested-with", "DumbMonit");
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let mut request = match body {
        Some(value) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    if let Some(peer) = peer {
        let addr = SocketAddr::new(peer.parse().expect("adresse"), 4242);
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    let response = app.router.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap().to_string());
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), cookie)
}

async fn login_from(app: &TestApp, password: &str, peer: &str) -> (StatusCode, Option<String>) {
    let body = json!({ "username": "admin", "password": password });
    let (status, _, cookie) =
        send(app, "POST", "/api/auth/login", Some(body), None, Some(peer), &[]).await;
    (status, cookie)
}

/// Horodatage SQL d'il y a `minutes` minutes.
fn minutes_ago(minutes: i64) -> String {
    (Utc::now() - Duration::minutes(minutes)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Vieillit la dernière preuve d'identité de toutes les sessions.
async fn age_sign_in(app: &TestApp, minutes: i64) {
    db::query("UPDATE auth_sessions SET created_at = ?, reauth_at = ?")
        .bind(minutes_ago(minutes))
        .bind(minutes_ago(minutes))
        .execute(&*app.db)
        .await
        .expect("sessions vieillies");
}

async fn audit_actions(app: &TestApp, admin: &str) -> Vec<String> {
    let audit = app.get("/api/auth/audit?limit=200", Some(admin)).await;
    assert_eq!(audit.status, StatusCode::OK, "{}", audit.body);
    audit.body.as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap().into()).collect()
}

/// Onze échecs depuis onze adresses : aucun seau d'adresse ne se ferme, mais
/// le compte est ralenti pour toute adresse neuve. L'adresse d'où le
/// propriétaire s'est déjà connecté passe, et un administrateur lève le
/// ralentissement.
#[tokio::test]
async fn a_distributed_attack_slows_the_account_down_but_never_locks_its_owner_out() {
    let app = TestApp::configured().await;
    let (status, home) = login_from(&app, PASSWORD, "192.168.1.10").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let home = home.expect("cookie");

    for i in 0..11 {
        let (status, _) = login_from(&app, "pas-le-bon", &format!("198.51.100.{i}")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "essai {i}");
    }
    let (status, _) = login_from(&app, PASSWORD, "203.0.113.50").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "une adresse neuve est freinée");

    // L'écran des comptes le montre, le journal d'audit aussi.
    let users = app.get("/api/users", Some(&home)).await;
    let admin = users.body.as_array().unwrap().iter().find(|u| u["username"] == "admin").unwrap();
    assert!(admin["sign_in_wait_secs"].as_u64().is_some_and(|secs| secs > 0), "{admin}");
    assert!(audit_actions(&app, &home).await.contains(&"login.throttled".to_string()));

    // Un administrateur lève le ralentissement : l'adresse neuve entre.
    let uri = format!("/api/users/{}/unlock", admin["id"]);
    let (status, _, _) = send(&app, "POST", &uri, None, Some(&home), None, &[]).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(audit_actions(&app, &home).await.contains(&"user.unlocked".to_string()));
    let (status, _) = login_from(&app, PASSWORD, "203.0.113.50").await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Nouvelle vague : le propriétaire entre encore depuis chez lui.
    for i in 0..11 {
        login_from(&app, "pas-le-bon", &format!("198.51.100.{}", 100 + i)).await;
    }
    assert_eq!(login_from(&app, PASSWORD, "198.18.0.1").await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login_from(&app, PASSWORD, "192.168.1.10").await.0, StatusCode::NO_CONTENT);
}

/// Un /64 IPv6 compte comme une seule adresse : changer les 64 bits du bas
/// n'offre pas de seau neuf.
#[tokio::test]
async fn an_ipv6_slash_64_is_one_address() {
    let app = TestApp::configured().await;
    for i in 0..6 {
        let peer = format!("2001:db8:1:2::{:x}", 0x100 + i);
        let body = json!({ "username": "jane", "password": "pas-le-bon" });
        let (status, _, _) =
            send(&app, "POST", "/api/auth/login", Some(body), None, Some(&peer), &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "essai {i}");
    }
    let body = json!({ "username": "admin", "password": PASSWORD });
    let peer = "2001:db8:1:2:ffff::1";
    let (status, _, _) =
        send(&app, "POST", "/api/auth/login", Some(body), None, Some(peer), &[]).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

/// Les gestes sensibles passent sans rien redemander juste après la connexion,
/// puis exigent le mot de passe : 403 `reauth_required`, en-tête
/// `X-DumbMonit-Confirm`, et la confirmation vaut pour la suite.
#[tokio::test]
async fn sensitive_actions_ask_for_the_password_once_the_sign_in_is_old() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let write = || json!({ "name": "ci", "scope": "write" });
    assert_eq!(app.post("/api/tokens", write(), Some(&admin)).await.status, StatusCode::CREATED);

    age_sign_in(&app, 60).await;
    let read = json!({ "name": "grafana", "scope": "read" });
    assert_eq!(app.post("/api/tokens", read, Some(&admin)).await.status, StatusCode::CREATED);
    let boss = || json!({ "username": "boss", "role": "admin", "password": NEW_PASSWORD });
    let backup = json!({ "passphrase": "une phrase de passe bien assez longue" });
    for reply in [
        app.post("/api/tokens", write(), Some(&admin)).await,
        app.post("/api/backup", backup, Some(&admin)).await,
        app.post("/api/users", boss(), Some(&admin)).await,
        app.delete("/api/auth/ldap/config", Some(&admin)).await,
        app.put("/api/agent/updates", json!({ "allow_unsigned": true }), Some(&admin)).await,
    ] {
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
        assert_eq!(reply.body["code"], "reauth_required", "{}", reply.body);
    }
    // Un réglage sans danger ne demande rien.
    let quiet = app.put("/api/agent/updates", json!({ "allow_unsigned": false }), Some(&admin));
    assert_eq!(quiet.await.status, StatusCode::OK);

    // Mot de passe faux : refusé, journalisé.
    let wrong = STANDARD.encode("pas-le-bon");
    let confirm = [("x-dumbmonit-confirm", wrong.as_str())];
    let (status, body, _) =
        send(&app, "POST", "/api/tokens", Some(write()), Some(&admin), None, &confirm).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "reauth_required");
    assert!(audit_actions(&app, &admin).await.contains(&"reauth.failed".to_string()));

    // Le bon : le geste passe, et les suivants aussi pendant quelques minutes.
    let good = STANDARD.encode(PASSWORD);
    let confirm = [("x-dumbmonit-confirm", good.as_str())];
    let (status, body, _) =
        send(&app, "POST", "/api/tokens", Some(write()), Some(&admin), None, &confirm).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(app.post("/api/users", boss(), Some(&admin)).await.status, StatusCode::CREATED);
}

/// Une session inactive depuis plus de douze heures est fermée, même loin de
/// son échéance de trente jours.
#[tokio::test]
async fn a_session_left_idle_closes() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    assert_eq!(app.get("/api/auth/me", Some(&admin)).await.status, StatusCode::OK);

    db::query("UPDATE auth_sessions SET last_seen_at = ?")
        .bind(minutes_ago(13 * 60))
        .execute(&*app.db)
        .await
        .expect("session vieillie");
    assert_eq!(app.get("/api/auth/me", Some(&admin)).await.status, StatusCode::UNAUTHORIZED);
    let left = db::query_scalar::<i64>("SELECT COUNT(*) FROM auth_sessions")
        .fetch_one(&*app.db)
        .await
        .expect("comptage");
    assert_eq!(left, 0, "la session est effacée");
}
