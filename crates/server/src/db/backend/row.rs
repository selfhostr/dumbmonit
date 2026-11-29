//! Ligne de résultat de l'un ou l'autre pilote.

use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::{Column, ColumnIndex, Decode, Postgres, Row as _, Sqlite, Type, TypeInfo};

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
        match self.try_get(index) {
            Ok(value) => value,
            Err(error) => panic!("{error}"),
        }
    }

    /// Valeur de la colonne `index`, ou l'erreur de lecture.
    ///
    /// Sur PostgreSQL, un entier 64 bits se lit aussi dans une colonne `INT2`,
    /// `INT4` ou `BOOL` : un littéral, `CASE … THEN 1`, `LENGTH()` ou une
    /// comparaison y sont de ces types, alors que SQLite n'a qu'un entier.
    pub fn try_get<'r, T: Decodable<'r>, I: Index>(&'r self, index: I) -> sqlx::Result<T> {
        match self {
            Row::Sqlite(row) => row.try_get(index),
            Row::Postgres(row) => {
                let column = index.index(row)?;
                if <T as Type<Postgres>>::type_info().name() == "INT8"
                    && matches!(row.column(column).type_info().name(), "INT2" | "INT4" | "BOOL")
                {
                    // Décodage d'un entier big-endian de 1, 2 ou 4 octets (ou
                    // texte) : celui de `i64`, sans la vérification de type stricte.
                    return row.try_get_unchecked(column);
                }
                row.try_get(column)
            }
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
