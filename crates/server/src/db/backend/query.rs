//! Requêtes de la façade : texte SQL, paramètres liés et exécution sur le
//! pilote choisi par l'exécuteur.

use std::marker::PhantomData;

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgArguments, PgRow};
use sqlx::sqlite::{SqliteArguments, SqliteRow};
use sqlx::{Arguments, Encode, FromRow, Postgres, SqlSafeStr, SqlStr, Sqlite, Type, TypeInfo};

use super::placeholders::postgres_sql;
use super::row::Decodable;
use super::{Executor, Row, Target};

/// Valeur liable à une requête : encodable par les deux pilotes.
pub trait Bind<'q>:
    Encode<'q, Sqlite> + Type<Sqlite> + Encode<'q, Postgres> + Type<Postgres> + Send + 'q
{
}

impl<'q, T> Bind<'q> for T where
    T: Encode<'q, Sqlite> + Type<Sqlite> + Encode<'q, Postgres> + Type<Postgres> + Send + 'q
{
}

/// Paramètre gardé tel quel jusqu'à l'exécution, puis encodé pour le moteur visé.
trait Param<'q>: Send + 'q {
    fn add_sqlite(self: Box<Self>, args: &mut SqliteArguments) -> Result<(), BoxDynError>;
    fn add_postgres(self: Box<Self>, args: &mut PgArguments) -> Result<(), BoxDynError>;
}

impl<'q, T: Bind<'q>> Param<'q> for T {
    fn add_sqlite(self: Box<Self>, args: &mut SqliteArguments) -> Result<(), BoxDynError> {
        args.add(*self)
    }

    fn add_postgres(self: Box<Self>, args: &mut PgArguments) -> Result<(), BoxDynError> {
        // Les booléens sont des entiers 0/1 dans le schéma, comme sous SQLite :
        // un `bool` lié part donc en `BIGINT`, pas en `BOOLEAN`.
        if <T as Type<Postgres>>::type_info().name() == "BOOL" {
            let mut buffer = PgArgumentBuffer::default();
            let value = match Encode::<Postgres>::encode_by_ref(&*self, &mut buffer)? {
                IsNull::Yes => None,
                IsNull::No => Some(i64::from(buffer.first().is_some_and(|byte| *byte != 0))),
            };
            return args.add(value);
        }
        args.add(*self)
    }
}

/// Résultat d'une écriture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryResult {
    rows_affected: u64,
}

impl QueryResult {
    /// Nombre de lignes insérées, modifiées ou supprimées.
    pub fn rows_affected(&self) -> u64 {
        self.rows_affected
    }
}

/// Requête construite par [`query`].
#[must_use = "une requête ne fait rien tant qu'elle n'est pas exécutée"]
pub struct Query<'q> {
    sql: SqlStr,
    params: Vec<Box<dyn Param<'q>>>,
}

/// Requête au texte `sql`, à compléter par [`Query::bind`] puis à exécuter.
pub fn query<'q>(sql: impl SqlSafeStr) -> Query<'q> {
    Query { sql: sql.into_sql_str(), params: Vec::new() }
}

/// Requête dont chaque ligne se lit en `O` (n-uplet ou structure `FromRow`).
pub fn query_as<'q, O>(sql: impl SqlSafeStr) -> QueryAs<'q, O> {
    QueryAs { inner: query(sql), output: PhantomData }
}

/// Requête dont chaque ligne se réduit à sa première colonne, lue en `O`.
pub fn query_scalar<'q, O>(sql: impl SqlSafeStr) -> QueryScalar<'q, O> {
    QueryScalar { inner: query(sql), output: PhantomData }
}

/// Texte et paramètres prêts pour l'un des pilotes.
enum Native {
    Sqlite(SqlStr, SqliteArguments),
    Postgres(SqlStr, PgArguments),
}

impl<'q> Query<'q> {
    /// Lie la valeur du prochain placeholder.
    pub fn bind<T: Bind<'q>>(mut self, value: T) -> Self {
        self.params.push(Box::new(value));
        self
    }

    /// Texte SQL tel qu'écrit par l'appelant.
    pub fn sql(&self) -> &str {
        self.sql.as_str()
    }

    fn sqlite(self) -> sqlx::Result<(SqlStr, SqliteArguments)> {
        let mut args = SqliteArguments::default();
        for param in self.params {
            param.add_sqlite(&mut args).map_err(sqlx::Error::Encode)?;
        }
        Ok((self.sql, args))
    }

    fn postgres(self) -> sqlx::Result<(SqlStr, PgArguments)> {
        let mut args = PgArguments::default();
        for param in self.params {
            param.add_postgres(&mut args).map_err(sqlx::Error::Encode)?;
        }
        let sql = postgres_sql(self.sql.as_str());
        Ok((sqlx::AssertSqlSafe(sql).into_sql_str(), args))
    }

    fn native(self, target: &Target<'_>) -> sqlx::Result<Native> {
        Ok(match target {
            Target::SqlitePool(_) | Target::Sqlite(_) => {
                let (sql, args) = self.sqlite()?;
                Native::Sqlite(sql, args)
            }
            Target::PgPool(_) | Target::Postgres(_) => {
                let (sql, args) = self.postgres()?;
                Native::Postgres(sql, args)
            }
        })
    }

    /// Exécute une écriture.
    pub async fn execute<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<QueryResult> {
        self.run_execute(executor).await.inspect_err(note)
    }

    async fn run_execute<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<QueryResult> {
        let target = executor.target();
        let rows_affected = match (self.native(&target)?, target) {
            (Native::Sqlite(sql, args), Target::SqlitePool(pool)) => {
                sqlx::query_with(sql, args).execute(pool).await?.rows_affected()
            }
            (Native::Sqlite(sql, args), Target::Sqlite(conn)) => {
                sqlx::query_with(sql, args).execute(conn).await?.rows_affected()
            }
            (Native::Postgres(sql, args), Target::PgPool(pool)) => {
                sqlx::query_with(sql, args).execute(pool).await?.rows_affected()
            }
            (Native::Postgres(sql, args), Target::Postgres(conn)) => {
                sqlx::query_with(sql, args).execute(conn).await?.rows_affected()
            }
            _ => unreachable!("paramètres préparés pour un autre moteur"),
        };
        Ok(QueryResult { rows_affected })
    }

    /// Toutes les lignes du résultat.
    pub async fn fetch_all<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Vec<Row>> {
        self.run_fetch_all(executor).await.inspect_err(note)
    }

    async fn run_fetch_all<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Vec<Row>> {
        let target = executor.target();
        Ok(match (self.native(&target)?, target) {
            (Native::Sqlite(sql, args), Target::SqlitePool(pool)) => {
                wrap(sqlx::query_with(sql, args).fetch_all(pool).await?)
            }
            (Native::Sqlite(sql, args), Target::Sqlite(conn)) => {
                wrap(sqlx::query_with(sql, args).fetch_all(conn).await?)
            }
            (Native::Postgres(sql, args), Target::PgPool(pool)) => {
                wrap(sqlx::query_with(sql, args).fetch_all(pool).await?)
            }
            (Native::Postgres(sql, args), Target::Postgres(conn)) => {
                wrap(sqlx::query_with(sql, args).fetch_all(conn).await?)
            }
            _ => unreachable!("paramètres préparés pour un autre moteur"),
        })
    }

    /// La première ligne du résultat, `None` s'il est vide.
    pub async fn fetch_optional<'c>(
        self,
        executor: impl Executor<'c>,
    ) -> sqlx::Result<Option<Row>> {
        self.run_fetch_optional(executor).await.inspect_err(note)
    }

    async fn run_fetch_optional<'c>(
        self,
        executor: impl Executor<'c>,
    ) -> sqlx::Result<Option<Row>> {
        let target = executor.target();
        Ok(match (self.native(&target)?, target) {
            (Native::Sqlite(sql, args), Target::SqlitePool(pool)) => {
                sqlx::query_with(sql, args).fetch_optional(pool).await?.map(Row::from)
            }
            (Native::Sqlite(sql, args), Target::Sqlite(conn)) => {
                sqlx::query_with(sql, args).fetch_optional(conn).await?.map(Row::from)
            }
            (Native::Postgres(sql, args), Target::PgPool(pool)) => {
                sqlx::query_with(sql, args).fetch_optional(pool).await?.map(Row::from)
            }
            (Native::Postgres(sql, args), Target::Postgres(conn)) => {
                sqlx::query_with(sql, args).fetch_optional(conn).await?.map(Row::from)
            }
            _ => unreachable!("paramètres préparés pour un autre moteur"),
        })
    }

    /// La première ligne du résultat, [`sqlx::Error::RowNotFound`] s'il est vide.
    pub async fn fetch_one<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Row> {
        self.fetch_optional(executor).await?.ok_or(sqlx::Error::RowNotFound)
    }
}

/// Compte les attentes de verrou SQLite abandonnées, pour le conseil de
/// passer à PostgreSQL (`switch::advice`).
fn note(error: &sqlx::Error) {
    crate::db::switch::advice::note_error(error);
}

fn wrap<R: Into<Row>>(rows: Vec<R>) -> Vec<Row> {
    rows.into_iter().map(Into::into).collect()
}

/// Requête construite par [`query_as`].
#[must_use = "une requête ne fait rien tant qu'elle n'est pas exécutée"]
pub struct QueryAs<'q, O> {
    inner: Query<'q>,
    output: PhantomData<fn() -> O>,
}

impl<'q, O> QueryAs<'q, O>
where
    O: for<'r> FromRow<'r, SqliteRow> + for<'r> FromRow<'r, PgRow> + Send + Unpin,
{
    /// Lie la valeur du prochain placeholder.
    pub fn bind<T: Bind<'q>>(mut self, value: T) -> Self {
        self.inner = self.inner.bind(value);
        self
    }

    /// Toutes les lignes du résultat, lues en `O`.
    pub async fn fetch_all<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Vec<O>> {
        self.run_fetch_all(executor).await.inspect_err(note)
    }

    async fn run_fetch_all<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Vec<O>> {
        let target = executor.target();
        match (self.inner.native(&target)?, target) {
            (Native::Sqlite(sql, args), Target::SqlitePool(pool)) => {
                sqlx::query_as_with(sql, args).fetch_all(pool).await
            }
            (Native::Sqlite(sql, args), Target::Sqlite(conn)) => {
                sqlx::query_as_with(sql, args).fetch_all(conn).await
            }
            (Native::Postgres(sql, args), Target::PgPool(pool)) => {
                sqlx::query_as_with(sql, args).fetch_all(pool).await
            }
            (Native::Postgres(sql, args), Target::Postgres(conn)) => {
                sqlx::query_as_with(sql, args).fetch_all(conn).await
            }
            _ => unreachable!("paramètres préparés pour un autre moteur"),
        }
    }

    /// La première ligne lue en `O`, `None` si le résultat est vide.
    pub async fn fetch_optional<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Option<O>> {
        self.run_fetch_optional(executor).await.inspect_err(note)
    }

    async fn run_fetch_optional<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Option<O>> {
        let target = executor.target();
        match (self.inner.native(&target)?, target) {
            (Native::Sqlite(sql, args), Target::SqlitePool(pool)) => {
                sqlx::query_as_with(sql, args).fetch_optional(pool).await
            }
            (Native::Sqlite(sql, args), Target::Sqlite(conn)) => {
                sqlx::query_as_with(sql, args).fetch_optional(conn).await
            }
            (Native::Postgres(sql, args), Target::PgPool(pool)) => {
                sqlx::query_as_with(sql, args).fetch_optional(pool).await
            }
            (Native::Postgres(sql, args), Target::Postgres(conn)) => {
                sqlx::query_as_with(sql, args).fetch_optional(conn).await
            }
            _ => unreachable!("paramètres préparés pour un autre moteur"),
        }
    }

    /// La première ligne lue en `O`, [`sqlx::Error::RowNotFound`] si le
    /// résultat est vide.
    pub async fn fetch_one<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<O> {
        self.fetch_optional(executor).await?.ok_or(sqlx::Error::RowNotFound)
    }
}

/// Requête construite par [`query_scalar`].
#[must_use = "une requête ne fait rien tant qu'elle n'est pas exécutée"]
pub struct QueryScalar<'q, O> {
    inner: Query<'q>,
    output: PhantomData<fn() -> O>,
}

impl<'q, O> QueryScalar<'q, O>
where
    O: for<'r> Decodable<'r> + Send + Unpin,
{
    /// Lie la valeur du prochain placeholder.
    pub fn bind<T: Bind<'q>>(mut self, value: T) -> Self {
        self.inner = self.inner.bind(value);
        self
    }

    /// La première colonne de chaque ligne.
    pub async fn fetch_all<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Vec<O>> {
        let rows = self.inner.fetch_all(executor).await?;
        rows.iter().map(|row| row.try_get(0)).collect()
    }

    /// La première colonne de la première ligne, `None` si le résultat est vide.
    pub async fn fetch_optional<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<Option<O>> {
        match self.inner.fetch_optional(executor).await? {
            Some(row) => row.try_get(0).map(Some),
            None => Ok(None),
        }
    }

    /// La première colonne de la première ligne, [`sqlx::Error::RowNotFound`]
    /// si le résultat est vide.
    pub async fn fetch_one<'c>(self, executor: impl Executor<'c>) -> sqlx::Result<O> {
        self.fetch_optional(executor).await?.ok_or(sqlx::Error::RowNotFound)
    }
}
