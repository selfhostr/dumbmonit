//! Ligne de résultat de l'un ou l'autre pilote.

use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::{ColumnIndex, Decode, Postgres, Row as _, Sqlite, Type};

/// Type lisible dans une colonne par les deux pilotes.
pub trait Decodable<'r>:
    Decode<'r, Sqlite> + Type<Sqlite> + Decode<'r, Postgres> + Type<Postgres>
{
}

impl<'r, T> Decodable<'r> for T where
    T: Decode<'r, Sqlite> + Type<Sqlite> + Decode<'r, Postgres> + Type<Postgres>
{
}

/// Désignation d'une colonne valable pour les deux pilotes : son nom (`&str`)
/// ou sa position (`usize`).
pub trait Index: ColumnIndex<SqliteRow> + ColumnIndex<PgRow> {}

impl<I: ColumnIndex<SqliteRow> + ColumnIndex<PgRow>> Index for I {}

/// Ligne lue par [`super::query`].
#[derive(Debug)]
pub enum Row {
    Sqlite(SqliteRow),
    Postgres(PgRow),
}

impl Row {
    /// Valeur de la colonne `index` ; panique si elle est absente ou d'un
    /// autre type, comme `sqlx::Row::get`.
    #[track_caller]
    pub fn get<'r, T: Decodable<'r>, I: Index>(&'r self, index: I) -> T {
        match self {
            Row::Sqlite(row) => row.get(index),
            Row::Postgres(row) => row.get(index),
        }
    }

    /// Valeur de la colonne `index`, ou l'erreur de lecture.
    pub fn try_get<'r, T: Decodable<'r>, I: Index>(&'r self, index: I) -> sqlx::Result<T> {
        match self {
            Row::Sqlite(row) => row.try_get(index),
            Row::Postgres(row) => row.try_get(index),
        }
    }

    /// Nombre de colonnes.
    pub fn len(&self) -> usize {
        match self {
            Row::Sqlite(row) => row.len(),
            Row::Postgres(row) => row.len(),
        }
    }

    /// Vrai si la ligne n'a aucune colonne.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl From<SqliteRow> for Row {
    fn from(row: SqliteRow) -> Self {
        Row::Sqlite(row)
    }
}

impl From<PgRow> for Row {
    fn from(row: PgRow) -> Self {
        Row::Postgres(row)
    }
}
