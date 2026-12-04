//! Moniteurs enfants automatiques, par l'API réelle et un VictoriaMetrics
//! factice : réglage, aperçu, synchronisation — et surtout aucun doublon. Un
//! moniteur existant de la même machine est lié, pas doublé ; deux
//! synchronisations simultanées ou répétées, deux parents du même cluster et
//! une migration entre nœuds ne créent jamais un second moniteur ; un enfant
//! disparu est marqué, mis en pause, et supprimé seulement après le délai.
//! Une VM vSphere déplacée par vMotion garde son moniteur et change d'ESXi.

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::get;
use dumbmonit_server::db;
use dumbmonit_server::db::Db;
use serde_json::{Map, Value, json};

use common::TestApp;

/// Un VictoriaMetrics dont les séries changent en cours de test.
#[derive(Clone, Default)]
struct Fake {
    series: Arc<Mutex<Vec<Value>>>,
    /// Réponse à `tlast_over_time` (dates des séries de placement) ; absente,
    /// toute requête reçoit `series`.
    placements: Arc<Mutex<Option<Vec<Value>>>>,
}

impl Fake {
    async fn start() -> (Self, String) {
        let fake = Self::default();
        let served = fake.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("port libre");
        let address = listener.local_addr().expect("adresse");
        let router = Router::new().route(
            "/api/v1/query",
            get(move |Query(params): Query<HashMap<String, String>>| {
                let query = params.get("query").cloned().unwrap_or_default();
                let placements = served.placements.lock().expect("dates").clone();
                let result = match placements {
                    Some(placements) if query.starts_with("tlast_over_time") => placements,
                    _ => served.series.lock().expect("séries").clone(),
                };
                async move {
                    axum::Json(json!({
                        "status": "success",
                        "data": { "resultType": "vector", "result": result }
                    }))
                }
            }),
        );
        tokio::spawn(async move {
            axum::serve(listener, router).await.expect("faux VictoriaMetrics");
        });
        (fake, format!("http://{address}"))
    }

    fn set(&self, series: Vec<Value>) {
        *self.series.lock().expect("séries") = series;
    }

    fn set_placements(&self, placements: Vec<Value>) {
        *self.placements.lock().expect("dates") = Some(placements);
    }
}

fn serie(metric: &str, target: i64, labels: &[(&str, &str)], value: &str) -> Value {
    let mut map = Map::new();
    map.insert("__name__".into(), json!(format!("dumbmonit_{metric}")));
    map.insert("target".into(), json!(target.to_string()));
    for (key, val) in labels {
        map.insert((*key).into(), json!(val));
    }
    json!({ "metric": map, "value": [1.0, value] })
}

/// Un invité : VMID, nom, nœud, adresse IP (vide : aucune).
type Guest<'a> = (&'a str, &'a str, &'a str, &'a str);

/// Ce que publie un moniteur Proxmox du cluster `lab`.
fn cluster(target: i64, nodes: &[&str], guests: &[Guest<'_>], lxc: &[&str]) -> Vec<Value> {
    let mut out = vec![serie("proxmox_cluster_quorate", target, &[("cluster", "lab")], "1")];
    for node in nodes {
        out.push(serie("proxmox_node_up", target, &[("node", node)], "1"));
    }
    for (vmid, name, node, ip) in guests {
        let kind = if lxc.contains(vmid) { "lxc" } else { "qemu" };
        let labels = [("vmid", *vmid), ("name", *name), ("node", *node), ("type", kind)];
        out.push(serie("proxmox_guest_running", target, &labels, "1"));
        if !ip.is_empty() {
            let labels = [("vmid", *vmid), ("ip", *ip)];
            out.push(serie("proxmox_guest_ip_info", target, &labels, "1"));
        }
    }
    out
}

async fn lab() -> (TestApp, String, Fake) {
    let (fake, url) = Fake::start().await;
    let app = common::setup_with(move |config| config.victoria_url = Some(url)).await;
    app.create_admin().await;
    let admin = app.admin_cookie().await;
    (app, admin, fake)
}

async fn insert(pool: &Db, name: &str, address: &str, kind: &str) -> i64 {
    db::query_scalar("INSERT INTO targets (name, address, kind) VALUES (?, ?, ?) RETURNING id")
        .bind(name)
        .bind(address)
        .bind(kind)
        .fetch_one(pool)
        .await
        .expect("moniteur")
}

/// Un agent installé sur une machine qui se nomme `hostname`.
async fn agent(pool: &Db, name: &str, hostname: &str) -> i64 {
    let key = format!("machine-{name}");
    let id = insert(pool, name, &key, "agent").await;
    db::query("INSERT INTO agent_hosts (target_id, agent_key, hostname) VALUES (?, ?, ?)")
        .bind(id)
        .bind(&key)
        .bind(hostname)
        .execute(pool)
        .await
        .expect("machine");
    id
}

async fn ping_at(pool: &Db, address: &str) -> Vec<i64> {
    db::query_scalar("SELECT id FROM targets WHERE kind = 'ping' AND address = ? ORDER BY id")
        .bind(address)
        .fetch_all(pool)
        .await
        .expect("lecture")
}

async fn parent_of(pool: &Db, id: i64) -> Option<i64> {
    db::query_scalar("SELECT parent_id FROM targets WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("parent")
}

async fn count(pool: &Db, sql: &'static str) -> i64 {
    db::query_scalar(sql).fetch_one(pool).await.expect("décompte")
}

async fn enable(app: &TestApp, admin: &str, id: i64, rules: Value) {
    let uri = format!("/api/targets/{id}/auto-children");
    let reply = app.put(&uri, json!({ "enabled": true, "rules": rules }), Some(admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["enabled"], true);
}

async fn sync(app: &TestApp, admin: &str, id: i64) -> Value {
    let path = format!("/api/targets/{id}/auto-children/sync");
    let reply = app.post(&path, json!({}), Some(admin));
    let reply = reply.await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

fn step<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("{name} absent : {report}"))
}

#[tokio::test]
async fn lapercu_puis_la_synchronisation_lient_lexistant_et_ne_creent_quune_fois() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "pve", "https://pve1.lab.lan:8006", "proxmox").await;
    let db_ping = insert(&pool, "db ping", "10.0.0.51", "ping").await;
    let dns_agent = agent(&pool, "dns-agent", "dns.lab.lan").await;
    fake.set(cluster(
        root,
        &["pve1", "pve2"],
        &[
            ("100", "web", "pve1", "10.0.0.50"),
            ("101", "db", "pve2", "10.0.0.51"),
            ("102", "dns", "pve2", ""),
        ],
        &["102"],
    ));

    let uri = format!("/api/targets/{root}/auto-children");
    let settings = app.get(&uri, Some(&admin)).await;
    assert_eq!(settings.status, StatusCode::OK);
    assert_eq!(settings.body["supported"], true);
    assert_eq!(settings.body["enabled"], false);
    assert_eq!(settings.body["rules"]["grace_days"], 7);

    // Aperçu : rien n'est écrit.
    let preview = app.post(&format!("{uri}/preview"), json!({}), Some(&admin)).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.body);
    let plan = &preview.body;
    assert_eq!(plan["observed"], true);
    assert_eq!(step(plan, "pve1")["reason"], "represented_by_parent", "{plan}");
    assert_eq!(step(plan, "pve2")["action"], "create");
    assert_eq!(step(plan, "pve2")["address"], "pve2.lab.lan");
    assert_eq!(step(plan, "web")["action"], "create");
    assert_eq!(step(plan, "web")["parent_id"], root);
    assert_eq!(step(plan, "db")["action"], "link");
    assert_eq!(step(plan, "db")["target_id"], db_ping);
    assert_eq!(step(plan, "db")["matched_by"], "ip");
    assert_eq!(step(plan, "db")["parent_name"], "pve2");
    assert_eq!(step(plan, "dns")["action"], "link");
    assert_eq!(step(plan, "dns")["matched_by"], "agent");
    assert!(ping_at(&pool, "10.0.0.50").await.is_empty(), "un aperçu n'écrit rien");

    // Pas de synchronisation tant que ce n'est pas activé.
    let refused = app.post(&format!("{uri}/sync"), json!({}), Some(&admin)).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);

    enable(&app, &admin, root, json!({})).await;
    let done = sync(&app, &admin, root).await;
    assert_eq!(done["outcome"]["created"], 2, "{done}");
    assert_eq!(done["outcome"]["linked"], 2, "{done}");

    let pve2 = ping_at(&pool, "pve2.lab.lan").await;
    let web = ping_at(&pool, "10.0.0.50").await;
    assert_eq!((pve2.len(), web.len()), (1, 1));
    assert_eq!(ping_at(&pool, "10.0.0.51").await, [db_ping], "le ping existant n'est pas doublé");
    assert_eq!(parent_of(&pool, pve2[0]).await, Some(root));
    assert_eq!(parent_of(&pool, web[0]).await, Some(root), "pve1 est le parent lui-même");
    assert_eq!(parent_of(&pool, db_ping).await, Some(pve2[0]));
    assert_eq!(parent_of(&pool, dns_agent).await, Some(pve2[0]));

    // Répétée, la synchronisation ne fait plus rien.
    let total = count(&pool, "SELECT COUNT(*) FROM targets").await;
    let again = sync(&app, &admin, root).await;
    let outcome = &again["outcome"];
    assert_eq!((outcome["created"].as_i64(), outcome["linked"].as_i64()), (Some(0), Some(0)));
    assert_eq!(step(&again, "web")["action"], "keep");

    // Deux synchronisations simultanées non plus.
    let (one, two) = tokio::join!(sync(&app, &admin, root), sync(&app, &admin, root));
    assert_eq!(one["outcome"]["created"], 0);
    assert_eq!(two["outcome"]["created"], 0);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM targets").await, total);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM auto_children").await, 4);

    let settings = app.get(&uri, Some(&admin)).await;
    assert_eq!(settings.body["children"], 4);
    assert!(settings.body["last_sync_at"].is_string());
}

#[tokio::test]
async fn deux_parents_du_meme_cluster_et_une_migration_ne_doublent_rien() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let first = insert(&pool, "pve1 api", "https://pve1.lab.lan:8006", "proxmox").await;
    let second = insert(&pool, "pve2 api", "https://pve2.lab.lan:8006", "proxmox").await;
    let guests = [("100", "web", "pve1", "10.0.0.50"), ("200", "dns", "pve2", "10.0.0.53")];
    let publish = |guests: &[Guest<'_>]| {
        let mut all = cluster(first, &["pve1", "pve2", "pve3"], guests, &["200"]);
        all.extend(cluster(second, &["pve1", "pve2", "pve3"], guests, &["200"]));
        all
    };
    fake.set(publish(&guests));
    enable(&app, &admin, first, json!({})).await;
    enable(&app, &admin, second, json!({})).await;

    // Les deux à la fois, puis chacun une seconde fois.
    tokio::join!(sync(&app, &admin, first), sync(&app, &admin, second));
    sync(&app, &admin, second).await;
    sync(&app, &admin, first).await;
    let web = ping_at(&pool, "10.0.0.50").await;
    assert_eq!(web.len(), 1, "une seule VM web");
    assert_eq!(ping_at(&pool, "10.0.0.53").await.len(), 1, "un seul conteneur dns");
    assert_eq!(ping_at(&pool, "pve3.lab.lan").await.len(), 1, "un seul nœud pve3");
    for node in ["pve1.lab.lan", "pve2.lab.lan"] {
        assert!(ping_at(&pool, node).await.len() <= 1, "{node} en double");
    }
    let total = count(&pool, "SELECT COUNT(*) FROM targets").await;

    // La VM migre vers pve3 : même moniteur, nouveau parent.
    let pve3 = ping_at(&pool, "pve3.lab.lan").await[0];
    let moved = [("100", "web", "pve3", "10.0.0.50"), ("200", "dns", "pve2", "10.0.0.53")];
    fake.set(publish(&moved));
    for _ in 0..2 {
        for root in [first, second] {
            let report = sync(&app, &admin, root).await;
            assert_eq!(report["outcome"]["created"], 0, "{report}");
        }
        assert_eq!(ping_at(&pool, "10.0.0.50").await, web);
        assert_eq!(parent_of(&pool, web[0]).await, Some(pve3), "suit sa migration, une fois");
    }
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM targets").await, total);
}

#[tokio::test]
async fn un_disparu_est_mis_en_pause_puis_supprime_apres_le_delai() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "pve", "https://10.0.0.2:8006", "proxmox").await;
    let legacy = insert(&pool, "legacy", "10.0.0.60", "ping").await;
    let both = [("100", "web", "pve", "10.0.0.50"), ("101", "old", "pve", "10.0.0.60")];
    fake.set(cluster(root, &["pve"], &both, &[]));
    enable(&app, &admin, root, json!({ "grace_days": 3 })).await;
    sync(&app, &admin, root).await;
    let web = ping_at(&pool, "10.0.0.50").await[0];

    // Le parent ne publie plus rien (injoignable) : personne ne disparaît.
    fake.set(Vec::new());
    let report = sync(&app, &admin, root).await;
    assert_eq!(report["observed"], false);
    assert_eq!(report["outcome"]["marked"], 0);

    // Les deux invités ont été supprimés de l'hyperviseur.
    fake.set(vec![serie("proxmox_node_up", root, &[("node", "pve")], "1")]);
    let report = sync(&app, &admin, root).await;
    assert_eq!(report["outcome"]["marked"], 2, "{report}");
    let enabled = |id: i64| {
        let pool = pool.clone();
        async move {
            let on: i64 = db::query_scalar("SELECT enabled FROM targets WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("état");
            on == 1
        }
    };
    assert!(!enabled(web).await, "le moniteur créé est mis en pause");
    assert!(enabled(legacy).await, "le moniteur existant n'est pas touché");
    assert_eq!(step(&report, "web")["action"], "missing");

    // Un jour plus tard : rien n'est supprimé.
    db::query("UPDATE auto_children SET missing_since = ? WHERE missing_since IS NOT NULL")
        .bind(db::timestamp(chrono::Utc::now() - chrono::TimeDelta::days(1)))
        .execute(&pool)
        .await
        .expect("date");
    sync(&app, &admin, root).await;
    assert_eq!(ping_at(&pool, "10.0.0.50").await, [web]);

    // Au-delà du délai : le moniteur créé est supprimé, l'existant seulement délié.
    db::query("UPDATE auto_children SET missing_since = ? WHERE missing_since IS NOT NULL")
        .bind(db::timestamp(chrono::Utc::now() - chrono::TimeDelta::days(4)))
        .execute(&pool)
        .await
        .expect("date");
    let report = sync(&app, &admin, root).await;
    assert_eq!(report["outcome"]["removed"], 1, "{report}");
    assert_eq!(report["outcome"]["released"], 1, "{report}");
    assert!(ping_at(&pool, "10.0.0.50").await.is_empty());
    assert_eq!(ping_at(&pool, "10.0.0.60").await, [legacy]);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM auto_children").await, 0);
}

#[tokio::test]
async fn un_retour_avant_le_delai_reactive_le_meme_moniteur() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "pve", "https://10.0.0.2:8006", "proxmox").await;
    let present = cluster(root, &["pve"], &[("100", "web", "pve", "10.0.0.50")], &[]);
    fake.set(present.clone());
    enable(&app, &admin, root, json!({})).await;
    sync(&app, &admin, root).await;
    let web = ping_at(&pool, "10.0.0.50").await;

    fake.set(cluster(root, &["pve"], &[], &[]));
    sync(&app, &admin, root).await;
    fake.set(present);
    let report = sync(&app, &admin, root).await;
    assert_eq!(report["outcome"]["updated"], 1, "{report}");
    assert_eq!(ping_at(&pool, "10.0.0.50").await, web);
    let on: i64 = db::query_scalar("SELECT enabled FROM targets WHERE id = ?")
        .bind(web[0])
        .fetch_one(&pool)
        .await
        .expect("état");
    assert_eq!(on, 1, "remis en route");
}

#[tokio::test]
async fn un_moniteur_supprime_a_la_main_nest_pas_recree() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "pve", "https://10.0.0.2:8006", "proxmox").await;
    fake.set(cluster(root, &["pve"], &[("100", "web", "pve", "10.0.0.50")], &[]));
    enable(&app, &admin, root, json!({})).await;
    sync(&app, &admin, root).await;
    let web = ping_at(&pool, "10.0.0.50").await[0];

    let reply = app.delete(&format!("/api/targets/{web}"), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let report = sync(&app, &admin, root).await;
    assert_eq!(step(&report, "web")["reason"], "dismissed");
    assert!(ping_at(&pool, "10.0.0.50").await.is_empty());
}

#[tokio::test]
async fn les_regles_trient_et_les_reglages_invalides_sont_refuses() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "pve", "https://10.0.0.2:8006", "proxmox").await;
    let guests = [("100", "web01", "pve", "10.0.0.50"), ("101", "test-db", "pve", "10.0.0.51")];
    fake.set(cluster(root, &["pve"], &guests, &[]));

    let uri = format!("/api/targets/{root}/auto-children");
    let rules = json!({ "rules": { "exclude": ["test-*"] } });
    let preview = app.post(&format!("{uri}/preview"), rules, Some(&admin)).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.body);
    let names: Vec<&str> = preview.body["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert_eq!(names, ["web01"]);

    let bad = app.put(&uri, json!({ "enabled": true, "rules": { "grace_days": 0 } }), Some(&admin));
    assert_eq!(bad.await.status, StatusCode::BAD_REQUEST);
    let rules = json!({ "nodes": false, "vms": false, "containers": false });
    let none = app.put(&uri, json!({ "enabled": true, "rules": rules }), Some(&admin)).await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST);
    // Un motif vide ne veut pas dire « tous » : refusé à l'enregistrement.
    let blank = json!({ "enabled": true, "rules": { "include": [""] } });
    let reply = app.put(&uri, blank, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    // Un réglage enregistré laisse une trace d'audit.
    let saved = json!({ "enabled": true, "rules": { "include": ["web*"] } });
    let reply = app.put(&uri, saved, Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    assert!(audit.body.to_string().contains("auto_children.enabled"), "{}", audit.body);

    let other = insert(&pool, "site", "https://example.com", "http").await;
    let other_uri = format!("/api/targets/{other}/auto-children");
    let reply = app.put(&other_uri, json!({ "enabled": true }), Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let reply = app.get(&other_uri, Some(&admin)).await;
    assert_eq!(reply.body["supported"], false);

    let viewer = app.viewer_cookie(&admin).await;
    let reply = app.put(&uri, json!({ "enabled": true }), Some(&viewer)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get(&uri, Some(&viewer)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn une_vm_vsphere_se_range_sous_son_esxi_et_le_suit_apres_un_vmotion() {
    let (app, admin, fake) = lab().await;
    let pool = app.db.db();
    let root = insert(&pool, "vcenter", "https://vcenter.lab.lan", "vsphere").await;
    let host = |esxi: &str| serie("vsphere_host_connection_state", root, &[("esxi", esxi)], "0");
    let runs_on =
        |esxi: &str| serie("vsphere_vm_host_info", root, &[("vm", "web01"), ("esxi", esxi)], "1");
    let mut published = vec![
        host("esx1.lab.lan"),
        host("esx2.lab.lan"),
        serie("vsphere_vm_power_state", root, &[("vm", "web01")], "0"),
        serie("vsphere_vm_ip_info", root, &[("vm", "web01"), ("ip", "10.0.0.70")], "1"),
    ];
    let mut before = published.clone();
    before.push(runs_on("esx1.lab.lan"));
    fake.set(before);
    enable(&app, &admin, root, json!({})).await;
    let done = sync(&app, &admin, root).await;
    assert_eq!(done["outcome"]["created"], 3, "deux ESXi et la VM : {done}");
    let esx1 = ping_at(&pool, "esx1.lab.lan").await;
    let esx2 = ping_at(&pool, "esx2.lab.lan").await;
    let web = ping_at(&pool, "10.0.0.70").await;
    assert_eq!((esx1.len(), esx2.len(), web.len()), (1, 1, 1));
    assert_eq!(parent_of(&pool, web[0]).await, Some(esx1[0]), "rangée sous son ESXi");
    let total = count(&pool, "SELECT COUNT(*) FROM targets").await;

    // vMotion vers esx2 : l'ancienne série reste dans la fenêtre, lue en
    // premier ; sa date dit qu'elle est dépassée.
    let (old, new) = (runs_on("esx1.lab.lan"), runs_on("esx2.lab.lan"));
    let dated = |line: &Value, at: f64| json!({ "metric": line["metric"].clone(), "value": [1.0, at.to_string()] });
    fake.set_placements(vec![dated(&old, 1_000.0), dated(&new, 1_600.0)]);
    published.extend([old, new]);
    fake.set(published);
    for _ in 0..2 {
        let report = sync(&app, &admin, root).await;
        assert_eq!(report["outcome"]["created"], 0, "{report}");
        assert_eq!(ping_at(&pool, "10.0.0.70").await, web, "même moniteur");
        assert_eq!(parent_of(&pool, web[0]).await, Some(esx2[0]), "suit le vMotion");
    }
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM targets").await, total);
}
