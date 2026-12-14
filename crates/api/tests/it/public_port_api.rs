//! L'écoute publique (`DUMBMONIT_PUBLIC_LISTEN`) : les pages de statut, la clé
//! d'appareil de l'application mobile et la fin de l'appairage, rien d'autre —
//! tout le reste répond le même 404, et aucun cookie de session n'y compte.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{self, TestApp};

/// Réponse brute de l'écoute publique : statut et corps tel quel.
async fn public(
    app: &TestApp,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::empty()).unwrap();
    let response = app.public.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// Appaire l'application du compte de `admin` en mode clé, par l'écoute
/// publique : le code vient de l'interface, l'échange de l'écoute publique.
async fn pair(app: &TestApp, admin: &str) -> String {
    let body = json!({ "base_url": "https://dumbmonit.lan:8444" });
    let link = app.post("/api/auth/mobile/pairing", body, Some(admin)).await;
    assert_eq!(link.status, StatusCode::OK, "{}", link.body);
    let url = reqwest::Url::parse(link.body["link"].as_str().expect("lien")).expect("lien lisible");
    let code = url.query_pairs().find(|(name, _)| name == "c").expect("code").1.into_owned();
    let payload = json!({ "code": code, "device_name": "Pixel 8", "mode": "token" });
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/mobile/complete")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    let response = app.public.clone().oneshot(request).await.expect("réponse");
    assert_eq!(response.status(), StatusCode::OK, "l'appairage aboutit sur l'écoute publique");
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    let body: Value = serde_json::from_slice(&bytes).expect("JSON");
    body["token"].as_str().expect("clé d'appareil").to_string()
}

#[tokio::test]
async fn the_public_port_serves_status_pages_the_app_and_nothing_else() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let body = json!({ "title": "Home lab", "slug": "home-lab", "published": true });
    let page = app.post("/api/status-pages", body, Some(&admin)).await;
    assert_eq!(page.status, StatusCode::CREATED, "{}", page.body);

    // La page de statut : son document, comme sur le port de l'interface.
    let (status, body) = public(&app, "GET", "/api/public/status/home-lab", &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let on_web = app.get("/api/public/status/home-lab", None).await;
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), on_web.body, "même document");
    let (status, _) = public(&app, "GET", "/api/public/status/home-lab/badge.svg", &[]).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = public(&app, "GET", "/api/public/status/home-lab/rss", &[]).await;
    assert_eq!(status, StatusCode::OK);
    // Sa page HTML : l'interface, seulement pour `/s/<slug>`.
    let (status, html) = public(&app, "GET", "/s/home-lab", &[]).await;
    if status == StatusCode::OK {
        assert!(html.to_ascii_lowercase().contains("<html"), "{html}");
    }

    // Rien d'administratif : le même 404, au même corps, quelle que soit la route.
    let (_, reference) = public(&app, "GET", "/nothing-here", &[]).await;
    for path in [
        "/",
        "/login",
        "/setup",
        "/targets",
        "/settings",
        "/install.sh",
        "/metrics",
        "/api/targets",
        "/api/auth/login",
        "/api/auth/status",
        "/api/health",
        "/api/mcp",
        "/api/agent/ws",
        "/api/ingest",
        "/s/home-lab/settings",
    ] {
        let (status, body) = public(&app, "GET", path, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body, reference, "{path} répond autre chose que le 404 commun");
    }
    let (status, body) = public(&app, "POST", "/api/auth/login", &[]).await;
    assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, reference.as_str()));

    // Un cookie de session n'ouvre rien : la requête est anonyme.
    let (status, body) = public(&app, "GET", "/api/targets", &[("cookie", &admin)]).await;
    assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, reference.as_str()));
    let (status, _) = public(&app, "GET", "/api/auth/me", &[("cookie", &admin)]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Sur le port de l'interface, le même cookie ouvre bien.
    assert_eq!(app.get("/api/targets", Some(&admin)).await.status, StatusCode::OK);

    // Un jeton d'API n'y a pas davantage cours : seule une clé d'appareil.
    let (status, _) =
        public(&app, "GET", "/api/targets", &[("authorization", "Bearer dmt_abc.def")]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_device_key_works_on_the_public_port_and_a_cookie_next_to_it_does_not_help() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let key = pair(&app, &admin).await;
    let bearer = format!("Bearer {key}");

    let (status, body) = public(&app, "GET", "/api/auth/me", &[("authorization", &bearer)]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let me: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(me["username"], json!("admin"));
    let (status, _) = public(&app, "GET", "/api/targets", &[("authorization", &bearer)]).await;
    assert_eq!(status, StatusCode::OK);

    // Ce que la clé n'atteint pas sur l'interface reste fermé ici aussi.
    let (status, _) = public(&app, "GET", "/api/users", &[("authorization", &bearer)]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Une clé fausse : refusée, sans rien dire de plus.
    let (status, _) =
        public(&app, "GET", "/api/auth/me", &[("authorization", "Bearer dmd_abc.def")]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Le cookie de session est écarté avant le garde : la clé reste seule à parler.
    let both = [("authorization", bearer.as_str()), ("cookie", admin.as_str())];
    let (status, body) = public(&app, "GET", "/api/auth/me", &both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn the_pairing_link_uses_the_public_address_when_it_is_set() {
    let app = common::setup_with(|config| {
        config.public_listen_url = Some("https://127.0.0.1:1".to_string());
    })
    .await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    let browser = json!({ "base_url": "https://dumbmonit.lan:8080" });
    let reply = app.post("/api/auth/mobile/pairing", browser.clone(), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["configured"], json!(true));
    assert_eq!(reply.body["address"], json!("https://127.0.0.1:1"));
    let url = reqwest::Url::parse(reply.body["link"].as_str().unwrap()).unwrap();
    let params: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(params["u"], "https://127.0.0.1:1");
    // Ni épingle ni mandataire connu : l'application vérifie par le système.
    assert_eq!(params["p"], "");

    // Sans réglage, l'adresse est celle du navigateur.
    let plain = TestApp::configured().await;
    let admin = plain.admin_cookie().await;
    let reply = plain.post("/api/auth/mobile/pairing", browser, Some(&admin)).await;
    assert_eq!(reply.body["configured"], json!(false));
    assert_eq!(reply.body["address"], json!("https://dumbmonit.lan:8080"));
}
