//! Haute disponibilité sur PostgreSQL : le verrou consultatif de l'actif.
//! Un seul serveur le tient ; une connexion coupée est rattrapée si le verrou
//! est resté libre, et vaut un verrou perdu si un autre l'a pris.
//!
//! Ne tourne qu'avec `DUMBMONIT_TEST_DATABASE_URL`, sur la base du test (les
//! verrous consultatifs sont propres à chaque base : les tests parallèles ne
//! se gênent pas).

use dumbmonit_server::db;
use dumbmonit_server::ha::pg_lock::{Check, PgLock};

use crate::common::database::url_of;

/// Coupe les sessions du verrou ouvertes sur la base du test, comme une
/// coupure réseau ou un redémarrage de PostgreSQL.
async fn cut(pool: &db::Db) {
    db::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE datname = current_database() AND application_name = 'dumbmonit-ha'",
    )
    .execute(pool)
    .await
    .unwrap();
    // La session se termine un peu après le signal : son verrou avec elle.
    for _ in 0..100 {
        let left: i64 = db::query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND application_name = 'dumbmonit-ha'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if left == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("la session du verrou ne s'est pas terminée");
}

#[tokio::test]
async fn pg_un_seul_actif_tient_le_verrou_et_le_perd_s_il_est_repris() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let Some(url) = url_of(&pool) else {
        eprintln!("sans DUMBMONIT_TEST_DATABASE_URL : test propre à PostgreSQL, sauté");
        return;
    };
    let options = db::postgres::connect_options(&url).unwrap();

    let mut active = PgLock::try_take(&options).await.unwrap().expect("verrou libre");
    assert!(PgLock::try_take(&options).await.unwrap().is_none(), "déjà tenu : pas d'actif");
    assert_eq!(active.check().await, Check::Held);

    // Connexion coupée, verrou resté libre : repris, l'actif continue.
    cut(&pool).await;
    assert_eq!(active.check().await, Check::Retaken);
    assert_eq!(active.check().await, Check::Held);

    // Connexion coupée et verrou pris par l'autre serveur entre-temps : perdu.
    cut(&pool).await;
    let other = PgLock::try_take(&options).await.unwrap().expect("libéré par la coupure");
    assert!(matches!(active.check().await, Check::Lost(_)));

    // Rendu par un arrêt propre : aussitôt disponible.
    other.release().await;
    let next = PgLock::try_take(&options).await.unwrap();
    assert!(next.is_some(), "rendu, le verrou se reprend tout de suite");
}
