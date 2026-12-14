//! Meraki, PAN-OS, SonicWall, UniFi Protect, node_exporter, la prise Shelly et
//! Speedtest Tracker sont de nouveau livrés : leurs règles sont des règles
//! livrées comme les autres, la table des paquets installés n'existe plus, et
//! une cible restée au type d'un ancien paquet (`pack.meraki`, par exemple dans
//! une vieille sauvegarde) reprend le type livré sans perdre son identifiant
//! chiffré ni ses réglages (ce que fait aussi la migration 0640).

use dumbmonit_server::db::Db;
use dumbmonit_server::{db, packs};

async fn target(pool: &Db, kind: &str, address: &str, tags: &str) -> i64 {
    db::query_scalar(
        "INSERT INTO targets (name, address, kind, tags, credential_enc, last_error) \
         VALUES (?, ?, ?, ?, ?, 'Install the community pack') RETURNING id",
    )
    .bind(format!("{kind} {address}"))
    .bind(address)
    .bind(kind)
    .bind(tags)
    .bind(vec![1u8, 2, 3, 4])
    .fetch_one(pool)
    .await
    .expect("cible")
}

#[tokio::test]
async fn les_cibles_des_anciens_paquets_reprennent_le_type_livre() {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join(db::DATABASE_FILE)).await;

    let meraki =
        target(&pool, "pack.meraki", "api.meraki.com", r#"{"organization":"549236"}"#).await;
    let plug = target(&pool, "pack.shelly-plug", "192.168.1.50", "{}").await;
    let other = target(&pool, "omada", "omada.lan", "{}").await;
    // Une cible du type livré existe déjà à cette adresse : l'ancienne ne peut
    // pas prendre son type, elle reste telle quelle.
    target(&pool, "sonicwall", "fw.lan", "{}").await;
    let clash = target(&pool, "pack.sonicwall", "fw.lan", "{}").await;

    assert_eq!(packs::rename_legacy_kinds(&pool).await.expect("renommage"), 2);

    let row = |id: i64| {
        let pool = pool.clone();
        async move {
            db::query("SELECT kind, tags, credential_enc, last_error FROM targets WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("cible relue")
        }
    };
    let renamed = row(meraki).await;
    assert_eq!(renamed.get::<String, _>("kind"), "meraki");
    assert_eq!(renamed.get::<Vec<u8>, _>("credential_enc"), [1, 2, 3, 4]);
    assert_eq!(renamed.get::<String, _>("tags"), r#"{"organization":"549236"}"#);
    assert!(renamed.get::<Option<String>, _>("last_error").is_none());
    assert_eq!(row(plug).await.get::<String, _>("kind"), "shelly_plug");
    assert_eq!(row(other).await.get::<String, _>("kind"), "omada");
    assert_eq!(row(clash).await.get::<String, _>("kind"), "pack.sonicwall");

    // Une seconde passe ne trouve plus rien.
    assert_eq!(packs::rename_legacy_kinds(&pool).await.expect("seconde passe"), 0);
}

#[tokio::test]
async fn leurs_regles_sont_des_regles_livrees_et_la_table_des_paquets_est_partie() {
    let dir = tempfile::tempdir().expect("répertoire temporaire");
    let pool = crate::common::open_db(&dir.path().join(db::DATABASE_FILE)).await;

    assert!(
        db::query("SELECT id FROM packs").fetch_optional(&pool).await.is_err(),
        "la migration 0640 retire la table des paquets installés"
    );

    db::alerts::seed_builtin_rules(&pool).await.expect("règles livrées");
    for uid in ["meraki_device_offline", "paloalto_cpu_high", "shelly_plug_overheating"] {
        let builtin: i64 = db::query_scalar("SELECT builtin FROM alert_rules WHERE uid = ?")
            .bind(uid)
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|error| panic!("{uid}: {error}"));
        assert_eq!(builtin, 1, "{uid}");
    }
    let legacy: i64 = db::query_scalar("SELECT COUNT(*) FROM alert_rules WHERE uid LIKE 'pack:%'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(legacy, 0);
}
