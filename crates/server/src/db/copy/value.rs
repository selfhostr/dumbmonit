//! Valeurs copiées d'un moteur à l'autre : lues avec leur classe de stockage
//! SQLite, ramenées au type de la colonne PostgreSQL sans rien réinterpréter,
//! puis liées telles quelles. Les mêmes valeurs servent à la somme de contrôle
//! des clés primaires, calculée de la même façon des deux côtés.

use anyhow::{Result, bail};
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::query::Query;
use sqlx::sqlite::{SqliteArguments, SqliteRow};
use sqlx::{Postgres, Row, Sqlite, TypeInfo, ValueRef};

/// Les quatre types du schéma PostgreSQL de référence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PgType {
    Int8,
    Float8,
    Text,
    Bytea,
}

impl PgType {
    /// Lit `information_schema.columns.data_type`.
    pub(super) fn parse(data_type: &str) -> Result<Self> {
        Ok(match data_type {
            "bigint" => Self::Int8,
            "double precision" => Self::Float8,
            "text" => Self::Text,
            "bytea" => Self::Bytea,
            other => bail!("unsupported PostgreSQL column type {other}"),
        })
    }
}

/// Une valeur, avec sa classe de stockage.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Value {
    /// Lit la colonne `index` d'une ligne SQLite selon la classe de stockage
    /// de la valeur elle-même (SQLite type les valeurs, pas les colonnes).
    pub(super) fn from_sqlite(row: &SqliteRow, index: usize) -> Result<Self> {
        let raw = row.try_get_raw(index)?;
        if raw.is_null() {
            return Ok(Self::Null);
        }
        let class = raw.type_info().name().to_ascii_uppercase();
        Ok(match class.as_str() {
            "INTEGER" => Self::Int(row.try_get_unchecked(index)?),
            "REAL" => Self::Float(row.try_get_unchecked(index)?),
            "TEXT" => {
                let bytes: Vec<u8> = row.try_get_unchecked(index)?;
                match String::from_utf8(bytes) {
                    Ok(text) => Self::Text(text),
                    Err(_) => bail!("text value that is not valid UTF-8"),
                }
            }
            "BLOB" => Self::Bytes(row.try_get_unchecked(index)?),
            other => bail!("unknown SQLite storage class {other}"),
        })
    }

    /// Lit la colonne `index` d'une ligne PostgreSQL de type `ty`.
    pub(super) fn from_pg(row: &PgRow, index: usize, ty: PgType) -> Result<Self> {
        let value = match ty {
            PgType::Int8 => row.try_get::<Option<i64>, _>(index)?.map(Self::Int),
            PgType::Float8 => row.try_get::<Option<f64>, _>(index)?.map(Self::Float),
            PgType::Text => row.try_get::<Option<String>, _>(index)?.map(Self::Text),
            PgType::Bytea => row.try_get::<Option<Vec<u8>>, _>(index)?.map(Self::Bytes),
        };
        Ok(value.unwrap_or(Self::Null))
    }

    /// Ramène la valeur au type de la colonne cible, sans perte ni
    /// réinterprétation : ce qui ne passe pas tel quel est refusé.
    pub(super) fn convert(self, ty: PgType) -> Result<Self, String> {
        match (ty, self) {
            (_, Self::Null) => Ok(Self::Null),
            (PgType::Int8, Self::Int(n)) => Ok(Self::Int(n)),
            (PgType::Float8, Self::Float(f)) => Ok(Self::Float(f)),
            // Un réel entier peut être rangé en INTEGER par SQLite : exact
            // jusqu'à 2^53, au-delà la conversion arrondirait.
            (PgType::Float8, Self::Int(n)) if n.unsigned_abs() <= 1 << 53 => {
                Ok(Self::Float(n as f64))
            }
            (PgType::Text, Self::Text(text)) if text.contains('\0') => {
                Err("text holds a NUL character, which PostgreSQL refuses".into())
            }
            (PgType::Text, Self::Text(text)) => Ok(Self::Text(text)),
            (PgType::Text, Self::Bytes(bytes)) => match String::from_utf8(bytes) {
                Ok(text) if !text.contains('\0') => Ok(Self::Text(text)),
                _ => Err("binary value in a text column".into()),
            },
            // Une colonne BLOB peut avoir reçu du texte : ses octets UTF-8 sont
            // exactement ce que le serveur relit.
            (PgType::Bytea, Self::Bytes(bytes)) => Ok(Self::Bytes(bytes)),
            (PgType::Bytea, Self::Text(text)) => Ok(Self::Bytes(text.into_bytes())),
            (ty, value) => Err(format!("{} value in a {ty:?} column", value.class())),
        }
    }

    fn class(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Int(_) => "integer",
            Self::Float(_) => "real",
            Self::Text(_) => "text",
            Self::Bytes(_) => "blob",
        }
    }

    /// Lie la valeur, typée selon la colonne (un NULL garde le type de sa
    /// colonne, PostgreSQL n'en devine pas).
    pub(super) fn bind<'q>(
        self,
        query: Query<'q, Postgres, PgArguments>,
        ty: PgType,
    ) -> Query<'q, Postgres, PgArguments> {
        match (ty, self) {
            (PgType::Int8, Self::Int(n)) => query.bind(n),
            (PgType::Float8, Self::Float(f)) => query.bind(f),
            (PgType::Text, Self::Text(text)) => query.bind(text),
            (PgType::Bytea, Self::Bytes(bytes)) => query.bind(bytes),
            (PgType::Int8, _) => query.bind(None::<i64>),
            (PgType::Float8, _) => query.bind(None::<f64>),
            (PgType::Text, _) => query.bind(None::<String>),
            (PgType::Bytea, _) => query.bind(None::<Vec<u8>>),
        }
    }

    /// Lie la valeur dans une requête SQLite, avec la classe de stockage qui
    /// correspond à son type PostgreSQL (sens PostgreSQL → SQLite).
    pub(super) fn bind_sqlite<'q>(
        self,
        query: Query<'q, Sqlite, SqliteArguments>,
    ) -> Query<'q, Sqlite, SqliteArguments> {
        match self {
            Self::Null => query.bind(None::<i64>),
            Self::Int(n) => query.bind(n),
            Self::Float(f) => query.bind(f),
            Self::Text(text) => query.bind(text),
            Self::Bytes(bytes) => query.bind(bytes),
        }
    }

    /// Forme canonique, étiquetée et délimitée, pour la somme de contrôle.
    fn feed(&self, hasher: &mut Sha256) {
        match self {
            Self::Null => hasher.update(b"n"),
            Self::Int(n) => {
                hasher.update(b"i");
                hasher.update(n.to_le_bytes());
            }
            Self::Float(f) => {
                hasher.update(b"f");
                hasher.update(f.to_bits().to_le_bytes());
            }
            Self::Text(text) => {
                hasher.update(b"t");
                hasher.update((text.len() as u64).to_le_bytes());
                hasher.update(text.as_bytes());
            }
            Self::Bytes(bytes) => {
                hasher.update(b"b");
                hasher.update((bytes.len() as u64).to_le_bytes());
                hasher.update(bytes);
            }
        }
    }
}

/// Somme de contrôle d'un ensemble de clés, indépendante de l'ordre des
/// lignes (les deux moteurs ne trient pas le texte de la même façon) : la
/// somme, modulo 2^128, des empreintes SHA-256 tronquées de chaque clé.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeySum(u128);

impl KeySum {
    pub(super) fn add(&mut self, key: &[Value]) {
        let mut hasher = Sha256::new();
        for value in key {
            value.feed(&mut hasher);
        }
        let digest = hasher.finalize();
        let mut head = [0u8; 16];
        head.copy_from_slice(&digest[..16]);
        self.0 = self.0.wrapping_add(u128::from_le_bytes(head));
    }

    /// Huit premiers octets en hexadécimal, pour le rapport.
    pub(super) fn short(&self) -> String {
        format!("{:016x}", (self.0 >> 64) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_pass_unchanged_or_are_refused() {
        let blob = vec![0u8, 159, 146, 150];
        assert_eq!(Value::Bytes(blob.clone()).convert(PgType::Bytea), Ok(Value::Bytes(blob)));
        assert_eq!(
            Value::Text("{}".into()).convert(PgType::Bytea),
            Ok(Value::Bytes(b"{}".to_vec()))
        );
        assert_eq!(Value::Int(3).convert(PgType::Float8), Ok(Value::Float(3.0)));
        assert!(Value::Int(i64::MAX).convert(PgType::Float8).is_err());
        assert!(Value::Text("abc".into()).convert(PgType::Int8).is_err());
        assert!(Value::Text("a\0b".into()).convert(PgType::Text).is_err());
        assert!(Value::Bytes(vec![0xff]).convert(PgType::Text).is_err());
        assert_eq!(Value::Null.convert(PgType::Int8), Ok(Value::Null));
    }

    #[test]
    fn the_key_sum_ignores_order_but_not_content() {
        let (a, b) = (vec![Value::Int(1)], vec![Value::Text("1".into())]);
        let mut first = KeySum::default();
        first.add(&a);
        first.add(&b);
        let mut second = KeySum::default();
        second.add(&b);
        second.add(&a);
        assert_eq!(first, second);
        let mut other = KeySum::default();
        other.add(&a);
        other.add(&a);
        assert_ne!(first, other);
    }
}
