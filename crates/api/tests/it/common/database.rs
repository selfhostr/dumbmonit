//! Base des tests d'intégration : un fichier SQLite dans le répertoire
//! temporaire du test, ou, si `DUMBMONIT_TEST_DATABASE_URL` désigne un serveur
//! PostgreSQL, une base propre au test.
//!
//! Avec PostgreSQL, une base modèle est migrée une fois par version du schéma
//! (`dmt_tpl_<empreinte>`), puis chaque test reçoit la sienne par
//! `CREATE DATABASE … TEMPLATE`, supprimée quand le dernier [`TestDb`] qui la
//! désigne disparaît. Les tests restent parallèles. Le même chemin rouvert
//! donne la même base, comme un fichier SQLite rouvert.

use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use dumbmonit_server::db::{self, Db, Executor, Target};
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection};

/// Variable qui désigne le serveur PostgreSQL des tests (une base
/// d'administration, `postgres` en général).
pub const TEST_DATABASE_URL: &str = "DUMBMONIT_TEST_DATABASE_URL";

/// Connexions par base de test : comme `db::open` sur SQLite.
const POOL_SIZE: u32 = 4;

/// URL du serveur PostgreSQL des tests, s'il y en a un.
pub fn postgres_url() -> Option<String> {
    std::env::var(TEST_DATABASE_URL)
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| url.starts_with("postgres://") || url.starts_with("postgresql://"))
}

/// Vrai (et le dit) quand le test, propre à SQLite, doit être sauté parce que
/// la suite tourne sur PostgreSQL. `reason` dit pourquoi il n'a pas de sens
/// sur PostgreSQL.
pub fn sqlite_only(reason: &str) -> bool {
    if postgres_url().is_some() {
        eprintln!("test propre à SQLite, sauté sur PostgreSQL : {reason}");
        return true;
    }
    false
}

/// Base d'un test. Se lit comme un [`Db`] (`&pool`, `pool.clone()`), et
/// supprime la base PostgreSQL du test quand la dernière poignée disparaît.
pub struct TestDb {
    db: Db,
    key: Option<PathBuf>,
}

impl TestDb {
    /// Le [`Db`] lui-même, pour qui le veut par valeur.
    pub fn db(&self) -> Db {
        self.db.clone()
    }
}

impl Deref for TestDb {
    type Target = Db;

    fn deref(&self) -> &Db {
        &self.db
    }
}

impl From<Db> for TestDb {
    fn from(db: Db) -> Self {
        Self { db, key: None }
    }
}

impl<'c> Executor<'c> for &'c TestDb {
    fn target(self) -> Target<'c> {
        (&self.db).target()
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let Some(key) = self.key.take() else { return };
        let name = {
            let mut open = OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(entry) = open.get_mut(&key) else { return };
            entry.1 -= 1;
            if entry.1 > 0 {
                return;
            }
            open.remove(&key).map(|(name, _)| name)
        };
        if let Some(name) = name {
            // Pas tout de suite : un `Db` cloné (état de l'application, tâche de
            // fond) peut survivre à sa poignée le temps de la fin du test. La base
            // part au plus tôt deux minutes après, depuis une ouverture suivante ;
            // celles du dernier test partent au lancement d'après ([`remove_stale`]).
            RELEASED
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((name, Instant::now()));
        }
    }
}

/// Bases PostgreSQL ouvertes, par chemin : nom et nombre de poignées.
static OPEN: LazyLock<Mutex<HashMap<PathBuf, (String, usize)>>> = LazyLock::new(Mutex::default);
static COUNTER: AtomicU64 = AtomicU64::new(0);
/// Bases dont la dernière poignée a disparu, et depuis quand.
static RELEASED: LazyLock<Mutex<Vec<(String, Instant)>>> = LazyLock::new(Mutex::default);
/// Délai avant de supprimer une base relâchée.
const DROP_AFTER: Duration = Duration::from_secs(120);
static TEMPLATE: OnceLock<String> = OnceLock::new();

/// Ouvre (et migre) la base du test désignée par `path`.
pub async fn open(path: &Path) -> TestDb {
    if postgres_url().is_none() {
        return db::open(path).await.expect("ouverture de la base").into();
    }
    let template = template();
    drop_released();
    let key = path.to_path_buf();
    let existing = {
        let mut open = OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        open.get_mut(&key).map(|entry| {
            entry.1 += 1;
            entry.0.clone()
        })
    };
    let name = match existing {
        Some(name) => name,
        None => {
            let id = COUNTER.fetch_add(1, Ordering::SeqCst);
            let name = format!("dmt_{}_{id}", std::process::id());
            let mut admin = admin().await;
            let sql = format!("CREATE DATABASE \"{name}\" TEMPLATE \"{template}\"");
            sqlx::query(AssertSqlSafe(sql))
                .execute(&mut admin)
                .await
                .expect("création de la base du test");
            // Base jetable : pas d'attente de l'écriture du journal à chaque validation.
            let sql = format!("ALTER DATABASE \"{name}\" SET synchronous_commit = off");
            let _ = sqlx::query(AssertSqlSafe(sql)).execute(&mut admin).await;
            let _ = admin.close().await;
            OPEN.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(key.clone(), (name.clone(), 1));
            name
        }
    };
    let pool = db::postgres::open_with(options().database(&name), POOL_SIZE)
        .await
        .expect("ouverture de la base PostgreSQL du test");
    TestDb { db: pool, key: Some(key) }
}

/// Supprime, sur un fil à part, les bases relâchées depuis plus de [`DROP_AFTER`].
fn drop_released() {
    let due: Vec<String> = {
        let mut released = RELEASED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (due, kept) = released.drain(..).partition(|(_, since)| since.elapsed() >= DROP_AFTER);
        *released = kept;
        due.into_iter().map(|(name, _)| name).collect()
    };
    if due.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        runtime.block_on(async move {
            let Ok(mut admin) = PgConnection::connect_with(&options()).await else { return };
            for name in due {
                let sql = format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)");
                let _ = sqlx::query(AssertSqlSafe(sql)).execute(&mut admin).await;
            }
            let _ = admin.close().await;
        });
    });
}

/// URL de la base PostgreSQL ouverte par `pool`, pour `DUMBMONIT_DATABASE_URL`
/// de la configuration du test. `None` sur SQLite.
pub fn url_of(pool: &Db) -> Option<String> {
    let pg = pool.postgres()?;
    let base = postgres_url()?;
    let name = pg.connect_options().get_database().unwrap_or("postgres").to_string();
    let mut url = reqwest::Url::parse(&base).ok()?;
    url.set_path(&name);
    Some(url.to_string())
}

fn options() -> PgConnectOptions {
    let url = postgres_url().expect("serveur PostgreSQL des tests");
    PgConnectOptions::from_str(&url).expect("URL PostgreSQL des tests")
}

async fn admin() -> PgConnection {
    PgConnection::connect_with(&options()).await.expect("connexion au serveur PostgreSQL des tests")
}

/// Exécute `job` sur un runtime à part, depuis un contexte synchrone (un
/// `Drop`, une initialisation unique partagée entre tests).
fn blocking<F: std::future::Future<Output = ()> + Send + 'static>(job: F) {
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(job);
    })
    .join()
    .expect("tâche PostgreSQL des tests");
}

/// Nom de la base modèle, créée et migrée au premier appel si elle manque.
fn template() -> String {
    TEMPLATE
        .get_or_init(|| {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for migration in db::MIGRATOR_PG.iter() {
                for byte in migration.version.to_le_bytes().iter().chain(migration.checksum.iter())
                {
                    hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
                }
            }
            let name = format!("dmt_tpl_{hash:016x}");
            let target = name.clone();
            blocking(async move { prepare_template(&target).await });
            name
        })
        .clone()
}

async fn prepare_template(name: &str) {
    let mut admin = admin().await;
    remove_stale(&mut admin).await;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
            .bind(name)
            .fetch_one(&mut admin)
            .await
            .expect("recherche de la base modèle");
    if exists {
        return;
    }
    let staging = format!("{name}_{}", std::process::id());
    let sql =
        format!("CREATE DATABASE \"{staging}\" TEMPLATE template0 ENCODING 'UTF8' LOCALE 'C'");
    sqlx::query(AssertSqlSafe(sql)).execute(&mut admin).await.expect("création du modèle");
    let pool = db::postgres::open_with(options().database(&staging), 1)
        .await
        .expect("migration de la base modèle");
    pool.close().await;
    let sql = format!("ALTER DATABASE \"{staging}\" RENAME TO \"{name}\"");
    if sqlx::query(AssertSqlSafe(sql)).execute(&mut admin).await.is_err() {
        // Un autre processus l'a posée entre-temps : la sienne sert.
        let sql = format!("DROP DATABASE IF EXISTS \"{staging}\" WITH (FORCE)");
        let _ = sqlx::query(AssertSqlSafe(sql)).execute(&mut admin).await;
    }
}

/// Supprime les bases de test laissées par un processus disparu (test
/// interrompu).
async fn remove_stale(admin: &mut PgConnection) {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datname LIKE 'dmt\\_%'")
            .fetch_all(&mut *admin)
            .await
            .unwrap_or_default();
    let mine = std::process::id().to_string();
    for name in names {
        let Some(pid) = name.strip_prefix("dmt_").and_then(|rest| rest.split('_').next()) else {
            continue;
        };
        let pid = if pid == "tpl" {
            // Modèle en cours de préparation : `dmt_tpl_<empreinte>_<pid>`.
            match name.rsplit('_').next().filter(|_| name.matches('_').count() == 3) {
                Some(pid) => pid,
                None => continue,
            }
        } else {
            pid
        };
        if pid == mine || Path::new("/proc").join(pid).exists() {
            continue;
        }
        let sql = format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)");
        let _ = sqlx::query(AssertSqlSafe(sql)).execute(&mut *admin).await;
    }
}
