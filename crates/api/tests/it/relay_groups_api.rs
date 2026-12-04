//! Groupes de relais : composition par l'API, répartition des moniteurs sur
//! les relais vivants, bascule passé le délai, et garde-fous — un relais ne
//! reçoit jamais un moniteur d'un autre groupe, pas de relais derrière un
//! relais, un groupe sans relais disponible ne fait pas sonder le serveur.
//!
//! L'équilibreur est appelé directement, avec des instants choisis : le
//! résultat ne dépend que d'eux, pas de l'horloge de la machine de test.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use axum::http::StatusCode;
use dumbmonit_proto::TargetId;
use dumbmonit_server::collectors::relay_groups::{Liveness, sync};
use dumbmonit_server::db;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::common::{self, TestApp};

const DELAY: Duration = Duration::from_secs(120);

async fn setup() -> (TestApp, String) {
    let app = common::setup_with(|_| {}).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    (app, admin)
}

/// Une machine à agent en mode relais ; `via` : le relais par lequel elle se
/// connecte, s'il y en a un.
async fn relay_agent(app: &TestApp, id: TargetId, name: &str, via: Option<TargetId>) {
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags, via_agent)
         VALUES (?, ?, ?, 'agent', 60, 1, '{}', ?)",
    )
    .bind(id)
    .bind(name)
    .bind(name)
    .bind(via)
    .execute(&app.db)
    .await
    .expect("agent");
    db::query(
        "INSERT INTO agent_hosts (target_id, agent_key, hostname, relay, site)
         VALUES (?, ?, ?, 1, 'Lyon')",
    )
    .bind(id)
    .bind(format!("key-{name}"))
    .bind(name)
    .execute(&app.db)
    .await
    .expect("machine");
}

async fn create_group(app: &TestApp, admin: &str, name: &str, members: &[TargetId]) -> i64 {
    let reply = app
        .post("/api/relay-groups", json!({ "name": name, "members": members }), Some(admin))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "groupe : {}", reply.body);
    reply.body["id"].as_i64().expect("id")
}

async fn create_monitor(app: &TestApp, admin: &str, port: u16, group: Option<i64>) -> TargetId {
    let reply = app
        .post(
            "/api/targets",
            json!({
                "name": format!("web-{port}"), "address": format!("http://127.0.0.1:{port}/"),
                "kind": "http", "credential": { "type": "none" },
                "tags": { "allow_private_targets": "true" },
                "relay_group_id": group,
            }),
            Some(admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "moniteur : {}", reply.body);
    assert_eq!(reply.body["relay_group_id"], json!(group));
    assert_eq!(reply.body["via_agent"], Value::Null);
    reply.body["id"].as_i64().expect("id")
}

/// Un passage de l'équilibreur à `now`, chaque relais s'étant manifesté
/// pour la dernière fois à l'instant donné.
async fn balance(
    app: &TestApp,
    liveness: &mut Liveness,
    contacts: &[(TargetId, Instant)],
    now: Instant,
) -> usize {
    let relay_mode: HashSet<TargetId> = contacts.iter().map(|(id, _)| *id).collect();
    let contacts: HashMap<TargetId, Instant> = contacts.iter().copied().collect();
    sync(&app.db, liveness, &relay_mode, &contacts, now).await.expect("équilibrage").len()
}

async fn relays_of(app: &TestApp, monitors: &[TargetId]) -> Vec<Option<TargetId>> {
    let map = db::targets::relay_map(&app.db).await.expect("relais");
    monitors.iter().map(|id| map.get(id).copied()).collect()
}

fn count(relays: &[Option<TargetId>], agent: TargetId) -> usize {
    relays.iter().filter(|r| **r == Some(agent)).count()
}

#[tokio::test]
async fn monitors_are_spread_over_the_group_and_fail_over_after_the_delay() {
    let (app, admin) = setup().await;
    relay_agent(&app, 101, "relay-lyon-1", None).await;
    relay_agent(&app, 102, "relay-lyon-2", None).await;
    relay_agent(&app, 201, "relay-paris", None).await;
    let lyon = create_group(&app, &admin, "Lyon", &[101, 102]).await;
    let paris = create_group(&app, &admin, "Paris", &[201]).await;

    let ours: Vec<TargetId> = {
        let mut ids = Vec::new();
        for port in 9001..=9004 {
            ids.push(create_monitor(&app, &admin, port, Some(lyon)).await);
        }
        ids
    };
    let theirs = create_monitor(&app, &admin, 9100, Some(paris)).await;

    // Répartition : deux moniteurs par relais de Lyon, celui de Paris au sien.
    let start = Instant::now();
    let mut liveness = Liveness::new(start);
    let everyone = [(101, start), (102, start), (201, start)];
    assert_eq!(balance(&app, &mut liveness, &everyone, start).await, 5);
    let relays = relays_of(&app, &ours).await;
    assert_eq!((count(&relays, 101), count(&relays, 102)), (2, 2), "{relays:?}");
    assert_eq!(count(&relays, 201), 0, "un relais ne reçoit que les moniteurs de son groupe");
    assert_eq!(relays_of(&app, &[theirs]).await, vec![Some(201)]);

    let view = app.get(&format!("/api/targets/{}", ours[0]), Some(&admin)).await;
    assert_eq!(view.body["relay_group_id"], json!(lyon));
    assert!([json!(101), json!(102)].contains(&view.body["relay_group_agent"]));

    // 102 se tait : rien ne bouge avant le délai…
    let quiet = start + Duration::from_secs(60);
    let alive = [(101, quiet), (102, start), (201, quiet)];
    assert_eq!(balance(&app, &mut liveness, &alive, quiet).await, 0);
    // … puis ses moniteurs passent à 101, jamais au relais de Paris.
    let gone = start + DELAY + Duration::from_secs(1);
    let alive = [(101, gone), (102, start), (201, gone)];
    assert_eq!(balance(&app, &mut liveness, &alive, gone).await, 2);
    let relays = relays_of(&app, &ours).await;
    assert_eq!(count(&relays, 101), 4, "{relays:?}");

    // La suppression par dépendance suit le relais choisi par le groupe.
    let nodes = db::alerts::list_target_nodes(&app.db).await.expect("topologie");
    for id in &ours {
        let node = nodes.iter().find(|n| n.id == *id).expect("nœud");
        assert_eq!(node.via_agent, Some(101));
    }

    // Tout le groupe tombe : rien ne bouge, chacun reste derrière son relais.
    let later = gone + DELAY * 2;
    let alive = [(101, gone), (102, start), (201, later)];
    assert_eq!(balance(&app, &mut liveness, &alive, later).await, 0);
    assert_eq!(count(&relays_of(&app, &ours).await, 101), 4);

    // La liste des groupes dit qui sonde quoi.
    let groups = app.get("/api/relay-groups", Some(&admin)).await;
    assert_eq!(groups.status, StatusCode::OK, "{}", groups.body);
    let group = groups.body.as_array().unwrap().iter().find(|g| g["id"] == json!(lyon)).unwrap();
    assert_eq!(group["monitors"], json!(4));
    assert_eq!(group["members"].as_array().unwrap().len(), 2);

    // Un relais retiré du groupe perd ses moniteurs au passage suivant.
    let reply = app
        .put(
            &format!("/api/relay-groups/{lyon}"),
            json!({ "name": "Lyon", "members": [102] }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Tant que l'équilibreur n'est pas passé, l'ancienne affectation ne vaut plus.
    assert_eq!(relays_of(&app, &ours).await, vec![None; 4]);
    let back = later + Duration::from_secs(5);
    let alive = [(101, back), (102, back), (201, back)];
    assert_eq!(balance(&app, &mut liveness, &alive, back).await, 4);
    assert_eq!(count(&relays_of(&app, &ours).await, 102), 4);

    // Un groupe qui porte des moniteurs ne se supprime pas.
    let reply = app.delete(&format!("/api/relay-groups/{lyon}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
}

#[tokio::test]
async fn a_stale_assignment_never_sends_a_monitor_to_another_group() {
    let (app, admin) = setup().await;
    relay_agent(&app, 101, "relay-lyon", None).await;
    relay_agent(&app, 201, "relay-paris", None).await;
    let lyon = create_group(&app, &admin, "Lyon", &[101]).await;
    create_group(&app, &admin, "Paris", &[201]).await;
    let monitor = create_monitor(&app, &admin, 9001, Some(lyon)).await;

    // Une ligne d'affectation qui désigne le relais d'un autre groupe (base
    // modifiée à la main, course entre deux écritures) est ignorée.
    db::query("UPDATE relay_group_targets SET agent_id = 201 WHERE target_id = ?")
        .bind(monitor)
        .execute(&app.db)
        .await
        .unwrap();
    assert_eq!(relays_of(&app, &[monitor]).await, vec![None]);
    let counts = db::targets::relayed_counts(&app.db).await.unwrap();
    assert_eq!(counts.get(&201), None);
    assert_eq!(
        db::relay_groups::route(&app.db, monitor).await.unwrap(),
        db::relay_groups::Route::Unrouted("Lyon".into())
    );
}

#[tokio::test]
async fn a_relay_behind_a_relay_cannot_join_a_group() {
    let (app, admin) = setup().await;
    relay_agent(&app, 101, "relay-lyon", None).await;
    relay_agent(&app, 301, "behind-lyon", Some(101)).await;
    let reply = app
        .post("/api/relay-groups", json!({ "name": "Chaîne", "members": [301] }), Some(&admin))
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body["error"].as_str().unwrap().contains("another relay"));

    // Un relais n'appartient qu'à un groupe.
    create_group(&app, &admin, "Lyon", &[101]).await;
    let reply = app
        .post("/api/relay-groups", json!({ "name": "Encore", "members": [101] }), Some(&admin))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);

    // Un nom déjà pris.
    let reply =
        app.post("/api/relay-groups", json!({ "name": "Lyon", "members": [] }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);

    // Un délai trop court.
    let reply = app
        .post(
            "/api/relay-groups",
            json!({ "name": "Rapide", "failover_delay_secs": 10 }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
}

#[tokio::test]
async fn only_an_administrator_composes_a_group() {
    let (app, admin) = setup().await;
    relay_agent(&app, 101, "relay-lyon", None).await;
    let viewer = app.viewer_cookie(&admin).await;
    let reply = app
        .post("/api/relay-groups", json!({ "name": "Lyon", "members": [101] }), Some(&viewer))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    // La liste reste lisible : le formulaire d'équipement propose les groupes.
    let reply = app.get("/api/relay-groups", Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[tokio::test]
async fn a_monitor_takes_a_relay_or_a_group_not_both() {
    let (app, admin) = setup().await;
    relay_agent(&app, 101, "relay-lyon", None).await;
    relay_agent(&app, 102, "relay-lyon-2", None).await;
    let lyon = create_group(&app, &admin, "Lyon", &[102]).await;
    let reply = app
        .post(
            "/api/targets",
            json!({
                "name": "both", "address": "http://127.0.0.1:9001/", "kind": "http",
                "credential": { "type": "none" },
                "tags": { "allow_private_targets": "true" },
                "via_agent": 101, "relay_group_id": lyon,
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);

    // Choisir un relais retire le moniteur de son groupe.
    let monitor = create_monitor(&app, &admin, 9002, Some(lyon)).await;
    let reply = app
        .put(
            &format!("/api/targets/{monitor}"),
            json!({
                "name": "web-9002", "address": "http://127.0.0.1:9002/", "kind": "http",
                "tags": { "allow_private_targets": "true" }, "via_agent": 101,
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["via_agent"], json!(101));
    assert_eq!(reply.body["relay_group_id"], Value::Null);
    assert_eq!(db::relay_groups::group_of_target(&app.db, monitor).await.unwrap(), None);
}

#[tokio::test]
async fn a_group_without_an_available_relay_is_never_probed_by_the_server() {
    let (app, admin) = setup().await;
    let empty = {
        let reply = app.post("/api/relay-groups", json!({ "name": "Vide" }), Some(&admin)).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_i64().unwrap()
    };
    let monitor = create_monitor(&app, &admin, 9001, Some(empty)).await;
    let reply = app.post(&format!("/api/targets/{monitor}/probe"), json!({}), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert!(reply.body["error"].as_str().unwrap().contains("No relay of the group"));
    let unrouted = db::relay_groups::unrouted(&app.db).await.unwrap();
    assert_eq!(unrouted.get(&monitor).map(String::as_str), Some("Vide"));
}
