//! Variables globales et tables de valeurs, de bout en bout : un secret n'est
//! jamais renvoyé, une variable citée par un moniteur est développée au moment
//! de sonder, une table rattachée change la description de la famille servie
//! par `GET /api/collectors`, et l'import des tables d'un export Zabbix.

use axum::http::StatusCode;
use dumbmonit_server::db;
use serde_json::{Value, json};

use crate::common::TestApp;

fn find<'a>(list: &'a Value, key: &str, value: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|item| item[key] == json!(value))
}

#[tokio::test]
async fn a_secret_variable_is_never_returned_and_is_expanded_when_probing() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let reply = app
        .post(
            "/api/variables",
            json!({ "name": "{$SNMP_COMMUNITY}", "value": "s3cret", "secret": true }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["name"], json!("SNMP_COMMUNITY"));
    assert_eq!(reply.body["reference"], json!("{$SNMP_COMMUNITY}"));
    assert!(reply.body["value"].is_null(), "a secret is never sent back");
    assert_eq!(reply.body["has_value"], json!(true));
    let secret_id = reply.body["id"].as_i64().unwrap();
    let reply =
        app.post("/api/variables", json!({ "name": "SITE", "value": "paris" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["value"], json!("paris"));

    let reply =
        app.post("/api/variables", json!({ "name": "SITE", "value": "x" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let reply =
        app.post("/api/variables", json!({ "name": "lower", "value": "x" }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    // Un moniteur qui cite les deux variables.
    let reply = app
        .post(
            "/api/targets",
            json!({
                "name": "core",
                "address": "{$SITE}-core.lan",
                "kind": "dummy",
                "tags": { "location": "{$SITE}", "api_token": "{$SNMP_COMMUNITY}" }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let target_id = reply.body["id"].as_i64().unwrap();

    // La liste dit qui cite quoi, sans jamais la valeur du secret.
    let list = app.get("/api/variables", Some(&admin)).await;
    assert_eq!(list.status, StatusCode::OK);
    let secret = find(&list.body, "name", "SNMP_COMMUNITY").expect("variable");
    assert!(secret["value"].is_null());
    assert_eq!(secret["used_by"][0]["id"], json!(target_id));
    assert!(!list.body.to_string().contains("s3cret"));

    // Le moniteur, tel que l'API le montre, garde les références…
    let shown = app.get(&format!("/api/targets/{target_id}"), Some(&admin)).await;
    assert_eq!(shown.body["address"], json!("{$SITE}-core.lan"));
    // … et tel que le planificateur le sonde, les a développées.
    let cipher = db::init_cipher(&app.db, "secret-de-test-suffisamment-long").await.unwrap();
    let probed = db::targets::list_enabled(&app.db, &cipher).await.unwrap();
    let core = probed.iter().find(|t| t.id == target_id).expect("moniteur");
    assert_eq!(core.address, "paris-core.lan");
    assert_eq!(core.tags["location"], "paris");
    assert_eq!(core.tags["api_token"], "s3cret");

    // Renommer sans ressaisir le secret garde sa valeur.
    let reply = app
        .put(
            &format!("/api/variables/{secret_id}"),
            json!({ "name": "SNMP_COMMUNITY", "description": "read-only", "secret": true }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let probed = db::targets::list_enabled(&app.db, &cipher).await.unwrap();
    assert_eq!(probed.iter().find(|t| t.id == target_id).unwrap().tags["api_token"], "s3cret");

    // `secret` omis garde le drapeau : la valeur ne revient jamais en clair.
    let reply = app
        .put(
            &format!("/api/variables/{secret_id}"),
            json!({ "name": "SNMP_COMMUNITY", "description": "partial form" }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["secret"], json!(true), "{}", reply.body);
    assert!(reply.body["value"].is_null(), "{}", reply.body);
    assert!(!reply.body.to_string().contains("s3cret"));
    // Lever le drapeau sans nouvelle valeur : refusé, rien ne fuit.
    let reply = app
        .put(
            &format!("/api/variables/{secret_id}"),
            json!({ "name": "SNMP_COMMUNITY", "secret": false }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(!reply.body.to_string().contains("s3cret"));
    let list = app.get("/api/variables", Some(&admin)).await;
    let secret = find(&list.body, "name", "SNMP_COMMUNITY").expect("variable");
    assert_eq!(secret["secret"], json!(true));
    assert!(!list.body.to_string().contains("s3cret"));
    // Et une variable ordinaire mise à jour sans `secret` reste ordinaire.
    let site_id = find(&list.body, "name", "SITE").expect("variable")["id"].as_i64().unwrap();
    let reply = app
        .put(&format!("/api/variables/{site_id}"), json!({ "name": "SITE" }), Some(&admin))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["secret"], json!(false));
    assert_eq!(reply.body["value"], json!("paris"));

    // Le secret d'un tunnel SSH ne s'écrit que comme référence de variable.
    let tunnel = |secret: &str| {
        json!({
            "name": format!("app-{}", secret.len()),
            "address": format!("https://app{}.internal/health", secret.len()),
            "kind": "http",
            "tags": { "ssh_tunnel": "monitor@bastion", "ssh_tunnel_password": secret }
        })
    };
    let reply = app.post("/api/targets", tunnel("hunter2-plain"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    let reply = app.post("/api/targets", tunnel("{$SNMP_COMMUNITY}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    // Une variable ordinaire ou inconnue n'est pas un secret de bastion.
    let reply = app.post("/api/targets", tunnel("{$SITE}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body.to_string().contains("not a secret"), "{}", reply.body);
    let reply = app.post("/api/targets", tunnel("{$NOPE_NOT_THERE}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    // Hôte, port et empreinte vérifiés à l'enregistrement, pas à la sonde.
    for (key, value) in [
        ("ssh_tunnel", "monitor@bad host!"),
        ("ssh_tunnel", "monitor@bastion:0"),
        ("ssh_tunnel", "monitor@bastion:70000"),
        ("ssh_tunnel", "@bastion"),
        ("ssh_tunnel_fingerprint", "MD5:ab:cd"),
        ("ssh_tunnel_fingerprint", "SHA256:short"),
    ] {
        let mut body = tunnel("{$SNMP_COMMUNITY}");
        body["name"] = json!(format!("bad-{key}-{value}"));
        body["tags"][key] = json!(value);
        let reply = app.post("/api/targets", body, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{key}={value}: {}", reply.body);
    }
    let mut body = tunnel("{$SNMP_COMMUNITY}");
    body["name"] = json!("good-fingerprint");
    body["address"] = json!("https://other.internal/health");
    body["tags"]["ssh_tunnel"] = json!("monitor@[fd00::1]:2222");
    body["tags"]["ssh_tunnel_fingerprint"] =
        json!("SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8");
    let reply = app.post("/api/targets", body, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    // Lecteur : rien.
    let viewer = app.viewer_cookie(&admin).await;
    assert_eq!(app.get("/api/variables", Some(&viewer)).await.status, StatusCode::FORBIDDEN);

    let reply = app.delete(&format!("/api/variables/{secret_id}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    assert!(find(&audit.body, "action", "variable.deleted").is_some(), "{}", audit.body);
}

#[tokio::test]
async fn a_value_map_turns_a_metric_into_words_and_zabbix_maps_import() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let reply = app
        .post(
            "/api/value-maps",
            json!({
                "name": "SELinux",
                "mappings": [
                    { "value": 0, "label": "Disabled", "tone": "critical" },
                    { "value": 1, "label": "Permissive", "tone": "warning" },
                    { "value": 2, "label": "Enforcing", "tone": "ok" }
                ],
                "metrics": ["dumbmonit_agent_selinux_mode"]
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["metrics"], json!(["agent_selinux_mode"]));

    let kinds = app.get("/api/collectors", Some(&admin)).await;
    let agent = find(&kinds.body, "kind", "agent").expect("type agent");
    let selinux = find(&agent["metrics"], "name", "agent_selinux_mode").expect("famille");
    assert_eq!(selinux["kind"], json!("state"));
    assert_eq!(selinux["states"][2]["label"], json!("Enforcing"));

    let reply = app
        .post(
            "/api/value-maps",
            json!({ "name": "Broken", "mappings": [{ "value": 1, "label": "" }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    let reply = app.post("/api/value-maps/import-zabbix", json!({ "text": EXPORT }), Some(&admin));
    let reply = reply.await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["created"], json!(["Service state"]));
    assert_eq!(reply.body["skipped_mappings"], json!(1));
    let again = app.post("/api/value-maps/import-zabbix", json!({ "text": EXPORT }), Some(&admin));
    assert_eq!(again.await.body["existing"], json!(["Service state"]));

    let viewer = app.viewer_cookie(&admin).await;
    let list = app.get("/api/value-maps", Some(&viewer)).await;
    assert_eq!(list.status, StatusCode::OK, "read like the catalogue");
    assert_eq!(list.body.as_array().map(Vec::len), Some(2));
    let id = find(&list.body, "name", "SELinux").unwrap()["id"].as_i64().unwrap();
    let reply = app.delete(&format!("/api/value-maps/{id}"), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = app.delete(&format!("/api/value-maps/{id}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

const EXPORT: &str = r#"
zabbix_export:
  version: '7.0'
  templates:
    - template: T
      name: T
      valuemaps:
        - name: 'Service state'
          mappings:
            - value: '0'
              newvalue: Down
            - value: '1'
              newvalue: Up
            - type: DEFAULT
              newvalue: Unknown
"#;
