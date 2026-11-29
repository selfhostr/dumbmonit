//! Façade de base de données : un même code de requête pour SQLite et PostgreSQL.
//!
//! [`Db`] enveloppe le pool natif de l'un ou l'autre pilote de `sqlx`. Les
//! requêtes s'écrivent avec [`query`], [`query_as`] et [`query_scalar`] comme
//! avec `sqlx`, en SQL commun aux deux moteurs (placeholders `?` ou `?N`), et
//! s'exécutent sur `&Db`, sur une transaction ([`Tx`]) ou sur sa connexion
//! (`&mut *tx`). Le pilote n'est choisi qu'à l'exécution : les paramètres liés
//! sont gardés jusque-là, puis encodés pour le moteur visé.
//!
//! `bind` exige un type encodable par les deux pilotes : un entier non signé, que
//! PostgreSQL ne connaît pas, est refusé à la compilation plutôt qu'à l'usage.
//!
//! Le code propre à SQLite (`VACUUM INTO`, `PRAGMA`, réplique de la haute
//! disponibilité, remise à zéro de la démo) demande le pool natif avec
//! [`Db::sqlite`]. Voir `docs/development/postgresql-plan.md`, phase 2.

mod dialect;
mod placeholders;
mod query;
mod row;

use std::ops::{Deref, DerefMut};

use sqlx::{PgConnection, PgPool, Postgres, Sqlite, SqliteConnection, SqlitePool, Transaction};

pub use dialect::Dialect;
pub use placeholders::{postgres_sql, rewrite_placeholders};
pub use query::{Bind, Query, QueryAs, QueryResult, QueryScalar, query, query_as, query_scalar};
pub use row::{Decodable, Index, Row};

/// Pool de connexions de l'un des deux moteurs.
#[derive(Clone, Debug)]
pub enum Db {
    /// Fichier SQLite local, le moteur par défaut.
    Sqlite(SqlitePool),
    /// Serveur PostgreSQL (pas encore ouvert par le binaire).
    Postgres(PgPool),
}

impl Db {
    /// Variante de SQL parlée par ce moteur.
    pub fn dialect(&self) -> Dialect {
        match self {
            Db::Sqlite(_) => Dialect::Sqlite,
            Db::Postgres(_) => Dialect::Postgres,
        }
    }

    /// Pool SQLite natif, pour le code qui n'a de sens que sur un fichier
    /// SQLite ; `None` sur PostgreSQL.
    pub fn sqlite(&self) -> Option<&SqlitePool> {
        match self {
            Db::Sqlite(pool) => Some(pool),
            Db::Postgres(_) => None,
        }
    }

    /// Pool PostgreSQL natif ; `None` sur SQLite.
    pub fn postgres(&self) -> Option<&PgPool> {
        match self {
            Db::Sqlite(_) => None,
            Db::Postgres(pool) => Some(pool),
        }
    }

    /// Ouvre une transaction (différée sur SQLite, `READ COMMITTED` sur PostgreSQL).
    pub async fn begin(&self) -> sqlx::Result<Tx> {
        let conn = match self {
            Db::Sqlite(pool) => TxConn::Sqlite(pool.begin().await?),
            Db::Postgres(pool) => TxConn::Postgres(pool.begin().await?),
        };
        Ok(Tx { conn, item: false })
    }

    /// Ferme le pool et attend la fin des connexions en cours.
    pub async fn close(&self) {
        match self {
            Db::Sqlite(pool) => pool.close().await,
            Db::Postgres(pool) => pool.close().await,
        }
    }

    /// Vrai une fois le pool fermé.
    pub fn is_closed(&self) -> bool {
        match self {
            Db::Sqlite(pool) => pool.is_closed(),
            Db::Postgres(pool) => pool.is_closed(),
        }
    }
}

impl From<SqlitePool> for Db {
    fn from(pool: SqlitePool) -> Self {
        Db::Sqlite(pool)
    }
}

impl From<PgPool> for Db {
    fn from(pool: PgPool) -> Self {
        Db::Postgres(pool)
    }
}

/// Transaction ouverte par [`Db::begin`]. Annulée si elle est abandonnée sans
/// [`Tx::commit`], comme celles de `sqlx`.
///
/// Les requêtes s'y exécutent avec `&mut *tx` (ou `&mut **tx` depuis un
/// `&mut Tx`), comme sur une transaction de `sqlx`.
#[derive(Debug)]
pub struct Tx {
    conn: TxConn,
    /// Vrai tant que le point de reprise `dm_item` est ouvert.
    item: bool,
}

/// Connexion d'une transaction, obtenue en déréférençant un [`Tx`].
#[derive(Debug)]
pub enum TxConn {
    Sqlite(Transaction<'static, Sqlite>),
    Postgres(Transaction<'static, Postgres>),
}

impl Tx {
    /// Valide la transaction.
    pub async fn commit(self) -> sqlx::Result<()> {
        match self.conn {
            TxConn::Sqlite(tx) => tx.commit().await,
            TxConn::Postgres(tx) => tx.commit().await,
        }
    }

    /// Fait passer l'une après l'autre les transactions qui prennent le même
    /// verrou `key`, jusqu'à leur fin. Sur PostgreSQL (`READ COMMITTED`), c'est
    /// un verrou consultatif : une vérification suivie d'une écriture n'y est
    /// plus devancée par une transaction concurrente. Sans effet sur SQLite, où
    /// l'écrivain unique le garantit déjà.
    pub async fn lock(&mut self, key: i64) -> sqlx::Result<()> {
        if let TxConn::Postgres(tx) = &mut self.conn {
            sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(key).execute(&mut **tx).await?;
        }
        Ok(())
    }

    /// Point de reprise avant un élément qui peut échouer seul (une ligne d'une
    /// restauration, par exemple) : [`Tx::rollback_to_savepoint`] annule ce que
    /// l'élément avait écrit et garde la transaction utilisable. Indispensable
    /// sur PostgreSQL, où une erreur invalide toute la transaction ; sur SQLite,
    /// l'élément à moitié écrit est défait de même. [`Tx::release_savepoint`]
    /// le referme une fois l'élément réussi ou sauté.
    ///
    /// Un seul point de reprise est ouvert à la fois : celui d'un élément
    /// précédent resté ouvert est d'abord libéré, pour ne jamais empiler de
    /// sous-transactions (au-delà de 64 par transaction, PostgreSQL déborde sur
    /// `pg_subtrans` et ralentit nettement).
    pub async fn savepoint(&mut self) -> sqlx::Result<()> {
        self.release_savepoint().await?;
        super::query("SAVEPOINT dm_item").execute(&mut **self).await?;
        self.item = true;
        Ok(())
    }

    /// Revient au dernier [`Tx::savepoint`] et le libère : ce que l'élément
    /// avait écrit est défait, la transaction reste utilisable.
    pub async fn rollback_to_savepoint(&mut self) -> sqlx::Result<()> {
        super::query("ROLLBACK TO SAVEPOINT dm_item").execute(&mut **self).await?;
        self.release_savepoint().await
    }

    /// Libère le point de reprise de l'élément, réussi ou sauté : ses écritures
    /// restent dans la transaction. Sans effet si aucun n'est ouvert.
    pub async fn release_savepoint(&mut self) -> sqlx::Result<()> {
        if self.item {
            super::query("RELEASE SAVEPOINT dm_item").execute(&mut **self).await?;
            self.item = false;
        }
        Ok(())
    }

    /// Referme le point de reprise de l'élément selon le sort de son écriture :
    /// libéré si elle a réussi, rejoué ([`Tx::rollback_to_savepoint`]) sinon.
    /// Rend le résultat tel quel, pour compter l'élément ou noter son refus.
    pub async fn settle<T, E>(&mut self, result: Result<T, E>) -> sqlx::Result<Result<T, E>> {
        match &result {
            Ok(_) => self.release_savepoint().await?,
            Err(_) => self.rollback_to_savepoint().await?,
        }
        Ok(result)
    }

    /// Vrai tant qu'un point de reprise d'élément est ouvert.
    pub fn has_savepoint(&self) -> bool {
        self.item
    }

    /// Annule la transaction.
    pub async fn rollback(self) -> sqlx::Result<()> {
        match self.conn {
            TxConn::Sqlite(tx) => tx.rollback().await,
            TxConn::Postgres(tx) => tx.rollback().await,
        }
    }
}

impl TxConn {
    /// Variante de SQL parlée par cette connexion.
    pub fn dialect(&self) -> Dialect {
        match self {
            TxConn::Sqlite(_) => Dialect::Sqlite,
            TxConn::Postgres(_) => Dialect::Postgres,
        }
    }
}

impl Deref for Tx {
    type Target = TxConn;

    fn deref(&self) -> &TxConn {
        &self.conn
    }
}

impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut TxConn {
        &mut self.conn
    }
}

/// Ce sur quoi une requête s'exécute réellement : un pool ou une connexion de
/// l'un des deux pilotes.
#[derive(Debug)]
pub enum Target<'c> {
    SqlitePool(&'c SqlitePool),
    PgPool(&'c PgPool),
    Sqlite(&'c mut SqliteConnection),
    Postgres(&'c mut PgConnection),
}

/// Exécuteur de la façade : `&Db`, `&mut TxConn` (soit `&mut *tx`) ou `&mut Tx`.
pub trait Executor<'c>: Send {
    /// Pool ou connexion natifs visés.
    fn target(self) -> Target<'c>;
}

impl<'c> Executor<'c> for &'c Db {
    fn target(self) -> Target<'c> {
        match self {
            Db::Sqlite(pool) => Target::SqlitePool(pool),
            Db::Postgres(pool) => Target::PgPool(pool),
        }
    }
}

impl<'c> Executor<'c> for &'c mut TxConn {
    fn target(self) -> Target<'c> {
        match self {
            TxConn::Sqlite(tx) => Target::Sqlite(tx),
            TxConn::Postgres(tx) => Target::Postgres(tx),
        }
    }
}

impl<'c> Executor<'c> for &'c mut Tx {
    fn target(self) -> Target<'c> {
        (&mut self.conn).target()
    }
}

#[cfg(test)]
mod tests;
