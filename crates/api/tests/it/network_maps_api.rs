//! Cartes réseau dessinées : plusieurs cartes nommées, des nœuds posés à la
//! main, une image de fond, la vue qui assemble liens et débits, l'export et
//! l'import. Lecture ouverte à tous les rôles, écriture à l'administrateur.

use crate::common;

use axum::http::StatusCode;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};

use common::TestApp;

async fn create_device(app: &TestApp, admin: &str, body: Value) -> i64 {
    let reply = app.post("/api/targets", body, Some(admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "création : {}", reply.body);
    reply.body["id"].as_i64().expect("id")
}

/// Un commutateur (1), un NAS (2) sous lui, un point d'accès (3).
async fn devices(app: &TestApp, admin: &str) -> (i64, i64, i64) {
    let sw =
        create_device(app, admin, json!({ "name": "sw", "address": "10.0.0.1", "kind": "dummy" }))
            .await;
    let nas = create_device(
        app,
        admin,
        json!({ "name": "nas", "address": "10.0.0.2", "kind": "dummy", "parent_id": sw }),
    )
    .await;
    let ap =
        create_device(app, admin, json!({ "name": "ap", "address": "10.0.0.3", "kind": "dummy" }))
            .await;
    (sw, nas, ap)
}

fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&[0; 32]);
    bytes
}

fn node_ids(body: &Value, key: &str) -> Vec<String> {
    let mut ids: Vec<String> = body[key]
        .as_array()
        .expect("liste")
        .iter()
        .map(|n| n.get("node").or_else(|| n.get("id")).and_then(Value::as_str).unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn une_carte_se_cree_se_deplace_et_se_supprime() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    devices(&app, &admin).await;

    let body = json!({ "name": "  Salle serveurs ", "nodes": [
        { "node": "t1", "x": 0.2, "y": 0.3 },
        { "node": "t2", "x": 1.0, "y": 0.6 },
    ]});
    // Un lecteur dessine rien.
    let refused = app.post("/api/network-maps", body.clone(), Some(&viewer)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let reply = app.post("/api/network-maps", body.clone(), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_i64().expect("id");
    assert_eq!(reply.body["name"], "Salle serveurs", "le nom est rogné");
    assert_eq!(reply.body["links"], "network");
    assert_eq!(reply.body["has_background"], false);
    assert_eq!(reply.body["node_count"], 2);
    assert_eq!(reply.body["created_by"], "admin");
    let nodes = reply.body["nodes"].as_array().expect("nodes");
    assert_eq!(nodes[1]["x"], 1.0, "le bord de la carte est une position valable");

    // Refus : nom pris, appareil inconnu, nœud mal formé, nom vide, liens inconnus.
    let taken =
        app.post("/api/network-maps", json!({ "name": "Salle serveurs" }), Some(&admin)).await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.body);
    for wrong in [
        json!({ "name": "A", "nodes": [{ "node": "t99", "x": 0.1, "y": 0.1 }] }),
        json!({ "name": "B", "nodes": [{ "node": "zzz", "x": 0.1, "y": 0.1 }] }),
        json!({ "name": "C", "nodes": [{ "node": "t1", "x": 0.1, "y": 0.1 },
                                       { "node": "t1", "x": 0.2, "y": 0.2 }] }),
        json!({ "name": "   " }),
        json!({ "name": "D", "links": "everything" }),
        // Hors de la carte : refusé, plus ramené au bord en silence.
        json!({ "name": "E", "nodes": [{ "node": "t1", "x": 1.5, "y": 0.5 }] }),
        json!({ "name": "F", "nodes": [{ "node": "t1", "x": 0.5, "y": -0.1 }] }),
    ] {
        let reply = app.post("/api/network-maps", wrong.clone(), Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{wrong} : {}", reply.body);
    }

    // La liste est ouverte aux lecteurs, sans le dessin.
    let list = app.get("/api/network-maps", Some(&viewer)).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(list.body.as_array().expect("liste").len(), 1);
    assert!(list.body[0].get("nodes").is_none());

    // Déplacer : les nœuds sont remplacés, le nom reste.
    let moved = app
        .put(
            &format!("/api/network-maps/{id}"),
            json!({ "nodes": [{ "node": "t1", "x": 0.5, "y": 0.5 }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    assert_eq!(moved.body["name"], "Salle serveurs");
    assert_eq!(moved.body["node_count"], 1);
    assert_eq!(moved.body["nodes"][0]["x"], 0.5);

    // Renommer garde les nœuds.
    let renamed = app
        .put(
            &format!("/api/network-maps/{id}"),
            json!({ "name": "Baie", "links": "all" }),
            Some(&admin),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.body);
    assert_eq!(renamed.body["name"], "Baie");
    assert_eq!(renamed.body["links"], "all");
    assert_eq!(renamed.body["node_count"], 1);

    // Un équipement supprimé disparaît de la carte.
    let gone = app.delete("/api/targets/1", Some(&admin)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.body);
    let after = app.get(&format!("/api/network-maps/{id}"), Some(&viewer)).await;
    assert_eq!(after.body["nodes"], json!([]));

    let deleted = app.delete(&format!("/api/network-maps/{id}"), Some(&admin)).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.delete(&format!("/api/network-maps/{id}"), Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.get(&format!("/api/network-maps/{id}"), Some(&admin)).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn la_carte_demande_une_session() {
    let app = TestApp::configured().await;
    assert_eq!(app.get("/api/network-maps", None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/network-maps/1/view", None).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn la_vue_ne_garde_que_les_liens_entre_nœuds_poses() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    let (sw, _nas, ap) = devices(&app, &admin).await;
    // Un lien posé à la main sur la carte de topologie : du câblage.
    let link = json!({ "kind": "link", "from": format!("t{sw}"), "to": format!("t{ap}"),
                       "source": "manual" });
    let reply = app.post("/api/topology/corrections", link, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    let created = app
        .post(
            "/api/network-maps",
            json!({ "name": "Étage", "nodes": [
                { "node": "t1", "x": 0.1, "y": 0.1 },
                { "node": "t2", "x": 0.5, "y": 0.5 },
                { "node": "t3", "x": 0.9, "y": 0.9 },
                { "node": "g1:fantome", "x": 0.3, "y": 0.7 },
            ]}),
            Some(&admin),
        )
        .await;
    let id = created.body["id"].as_i64().expect("id");

    // `network` : le câblage, pas le parent déclaré.
    let view = app.get(&format!("/api/network-maps/{id}/view"), Some(&viewer)).await;
    assert_eq!(view.status, StatusCode::OK, "{}", view.body);
    assert_eq!(node_ids(&view.body, "nodes"), ["t1", "t2", "t3"]);
    assert_eq!(node_ids(&view.body, "placed"), ["t1", "t2", "t3"]);
    assert_eq!(view.body["missing"], json!(["g1:fantome"]), "un invité que la topologie ignore");
    let edges = view.body["edges"].as_array().expect("liens");
    assert_eq!(edges.len(), 1, "{}", view.body);
    assert_eq!(edges[0]["source"], "manual");
    assert_eq!(view.body["map"]["id"], id);

    // `all` : tous les liens entre nœuds posés.
    let all =
        app.put(&format!("/api/network-maps/{id}"), json!({ "links": "all" }), Some(&admin)).await;
    assert_eq!(all.status, StatusCode::OK);
    let view = app.get(&format!("/api/network-maps/{id}/view"), Some(&viewer)).await;
    let mut sources: Vec<&str> = view.body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["source"].as_str().unwrap())
        .collect();
    sources.sort();
    assert_eq!(sources, ["manual", "parent"]);

    // Un lien dont une extrémité n'est pas posée n'est pas tracé.
    let two = app
        .put(
            &format!("/api/network-maps/{id}"),
            json!({ "nodes": [{ "node": "t2", "x": 0.5, "y": 0.5 }, { "node": "t3", "x": 0.9, "y": 0.9 }] }),
            Some(&admin),
        )
        .await;
    assert_eq!(two.status, StatusCode::OK);
    let view = app.get(&format!("/api/network-maps/{id}/view"), Some(&viewer)).await;
    assert_eq!(view.body["edges"], json!([]));
    assert_eq!(
        app.get("/api/network-maps/999/view", Some(&viewer)).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn le_fond_est_verifie_et_borne() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    let created = app.post("/api/network-maps", json!({ "name": "Plan" }), Some(&admin)).await;
    let id = created.body["id"].as_i64().expect("id");
    let uri = format!("/api/network-maps/{id}/background");

    assert_eq!(
        app.get(&uri, Some(&viewer)).await.status,
        StatusCode::NOT_FOUND,
        "pas encore de fond"
    );

    let upload = |data: String, width: i64, height: i64| json!({ "data": data, "width": width, "height": height });
    // Un lecteur ne dépose rien.
    let body = upload(BASE64.encode(png()), 800, 400);
    assert_eq!(app.put(&uri, body.clone(), Some(&viewer)).await.status, StatusCode::FORBIDDEN);

    let stored = app.put(&uri, body, Some(&admin)).await;
    assert_eq!(stored.status, StatusCode::OK, "{}", stored.body);
    assert_eq!(stored.body["has_background"], true);
    assert_eq!(stored.body["width"], 800);
    assert_eq!(stored.body["height"], 400);
    assert!(stored.body["background_version"].is_string());
    assert_eq!(app.get(&uri, Some(&viewer)).await.status, StatusCode::OK);

    // Le préfixe `data:` d'un FileReader est accepté.
    let prefixed = upload(format!("data:image/png;base64,{}", BASE64.encode(png())), 640, 480);
    assert_eq!(app.put(&uri, prefixed, Some(&admin)).await.status, StatusCode::OK);

    // Jamais de SVG, ni de texte, ni de fichier vide, ni de taille absurde.
    let svg = BASE64.encode(b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>");
    for (label, wrong) in [
        ("svg", upload(svg, 800, 400)),
        ("texte", upload(BASE64.encode(b"hello"), 800, 400)),
        ("vide", upload(String::new(), 800, 400)),
        ("base64", upload("%%%".into(), 800, 400)),
        ("dimensions", upload(BASE64.encode(png()), 5, 400)),
        ("dimensions", upload(BASE64.encode(png()), 800, 100_000)),
    ] {
        let reply = app.put(&uri, wrong, Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{label} : {}", reply.body);
    }
    let mut big = png();
    big.resize(2 * 1024 * 1024 + 1, 0);
    let reply = app.put(&uri, upload(BASE64.encode(big), 800, 400), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "2 Mio au plus : {}", reply.body);

    // Une carte inconnue.
    let unknown = app
        .put(
            "/api/network-maps/999/background",
            upload(BASE64.encode(png()), 800, 400),
            Some(&admin),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    // Retiré, le fond n'est plus servi ; la carte garde son plan.
    assert_eq!(app.delete(&uri, Some(&admin)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get(&uri, Some(&viewer)).await.status, StatusCode::NOT_FOUND);
    let after = app.get(&format!("/api/network-maps/{id}"), Some(&viewer)).await;
    assert_eq!(after.body["has_background"], false);
    assert_eq!(after.body["width"], 640);
}

#[tokio::test]
async fn une_carte_s_exporte_et_s_importe() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    devices(&app, &admin).await;
    let created = app
        .post(
            "/api/network-maps",
            json!({ "name": "Salle", "links": "all", "nodes": [
                { "node": "t1", "x": 0.25, "y": 0.5 },
                { "node": "g2:web", "x": 0.75, "y": 0.5 },
            ]}),
            Some(&admin),
        )
        .await;
    let id = created.body["id"].as_i64().expect("id");
    let uri = format!("/api/network-maps/{id}");
    let body = json!({ "data": BASE64.encode(png()), "width": 800, "height": 400 });
    assert_eq!(
        app.put(&format!("{uri}/background"), body, Some(&admin)).await.status,
        StatusCode::OK
    );

    // Le fichier nomme des équipements : réservé à l'administrateur.
    assert_eq!(
        app.get(&format!("{uri}/export"), Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
    let export = app.get(&format!("{uri}/export"), Some(&admin)).await;
    assert_eq!(export.status, StatusCode::OK, "{}", export.body);
    assert_eq!(export.body["format"], "dumbmonit-network-map");
    assert_eq!(export.body["name"], "Salle");
    assert_eq!(export.body["links"], "all");
    assert_eq!(export.body["width"], 800);
    // Par identifiant de nœud : l'invité `g2:web` avant l'équipement `t1`.
    assert_eq!(
        export.body["nodes"][0]["node"],
        json!({ "target": "dummy|10.0.0.2", "child": "g:web" })
    );
    assert_eq!(export.body["nodes"][1]["node"], json!({ "target": "dummy|10.0.0.1" }));
    assert_eq!(BASE64.decode(export.body["background"]["data"].as_str().unwrap()).unwrap(), png());

    // Importé tel quel : un nom libre, les mêmes nœuds, le même fond.
    let imported = app.post("/api/network-maps/import", export.body.clone(), Some(&admin)).await;
    assert_eq!(imported.status, StatusCode::CREATED, "{}", imported.body);
    assert_eq!(imported.body["skipped"], 0);
    assert_eq!(imported.body["map"]["name"], "Salle (2)");
    assert_eq!(imported.body["map"]["has_background"], true);
    assert_eq!(imported.body["map"]["nodes"], created.body["nodes"]);

    // Un équipement inconnu est laissé de côté, sans refuser la carte.
    let mut foreign = export.body.clone();
    foreign["nodes"][0]["node"] = json!({ "target": "dummy|192.168.9.9" });
    let partial = app.post("/api/network-maps/import", foreign, Some(&admin)).await;
    assert_eq!(partial.status, StatusCode::CREATED, "{}", partial.body);
    assert_eq!(partial.body["skipped"], 1);
    assert_eq!(partial.body["map"]["node_count"], 1);
    assert_eq!(partial.body["map"]["name"], "Salle (3)");

    // Ni un autre format, ni un fond qui n'en est pas un, ni un lecteur.
    let mut other = export.body.clone();
    other["format"] = json!("something-else");
    assert_eq!(
        app.post("/api/network-maps/import", other, Some(&admin)).await.status,
        StatusCode::BAD_REQUEST
    );
    let mut svg = export.body.clone();
    svg["background"]["data"] = json!(BASE64.encode(b"<svg onload='x'/>"));
    assert_eq!(
        app.post("/api/network-maps/import", svg, Some(&admin)).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.post("/api/network-maps/import", export.body, Some(&viewer)).await.status,
        StatusCode::FORBIDDEN
    );
}
