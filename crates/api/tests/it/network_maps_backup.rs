//! Les cartes réseau dessinées voyagent avec la sauvegarde : équipements
//! désignés par type + adresse, fond en base64, relire le même lot ne change rien.

use dumbmonit_server::backup::{ExportOptions, RestoreReport, collect, restore};
use dumbmonit_server::db;
use dumbmonit_server::web::network_maps::{self as maps, MapInput, Placed};

async fn instance(
    dir: &tempfile::TempDir,
) -> (crate::common::TestDb, dumbmonit_server::crypto::Cipher) {
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let cipher = db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.expect("clé");
    (pool, cipher)
}

fn counts(report: &RestoreReport, name: &str) -> (usize, usize, usize) {
    let section = report.sections.iter().find(|s| s.section == name).expect("section");
    (section.created, section.updated, section.skipped)
}

fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&[7; 16]);
    bytes
}

fn placed(node: &str, x: f64, y: f64) -> Placed {
    Placed { node: node.to_string(), x, y }
}

#[tokio::test]
async fn les_cartes_dessinees_sont_restaurees() {
    let source_dir = tempfile::tempdir().unwrap();
    let (source, cipher) = instance(&source_dir).await;
    // Des identifiants qui ne seront pas ceux de l'instance restaurée.
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags)
         VALUES (40, 'sw', '10.0.5.2', 'dummy', 60, 1, '{}'),
                (41, 'nas', '10.0.5.10', 'dummy', 60, 1, '{}'),
                (42, 'pve', '10.0.5.20', 'dummy', 60, 1, '{}')",
    )
    .execute(&source)
    .await
    .unwrap();
    let mut tx = source.begin().await.unwrap();
    let input = MapInput {
        name: "Salle".into(),
        width: 800,
        height: 400,
        links: "all".into(),
        nodes: vec![placed("t40", 0.1, 0.2), placed("t41", 0.6, 0.4), placed("g42:web", 0.9, 0.9)],
    };
    let id = maps::insert(&mut tx, &input, "admin").await.expect("carte");
    maps::set_background(&mut tx, id, "image/png", &png(), 800, 400).await.expect("fond");
    let bare = MapInput { name: "Nue".into(), nodes: vec![], links: "network".into(), ..input };
    maps::insert(&mut tx, &bare, "admin").await.expect("seconde carte");
    tx.commit().await.unwrap();

    let lot = collect(&source, &cipher, ExportOptions::default()).await.expect("export");
    assert_eq!(lot.network_maps.len(), 2);
    assert_eq!(lot.summary().get("network_maps"), Some(&2));
    let salle = lot.network_maps.iter().find(|m| m.name == "Salle").expect("Salle");
    assert_eq!(salle.nodes.len(), 3);
    let guest = salle.nodes.iter().find(|p| p.node.child.is_some()).expect("l'invité");
    assert_eq!(guest.node.target, "dummy|10.0.5.20", "désigné par son hyperviseur");
    assert_eq!(guest.node.child.as_deref(), Some("g:web"));
    assert!(
        salle.nodes.iter().any(|p| p.node.target == "dummy|10.0.5.2" && p.node.child.is_none())
    );
    assert!(salle.background.is_some());

    let target_dir = tempfile::tempdir().unwrap();
    let (pool, cipher) = instance(&target_dir).await;
    // Les trois équipements existent déjà là-bas, sous d'autres numéros.
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags)
         VALUES (7, 'sw', '10.0.5.2', 'dummy', 60, 1, '{}'),
                (8, 'nas', '10.0.5.10', 'dummy', 60, 1, '{}'),
                (9, 'pve', '10.0.5.20', 'dummy', 60, 1, '{}')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let report = restore(&pool, &cipher, &lot, true).await.expect("restauration");
    assert_eq!(counts(&report, "network_maps"), (2, 0, 0), "{report:#?}");

    let maps_back = maps::list(&pool).await.unwrap();
    assert_eq!(maps_back.len(), 2);
    let salle_id = maps_back.iter().find(|m| m.name == "Salle").unwrap().id;
    let detail = maps::get(&pool, salle_id).await.unwrap().unwrap();
    assert_eq!((detail.summary.width, detail.summary.height), (800, 400));
    assert_eq!(detail.summary.links, "all");
    let nodes: Vec<(&str, f64, f64)> =
        detail.nodes.iter().map(|p| (p.node.as_str(), p.x, p.y)).collect();
    assert_eq!(nodes, [("g9:web", 0.9, 0.9), ("t7", 0.1, 0.2), ("t8", 0.6, 0.4)]);
    let (kind, bytes) = maps::background(&pool, salle_id).await.unwrap().expect("fond");
    assert_eq!((kind.as_str(), bytes), ("image/png", png()));

    // Relire le même lot ne change rien.
    let again = restore(&pool, &cipher, &lot, true).await.expect("seconde restauration");
    assert_eq!(counts(&again, "network_maps"), (0, 0, 2), "{again:#?}");

    // Une carte modifiée dans le lot remplace celle de l'instance.
    let mut changed = lot.clone();
    let salle = changed.network_maps.iter_mut().find(|m| m.name == "Salle").unwrap();
    for placed in &mut salle.nodes {
        if placed.node.child.is_some() {
            placed.x = 0.5;
        }
    }
    salle.background = None;
    let report = restore(&pool, &cipher, &changed, true).await.expect("mise à jour");
    assert_eq!(counts(&report, "network_maps"), (0, 1, 1), "{report:#?}");
    let detail = maps::get(&pool, salle_id).await.unwrap().unwrap();
    assert!(!detail.summary.has_background);
    assert!(detail.nodes.iter().any(|p| p.node == "g9:web" && p.x == 0.5));

    // Supprimer l'équipement retire son nœud de la carte.
    db::query("DELETE FROM targets WHERE id = 8").execute(&pool).await.unwrap();
    assert_eq!(maps::get(&pool, salle_id).await.unwrap().unwrap().nodes.len(), 2);
}

#[tokio::test]
async fn un_lot_edite_ne_contourne_pas_les_controles() {
    let dir = tempfile::tempdir().unwrap();
    let (pool, cipher) = instance(&dir).await;
    db::query(
        "INSERT INTO targets (id, name, address, kind, interval_secs, enabled, tags)
         VALUES (1, 'sw', '10.0.5.2', 'dummy', 60, 1, '{}')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut lot = collect(&pool, &cipher, ExportOptions::default()).await.expect("export");
    let doc = |name: &str, target: &str| {
        serde_json::from_value::<maps::NetworkMapDoc>(serde_json::json!({
            "name": name,
            "nodes": [{ "node": { "target": target }, "x": 0.5, "y": 0.5 }]
        }))
        .expect("document")
    };
    // Une carte sans nom, et une carte dont l'équipement n'existe pas ici.
    lot.network_maps = vec![doc("  ", "dummy|10.0.5.2"), doc("Orpheline", "dummy|10.9.9.9")];
    let report = restore(&pool, &cipher, &lot, true).await.expect("restauration");
    let section = report.sections.iter().find(|s| s.section == "network_maps").expect("section");
    assert_eq!((section.created, section.skipped), (1, 1), "{section:?}");
    assert!(!section.notes.is_empty());
    let kept = maps::list(&pool).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "Orpheline");
    assert_eq!(kept[0].node_count, 0, "le nœud d'un équipement absent est laissé de côté");
}
