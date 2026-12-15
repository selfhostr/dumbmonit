//! Application mobile : appairage par code à usage unique, clé d'appareil
//! (`Authorization: Bearer dmd_…`), session `mobile` qui glisse, révocation,
//! limites de la clé (gestion des comptes et des jetons, cookie dans la même
//! requête, 300 appels par minute), notifications natives liées à la session,
//! et identifiant stable du serveur (réponse de l'appairage, sauvegarde).

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Duration, SecondsFormat, Utc};
use http_body_util::BodyExt;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{self, TestApp};
use dumbmonit_server::auth::{device_key, session};
use dumbmonit_server::backup::{ExportOptions, collect, restore};
use dumbmonit_server::db;

const PAIRING: &str = "/api/auth/mobile/pairing";
const COMPLETE: &str = "/api/auth/mobile/complete";
const APP_AGENT: &str = "DumbMonitApp/0.24.1 (Android 15; Pixel 8)";

/// Réponse dépouillée : statut, corps, en-têtes utiles.
struct Answer {
    status: StatusCode,
    body: Value,
    set_cookie: Option<String>,
    headers: HashMap<String, String>,
}

async fn send(app: &TestApp, request: Request<Body>) -> Answer {
    let response = app.router.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let headers: HashMap<String, String> = response
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
        .collect();
    let set_cookie = headers.get("set-cookie").cloned();
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Answer { status, body, set_cookie, headers }
}

/// Appel de l'application : la clé d'appareil, sans cookie ni en-tête
/// anti-CSRF (sauf `cookie`, pour vérifier le refus du mélange).
async fn call(
    app: &TestApp,
    method: &str,
    uri: &str,
    key: &str,
    body: Option<Value>,
    cookie: Option<&str>,
) -> Answer {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::USER_AGENT, APP_AGENT);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    let request = match body {
        Some(value) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    send(app, request).await
}

/// Demande un lien d'appairage depuis une session de navigateur ; rend ses
/// paramètres.
async fn pair_link(app: &TestApp, cookie: &str) -> HashMap<String, String> {
    let reply =
        app.post(PAIRING, json!({ "base_url": "https://dumbmonit.lan:8080/" }), Some(cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["expires_in"], json!(120));
    let link = reply.body["link"].as_str().expect("lien");
    assert!(link.starts_with("dumbmonit://pair?"), "{link}");
    let url = reqwest::Url::parse(link).expect("lien lisible");
    url.query_pairs().into_owned().collect()
}

/// `POST /api/auth/mobile/complete` comme le fait l'application native : sans
/// cookie ni en-tête anti-CSRF.
async fn complete(app: &TestApp, body: Value, csrf: bool) -> Answer {
    let mut builder = Request::builder()
        .method("POST")
        .uri(COMPLETE)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, APP_AGENT);
    if csrf {
        builder = builder.header("x-requested-with", "DumbMonit");
    }
    send(app, builder.body(Body::from(body.to_string())).unwrap()).await
}

/// Appaire l'application du compte de `cookie` en mode clé ; rend la réponse.
async fn pair_token(app: &TestApp, cookie: &str) -> Value {
    let params = pair_link(app, cookie).await;
    let body = json!({ "code": params["c"], "device_name": "Pixel 8", "mode": "token" });
    let paired = complete(app, body, false).await;
    assert_eq!(paired.status, StatusCode::OK, "{}", paired.body);
    paired.body
}

fn key_of(paired: &Value) -> String {
    paired["token"].as_str().expect("clé d'appareil").to_string()
}

/// Abonnement natif plausible : une vraie clé P-256 et un secret de 16 octets.
fn native_push(endpoint: &str) -> Value {
    let secret = p256::SecretKey::from_slice(&[9u8; 32]).expect("valid scalar");
    let public = secret.public_key().to_encoded_point(false);
    json!({
        "platform": "android",
        "relay_endpoint": endpoint,
        "p256dh": URL_SAFE_NO_PAD.encode(public.as_bytes()),
        "auth": URL_SAFE_NO_PAD.encode([4u8; 16]),
    })
}

#[tokio::test]
async fn a_pairing_code_gives_a_device_key_of_its_account_once() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let params = pair_link(&app, &admin).await;
    assert_eq!(params["u"], "https://dumbmonit.lan:8080");
    // Pas de certificat autosigné servi par l'instance de test : rien à épingler.
    assert_eq!(params["p"], "");
    let code = params["c"].clone();
    assert_eq!(code.len(), 22, "128 bits en base64url : {code}");

    let body = json!({ "code": code, "device_name": "Pixel 8", "mode": "token" });
    let paired = complete(&app, body.clone(), false).await;
    assert_eq!(paired.status, StatusCode::OK, "{}", paired.body);
    assert!(paired.set_cookie.is_none(), "no cookie in token mode");
    assert_eq!(paired.headers.get("cache-control").map(String::as_str), Some("no-store"));
    let key = key_of(&paired.body);
    assert!(key.starts_with("dmd_"), "{key}");
    let session_id = paired.body["session_id"].as_str().expect("session").to_string();
    assert!(key.starts_with(&format!("dmd_{session_id}.")), "{key}");
    let server_id = paired.body["server_id"].as_str().expect("server_id");
    assert!(dumbmonit_server::server_id::is_valid(server_id), "{server_id}");
    assert_eq!(paired.body["user"]["username"], json!("admin"));
    assert_eq!(paired.body["idle_days"], json!(session::mobile_lifetime_days()));

    // La clé ouvre le compte, sans cookie ni en-tête anti-CSRF.
    let me = call(&app, "GET", "/api/auth/me", &key, None, None).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["username"], json!("admin"));
    assert_eq!(
        me.headers.get("ratelimit-limit").map(String::as_str),
        Some(device_key::RATE_LIMIT_PER_MINUTE.to_string().as_str())
    );

    // Usage unique.
    let again = complete(&app, body, false).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.body);
    assert!(again.body["error"].as_str().unwrap().contains("Settings"), "{}", again.body);

    // Dans « mes sessions » : l'application, sous le nom de l'appareil.
    let list = app.get("/api/auth/sessions", Some(&admin)).await;
    let list = list.body.as_array().expect("sessions").clone();
    let mobile: Vec<&Value> = list.iter().filter(|s| s["via"] == json!("mobile")).collect();
    assert_eq!(mobile.len(), 1, "{list:?}");
    assert_eq!(mobile[0]["id"], json!(session_id));
    assert_eq!(mobile[0]["device_name"], json!("Pixel 8"));
    assert_eq!(mobile[0]["credential"], json!("device_key"));
    assert_eq!(mobile[0]["browser"], json!("DumbMonit app"));
    let laptop = list.iter().find(|s| s["current"] == json!(true)).expect("session courante");
    assert_eq!(laptop["device_name"], Value::Null);
    assert_eq!(laptop["credential"], json!("cookie"));

    // La base ne garde que l'empreinte : le secret n'y figure nulle part.
    let secret = key.split_once('.').expect("secret").1;
    let stored: Vec<u8> = db::query_scalar("SELECT token_hash FROM auth_sessions WHERE id = ?")
        .bind(&session_id)
        .fetch_one(&*app.db)
        .await
        .expect("session");
    assert_ne!(stored, secret.as_bytes());
    assert_eq!(stored.len(), 32);

    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    let actions: Vec<&str> =
        audit.body.as_array().unwrap().iter().filter_map(|e| e["action"].as_str()).collect();
    assert!(actions.contains(&"mobile.paired"), "{actions:?}");
    assert!(actions.contains(&"mobile.pair_failed"), "{actions:?}");
}

#[tokio::test]
async fn the_older_app_still_gets_a_cookie_without_token_mode() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let params = pair_link(&app, &admin).await;
    let body = json!({ "code": params["c"], "device_name": "Pixel 8" });

    // Le cookie exige la preuve d'origine, refusée avant que le code ne soit lu.
    let refused = complete(&app, body.clone(), false).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

    let paired = complete(&app, body, true).await;
    assert_eq!(paired.status, StatusCode::NO_CONTENT, "{}", paired.body);
    let set_cookie = paired.set_cookie.expect("cookie posé");
    let max_age = format!("Max-Age={}", session::mobile_lifetime_days() * 86_400);
    assert!(set_cookie.contains(&max_age), "{set_cookie}");
    let phone = set_cookie.split(';').next().unwrap().to_string();
    let me = app.get("/api/auth/me", Some(&phone)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);

    // Un mode inconnu est refusé, et le code n'est pas consommé pour autant.
    let params = pair_link(&app, &admin).await;
    let odd = complete(&app, json!({ "code": params["c"], "mode": "jwt" }), false).await;
    assert_eq!(odd.status, StatusCode::BAD_REQUEST, "{}", odd.body);
    let body = json!({ "code": params["c"], "mode": "token" });
    assert_eq!(complete(&app, body, false).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_device_key_never_travels_with_a_cookie_nor_as_one() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = key_of(&pair_token(&app, &admin).await);

    // Clé et cookie dans la même requête : refusé, même si les deux sont bons.
    let mixed = call(&app, "GET", "/api/auth/me", &key, None, Some(&admin)).await;
    assert_eq!(mixed.status, StatusCode::UNAUTHORIZED, "{}", mixed.body);

    // La clé présentée comme cookie n'ouvre rien : elle aurait les droits
    // entiers d'une session de navigateur.
    let as_cookie = format!("__Host-dumbmonit_session={}", key.trim_start_matches("dmd_"));
    let reply = app.get("/api/auth/me", Some(&as_cookie)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);

    // Un cookie de navigateur présenté comme clé d'appareil non plus.
    let cookie_value = admin.split_once('=').expect("cookie").1;
    let fake = format!("dmd_{cookie_value}");
    let reply = call(&app, "GET", "/api/auth/me", &fake, None, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);

    // Une clé fausse ou mal formée.
    for bad in ["dmd_", "dmd_abc", "dmd_abc.def"] {
        let reply = call(&app, "GET", "/api/auth/me", bad, None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{bad}: {}", reply.body);
    }
}

#[tokio::test]
async fn a_device_key_keeps_the_account_rights_except_account_and_token_management() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = key_of(&pair_token(&app, &admin).await);

    let allowed = [
        ("GET", "/api/targets", None),
        ("GET", "/api/alerts", None),
        ("GET", "/api/auth/sessions", None),
        ("GET", "/api/teams", None),
    ];
    for (method, uri, body) in allowed {
        let reply = call(&app, method, uri, &key, body, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{method} {uri}: {}", reply.body);
    }

    let denied = [
        ("GET", "/api/users", None),
        ("POST", "/api/users", Some(json!({ "username": "x", "role": "viewer" }))),
        ("GET", "/api/tokens", None),
        ("POST", "/api/tokens", Some(json!({ "name": "from-phone" }))),
        ("POST", "/api/auth/password", Some(json!({ "current": "a", "new": "b" }))),
        ("POST", "/api/auth/mobile/pairing", Some(json!({ "base_url": "https://x.lan" }))),
        ("POST", "/api/auth/sessions/revoke-others", None),
        ("POST", "/api/auth/logout", None),
        ("GET", "/api/auth/audit", None),
        ("POST", "/api/teams", Some(json!({ "name": "ops" }))),
    ];
    for (method, uri, body) in denied {
        let reply = call(&app, method, uri, &key, body, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}: {}", reply.body);
    }

    // Les écritures du compte passent, sans en-tête anti-CSRF : une
    // maintenance (« faire taire ») et un acquittement.
    let silence = json!({
        "name": "From the phone",
        "matchers": { "host": "nas" },
        "schedule": {
            "kind": "once",
            "starts_at": "2026-01-01T00:00:00Z",
            "ends_at": "2099-01-01T02:00:00Z"
        }
    });
    let muted = call(&app, "POST", "/api/alerts/silences", &key, Some(silence), None).await;
    assert_eq!(muted.status, StatusCode::CREATED, "{}", muted.body);
    // Alerte inconnue : la garde a laissé passer, le gestionnaire répond 404.
    let ack = call(&app, "POST", "/api/alerts/nope/ack", &key, None, None).await;
    assert_eq!(ack.status, StatusCode::NOT_FOUND, "{}", ack.body);
}

#[tokio::test]
async fn a_viewer_device_key_stays_a_viewer() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    let paired = pair_token(&app, &viewer).await;
    assert_eq!(paired["user"]["username"], json!("viewer"));
    let key = key_of(&paired);

    let reads = call(&app, "GET", "/api/targets", &key, None, None).await;
    assert_eq!(reads.status, StatusCode::OK, "{}", reads.body);
    let ack = call(&app, "POST", "/api/alerts/nope/ack", &key, None, None).await;
    assert_eq!(ack.status, StatusCode::FORBIDDEN, "{}", ack.body);
    let target = json!({ "name": "x", "address": "10.0.0.9", "kind": "dummy" });
    let write = call(&app, "POST", "/api/targets", &key, Some(target), None).await;
    assert_eq!(write.status, StatusCode::FORBIDDEN, "{}", write.body);
}

#[tokio::test]
async fn the_app_signs_out_and_a_browser_can_revoke_it() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    // L'application se déconnecte elle-même.
    let key = key_of(&pair_token(&app, &admin).await);
    let out = call(&app, "DELETE", "/api/auth/mobile/session", &key, None, None).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT, "{}", out.body);
    assert!(out.set_cookie.is_none());
    let after = call(&app, "GET", "/api/auth/me", &key, None, None).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED, "{}", after.body);

    // Révoquée depuis l'ordinateur, comme toute session.
    let paired = pair_token(&app, &admin).await;
    let key = key_of(&paired);
    let id = paired["session_id"].as_str().unwrap();
    let revoked = app.delete(&format!("/api/auth/sessions/{id}"), Some(&admin)).await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT, "{}", revoked.body);
    let after = call(&app, "GET", "/api/auth/me", &key, None, None).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED, "{}", after.body);

    // La route de déconnexion de l'application n'est pas celle d'un navigateur.
    let browser = app.delete("/api/auth/mobile/session", Some(&admin)).await;
    assert_eq!(browser.status, StatusCode::FORBIDDEN, "{}", browser.body);

    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    let actions: Vec<&str> =
        audit.body.as_array().unwrap().iter().filter_map(|e| e["action"].as_str()).collect();
    assert!(actions.contains(&"mobile.signed_out"), "{actions:?}");
}

/// Un téléphone n'a personne pour retaper un mot de passe : tant qu'il sert,
/// sa session repart pour le délai entier, et le délai d'inactivité des
/// sessions de navigateur ne la ferme pas.
#[tokio::test]
async fn a_device_key_session_slides_while_it_is_used() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let paired = pair_token(&app, &admin).await;
    let key = key_of(&paired);
    let id = paired["session_id"].as_str().unwrap().to_string();

    let at = |delta: Duration| (Utc::now() + delta).to_rfc3339_opts(SecondsFormat::Millis, true);
    db::query("UPDATE auth_sessions SET last_seen_at = ?, expires_at = ? WHERE id = ?")
        .bind(at(Duration::days(-3)))
        .bind(at(Duration::days(1)))
        .bind(&id)
        .execute(&*app.db)
        .await
        .expect("session vieillie");

    let reply = call(&app, "GET", "/api/auth/me", &key, None, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.set_cookie.is_none(), "a device key never gets a cookie");
    let raw: String = db::query_scalar("SELECT expires_at FROM auth_sessions WHERE id = ?")
        .bind(&id)
        .fetch_one(&*app.db)
        .await
        .expect("session");
    let expires = chrono::DateTime::parse_from_rfc3339(&raw).expect("date").with_timezone(&Utc);
    let left = expires - Utc::now();
    assert!(left > Duration::days(session::mobile_lifetime_days()) - Duration::hours(1), "{left}");
}

#[tokio::test]
async fn a_device_key_is_limited_to_300_calls_a_minute() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = key_of(&pair_token(&app, &admin).await);

    for n in 0..device_key::RATE_LIMIT_PER_MINUTE {
        let reply = call(&app, "GET", "/api/auth/me", &key, None, None).await;
        assert_eq!(reply.status, StatusCode::OK, "call {n}: {}", reply.body);
    }
    let blocked = call(&app, "GET", "/api/auth/me", &key, None, None).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS, "{}", blocked.body);
    assert!(blocked.headers.contains_key("retry-after"), "{:?}", blocked.headers);
    assert_eq!(blocked.headers.get("ratelimit-remaining").map(String::as_str), Some("0"));

    // Une autre clé du même compte, et le navigateur, ne sont pas touchés.
    let other = key_of(&pair_token(&app, &admin).await);
    assert_eq!(call(&app, "GET", "/api/auth/me", &other, None, None).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/me", Some(&admin)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn native_push_belongs_to_the_mobile_session_and_leaves_with_it() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = key_of(&pair_token(&app, &admin).await);
    let relay = "https://push.example.invalid/v1/phone-1";

    let none = call(&app, "GET", "/api/auth/mobile/push", &key, None, None).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND, "{}", none.body);

    let saved =
        call(&app, "POST", "/api/auth/mobile/push", &key, Some(native_push(relay)), None).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.body);
    assert_eq!(saved.body["platform"], json!("android"));
    assert_eq!(saved.body["device"], json!("Pixel 8 (Android app)"));
    assert_eq!(saved.body["push_service"], json!("push.example.invalid"));

    // Le compte voit l'appareil parmi ses abonnements Web Push.
    let overview = app.get("/api/webpush", Some(&admin)).await;
    assert_eq!(overview.body["devices"].as_array().unwrap().len(), 1, "{}", overview.body);

    // Réenregistrer remplace : toujours un seul abonnement pour la session.
    let moved = "https://push.example.invalid/v1/phone-1-renewed";
    let again =
        call(&app, "POST", "/api/auth/mobile/push", &key, Some(native_push(moved)), None).await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    let overview = app.get("/api/webpush", Some(&admin)).await;
    assert_eq!(overview.body["devices"].as_array().unwrap().len(), 1, "{}", overview.body);

    // Contrôles : plateforme, adresse privée, clés.
    let mut bad = native_push(relay);
    bad["platform"] = json!("windows");
    let reply = call(&app, "POST", "/api/auth/mobile/push", &key, Some(bad), None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let private = native_push("https://10.0.0.1/push");
    let reply = call(&app, "POST", "/api/auth/mobile/push", &key, Some(private), None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let mut short = native_push(relay);
    short["auth"] = json!(URL_SAFE_NO_PAD.encode([1u8; 8]));
    let reply = call(&app, "POST", "/api/auth/mobile/push", &key, Some(short), None).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);

    // Un navigateur n'a pas d'abonnement natif à enregistrer.
    let browser = app.post("/api/auth/mobile/push", native_push(relay), Some(&admin)).await;
    assert_eq!(browser.status, StatusCode::FORBIDDEN, "{}", browser.body);

    // La déconnexion de l'application emporte son abonnement.
    let out = call(&app, "DELETE", "/api/auth/mobile/session", &key, None, None).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT, "{}", out.body);
    let overview = app.get("/api/webpush", Some(&admin)).await;
    assert_eq!(overview.body["devices"], json!([]), "{}", overview.body);

    // Couper les notifications garde la session ouverte.
    let key = key_of(&pair_token(&app, &admin).await);
    let saved =
        call(&app, "POST", "/api/auth/mobile/push", &key, Some(native_push(relay)), None).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.body);
    let removed = call(&app, "DELETE", "/api/auth/mobile/push", &key, None, None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.body);
    assert_eq!(call(&app, "GET", "/api/auth/me", &key, None, None).await.status, StatusCode::OK);
}

#[tokio::test]
async fn wrong_codes_are_rate_limited_per_address() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let params = pair_link(&app, &admin).await;

    let wrong = json!({ "code": "AAAAAAAAAAAAAAAAAAAAAA", "mode": "token" });
    for _ in 0..6 {
        let reply = complete(&app, wrong.clone(), false).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    }
    let blocked = complete(&app, wrong, false).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS, "{}", blocked.body);
    // Bloqué, même un bon code attend : il n'est pas lu, donc pas consommé.
    let valid = complete(&app, json!({ "code": params["c"], "mode": "token" }), false).await;
    assert_eq!(valid.status, StatusCode::TOO_MANY_REQUESTS, "{}", valid.body);

    // La connexion par mot de passe, elle, a son propre compteur.
    assert_eq!(app.login_as("admin", common::PASSWORD).await.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn pairing_needs_a_browser_session_and_a_sound_address() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let anonymous = app.post(PAIRING, json!({ "base_url": "https://dumbmonit.lan" }), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED, "{}", anonymous.body);

    for bad in ["", "dumbmonit.lan", "ftp://dumbmonit.lan", "https://u:p@dumbmonit.lan"] {
        let reply = app.post(PAIRING, json!({ "base_url": bad }), Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}: {}", reply.body);
    }

    // Une adresse `http://` du réseau local est acceptée, sans épingle.
    let reply =
        app.post(PAIRING, json!({ "base_url": "http://10.0.0.5:8080" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Un nouveau code du même compte annule le précédent.
    let first = pair_link(&app, &admin).await;
    let second = pair_link(&app, &admin).await;
    let reply = complete(&app, json!({ "code": first["c"], "mode": "token" }), false).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    let reply = complete(&app, json!({ "code": second["c"], "mode": "token" }), false).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Les jetons d'API n'appairent rien.
    let token = app.post("/api/tokens", json!({ "name": "script" }), Some(&admin)).await;
    assert_eq!(token.status, StatusCode::CREATED, "{}", token.body);
    let secret = token.body["secret"].as_str().expect("secret du jeton");
    let request = Request::builder()
        .method("POST")
        .uri(PAIRING)
        .header(header::AUTHORIZATION, format!("Bearer {secret}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "base_url": "https://dumbmonit.lan" }).to_string()))
        .unwrap();
    assert_eq!(send(&app, request).await.status, StatusCode::FORBIDDEN);
}

/// L'identifiant du serveur est stable, partagé par l'appairage et les
/// notifications, et voyage dans la sauvegarde.
#[tokio::test]
async fn the_server_id_is_stable_and_survives_a_backup() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let first = pair_token(&app, &admin).await;
    let second = pair_token(&app, &admin).await;
    assert_eq!(first["server_id"], second["server_id"]);
    let id = first["server_id"].as_str().unwrap().to_string();
    assert_eq!(dumbmonit_server::server_id::get_or_create(&app.db).await.unwrap(), id);

    let cipher = db::init_cipher(&app.db, "secret-de-test-suffisamment-long").await.expect("clé");
    let exported = collect(&app.db, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(exported.server_id.as_deref(), Some(id.as_str()));
    assert!(dumbmonit_server::backup::export::sections().contains_key("server_id"));

    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let other = common::open_db(&dir.path().join("dumbmonit.db")).await;
    let other_cipher =
        db::init_cipher(&other, "secret-de-test-suffisamment-long").await.expect("clé");
    let fresh = dumbmonit_server::server_id::get_or_create(&other).await.unwrap();
    assert_ne!(fresh, id);
    let report = restore(&other, &other_cipher, &exported, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "server_id").expect("section");
    assert_eq!(section.updated, 1, "{section:?}");
    assert_eq!(dumbmonit_server::server_id::get_or_create(&other).await.unwrap(), id);

    // Relire le lot ne change rien.
    let again = restore(&other, &other_cipher, &exported, true).await.expect("relecture");
    let section = again.sections.iter().find(|s| s.section == "server_id").expect("section");
    assert_eq!((section.created, section.updated, section.skipped), (0, 0, 1), "{section:?}");
}

/// Une clé d'appareil ne satisfait jamais la ressaisie des gestes sensibles :
/// ni juste après l'appairage (qui n'est pas une connexion), ni avec le mot de
/// passe dans `X-DumbMonit-Confirm`, ni plus tard dans sa vie.
#[tokio::test]
async fn a_device_key_never_passes_the_step_up() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = key_of(&pair_token(&app, &admin).await);

    let unsigned = || json!({ "allow_unsigned": true });
    let backup = || json!({ "passphrase": "une phrase de passe bien assez longue" });
    let good = base64::engine::general_purpose::STANDARD.encode(common::PASSWORD);

    // Appairage à l'instant : pas une preuve d'identité.
    let sensitive = [("PUT", "/api/agent/updates", unsigned()), ("POST", "/api/backup", backup())];
    for (method, uri, body) in sensitive {
        let reply = call(&app, method, uri, &key, Some(body.clone()), None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}: {}", reply.body);
        assert_ne!(reply.body["code"], json!("reauth_required"), "{}", reply.body);

        // Le bon mot de passe ressaisi depuis le téléphone n'y change rien.
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::USER_AGENT, APP_AGENT)
            .header("x-dumbmonit-confirm", good.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let reply = send(&app, request).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}: {}", reply.body);
    }

    // Même une date de confirmation récente posée en base ne compte pas pour
    // une session à clé.
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    db::query("UPDATE auth_sessions SET reauth_at = ?, created_at = ? WHERE credential = ?")
        .bind(&now)
        .bind(&now)
        .bind("device_key")
        .execute(&*app.db)
        .await
        .expect("session rajeunie");
    let reply = call(&app, "PUT", "/api/agent/updates", &key, Some(unsigned()), None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Une clé d'appareil n'écrit aucun réglage d'administration, même sans
    // danger ; le navigateur fraîchement connecté garde son droit.
    let quiet = json!({ "allow_unsigned": false });
    let reply = call(&app, "PUT", "/api/agent/updates", &key, Some(quiet), None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let browser = app.put("/api/agent/updates", unsigned(), Some(&admin)).await;
    assert_eq!(browser.status, StatusCode::OK, "{}", browser.body);
}
