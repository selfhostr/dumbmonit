//! Export du journal d'audit (`GET /api/auth/audit/export`) : CSV et JSON,
//! mêmes filtres que la lecture à l'écran, administrateur seulement, et
//! l'export lui-même consigné.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::TestApp;

/// Réponse brute : statut, en-têtes utiles et corps texte (le CSV n'est pas du JSON).
async fn download(app: &TestApp, uri: &str, cookie: &str) -> (StatusCode, String, String, String) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header("x-requested-with", "DumbMonit")
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(request).await.expect("réponse");
    let status = response.status();
    let header_text = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    let content_type = header_text(header::CONTENT_TYPE);
    let disposition = header_text(header::CONTENT_DISPOSITION);
    let bytes = response.into_body().collect().await.expect("corps").to_bytes();
    (status, content_type, disposition, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn the_audit_log_exports_in_csv_and_json_with_its_filters() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    // Des gestes de nature différente : une création de compte, un échec de connexion.
    let viewer = app.viewer_cookie(&admin).await;
    let failed = app.login_as("admin", "not-the-password").await;
    assert_ne!(failed.status, StatusCode::NO_CONTENT);

    let (status, content_type, disposition, csv) =
        download(&app, "/api/auth/audit/export?format=csv&action=user.created", &admin).await;
    assert_eq!(status, StatusCode::OK, "{csv}");
    assert!(content_type.starts_with("text/csv"), "{content_type}");
    assert!(disposition.starts_with("attachment;") && disposition.contains(".csv"));
    let lines: Vec<&str> = csv.split("\r\n").filter(|line| !line.is_empty()).collect();
    assert_eq!(lines[0], "id,at,actor,action,subject,ip");
    assert_eq!(lines.len(), 2, "the action filter applies: {csv}");
    assert!(lines[1].contains("\"user.created\""), "{csv}");

    let (status, content_type, disposition, json_text) =
        download(&app, "/api/auth/audit/export?format=json&action=login.failed", &admin).await;
    assert_eq!(status, StatusCode::OK, "{json_text}");
    assert!(content_type.starts_with("application/json"), "{content_type}");
    assert!(disposition.contains(".json"));
    let entries: Value = serde_json::from_str(&json_text).expect("JSON");
    let entries = entries.as_array().expect("tableau");
    assert!(!entries.is_empty());
    assert!(entries.iter().all(|entry| entry["action"] == json!("login.failed")));

    // Une période qui ne couvre rien : un fichier vide, en-tête seulement.
    let (_, _, _, empty) =
        download(&app, "/api/auth/audit/export?format=csv&until=2000-01-01", &admin).await;
    assert_eq!(empty, "id,at,actor,action,subject,ip\r\n");

    let (status, ..) = download(&app, "/api/auth/audit/export?format=xml", &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, ..) = download(&app, "/api/auth/audit/export?since=yesterday", &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Administrateur seulement.
    let (status, ..) = download(&app, "/api/auth/audit/export?format=csv", &viewer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // L'export est lui-même consigné.
    let reply = app.get("/api/auth/audit?action=audit.exported", Some(&admin)).await;
    let subjects: Vec<&Value> =
        reply.body.as_array().expect("liste").iter().map(|entry| &entry["subject"]).collect();
    let found = |subject: &str| subjects.contains(&&json!(subject));
    assert!(found("csv") && found("json"), "{subjects:?}");
}
