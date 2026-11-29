//! Haute disponibilité sur PostgreSQL : le verrou consultatif de l'actif.
//! Un seul serveur le tient ; une connexion coupée est rattrapée si le verrou
//! est resté libre, et vaut un verrou perdu si un autre l'a pris. Une session
//! orpheline (hôte coupé net) le rend en quelques battements, et l'actif ne
//! se le dispute pas avec sa propre ancienne session.
//!
//! Ne tourne qu'avec `DUMBMONIT_TEST_DATABASE_URL`, sur la base du test (les
//! verrous consultatifs sont propres à chaque base : les tests parallèles ne
//! se gênent pas).

use dumbmonit_server::db;
use dumbmonit_server::ha::pg_lock::{Check, PgLock};

use std::time::Duration;

use crate::common::database::url_of;

/// Battement de l'actif en service.
const BEAT: Duration = Duration::from_secs(10);

/// Sessions du verrou ouvertes sur la base du test.
async fn sessions(pool: &db::Db) -> i64 {
    db::query_scalar(
        "SELECT COUNT(*) FROM pg_stat_activity
         WHERE datname = current_database() AND application_name = 'dumbmonit-ha'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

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
        if sessions(pool).await == 0 {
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

    let mut active = PgLock::try_take(&options, BEAT).await.unwrap().expect("verrou libre");
    assert!(PgLock::try_take(&options, BEAT).await.unwrap().is_none(), "déjà tenu : pas d'actif");
    assert_eq!(active.check().await, Check::Held);

    // Connexion coupée, verrou resté libre : repris, l'actif continue.
    cut(&pool).await;
    assert_eq!(active.check().await, Check::Retaken);
    assert_eq!(active.check().await, Check::Held);

    // Connexion coupée et verrou pris par l'autre serveur entre-temps : perdu.
    cut(&pool).await;
    let other = PgLock::try_take(&options, BEAT).await.unwrap().expect("libéré par la coupure");
    assert!(matches!(active.check().await, Check::Lost(_)));

    // Rendu par un arrêt propre : aussitôt disponible.
    other.release().await;
    let next = PgLock::try_take(&options, BEAT).await.unwrap();
    assert!(next.is_some(), "rendu, le verrou se reprend tout de suite");
}

#[tokio::test]
async fn pg_une_verification_en_echec_reprend_le_verrou_sur_sa_propre_session() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let Some(url) = url_of(&pool) else {
        eprintln!("sans DUMBMONIT_TEST_DATABASE_URL : test propre à PostgreSQL, sauté");
        return;
    };
    let options = db::postgres::connect_options(&url).unwrap();

    // Vérification hors délai alors que la session vit encore et tient le
    // verrou : l'actif ne doit pas se croire évincé par lui-même.
    let mut active = PgLock::try_take(&options, BEAT).await.unwrap().expect("verrou libre");
    assert_eq!(active.reconnect("simulated timeout").await, Check::Retaken);
    assert_eq!(sessions(&pool).await, 1, "l'ancienne session est terminée");
    assert_eq!(active.check().await, Check::Held);
    assert!(PgLock::try_take(&options, BEAT).await.unwrap().is_none(), "toujours tenu");
    active.release().await;
}

#[tokio::test]
async fn pg_une_session_orpheline_rend_le_verrou_en_quelques_battements() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::common::open_db(&dir.path().join("dumbmonit.db")).await;
    let Some(url) = url_of(&pool) else {
        eprintln!("sans DUMBMONIT_TEST_DATABASE_URL : test propre à PostgreSQL, sauté");
        return;
    };
    let options = db::postgres::connect_options(&url).unwrap();

    // Actif figé ou injoignable : plus aucune requête sur sa connexion. Avec un
    // battement de 100 ms, PostgreSQL termine la session après 300 ms d'inactivité.
    let mut ghost = PgLock::try_take(&options, Duration::from_millis(100))
        .await
        .unwrap()
        .expect("verrou libre");
    assert!(PgLock::try_take(&options, BEAT).await.unwrap().is_none(), "tenu par l'actif");
    let mut taken = None;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        taken = PgLock::try_take(&options, BEAT).await.unwrap();
        if taken.is_some() {
            break;
        }
    }
    let other = taken.expect("la session orpheline a rendu le verrou");
    assert!(matches!(ghost.check().await, Check::Lost(_)), "repris par l'autre serveur");
    other.release().await;
}
