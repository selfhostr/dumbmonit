//! Petites différences de SQL qui subsistent entre les deux moteurs.
//!
//! Chaque aide rend un fragment de SQL à insérer dans le texte de la requête ;
//! les noms de colonnes et les clés sont des constantes du code, jamais une
//! saisie, et les clés sont refusées si elles ne sont pas de simples identifiants.

/// Variante de SQL d'un moteur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    /// Vrai pour PostgreSQL.
    pub fn is_postgres(self) -> bool {
        self == Dialect::Postgres
    }

    /// Opérateur de motif insensible à la casse : `LIKE` l'est déjà sous SQLite
    /// (lettres ASCII), PostgreSQL demande `ILIKE`. Jamais sur une colonne
    /// `nocase` : PostgreSQL ne l'accepte qu'à partir de la version 18.
    pub fn like(self) -> &'static str {
        match self {
            Dialect::Sqlite => "LIKE",
            Dialect::Postgres => "ILIKE",
        }
    }

    /// Valeur texte de la clé `key` de l'objet JSON stocké en texte dans `column`
    /// (`NULL` si la clé manque).
    ///
    /// # Panics
    ///
    /// Si `key` n'est pas un identifiant simple (lettres, chiffres, `_`).
    pub fn json_text(self, column: &str, key: &str) -> String {
        assert!(
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "clé JSON inattendue : {key}"
        );
        match self {
            Dialect::Sqlite => format!("json_extract({column}, '$.{key}')"),
            Dialect::Postgres => format!("(CAST({column} AS JSONB) ->> '{key}')"),
        }
    }

    /// Secondes depuis l'époque Unix d'un horodatage texte stocké dans `column`
    /// (l'un des formats de [`crate::db::timestamp`] et voisins), en entier.
    pub fn epoch(self, column: &str) -> String {
        match self {
            Dialect::Sqlite => format!("unixepoch({column})"),
            Dialect::Postgres => {
                format!("CAST(EXTRACT(EPOCH FROM CAST({column} AS TIMESTAMP)) AS BIGINT)")
            }
        }
    }
}
