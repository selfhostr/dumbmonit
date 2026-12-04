//! Métriques calculées (migration 0540) : stockage des définitions et
//! développement de leurs références dans une requête.
//!
//! Le calcul lui-même est dans [`crate::alerting::calculated`] ; ce module le
//! relie à la base. Une règle, un graphique ou une prévision citent une
//! métrique calculée par `dumbmonit_calc_<nom>` : [`expand`] remplace la
//! référence par l'expression MetricsQL avant que la requête ne parte vers
//! VictoriaMetrics.

use anyhow::{Context, Result};
use serde::Serialize;

use crate::alerting::calculated::{self, Calculation};
use crate::db::{self, Db};

/// Définitions conservées au plus.
pub const MAX_DEFINITIONS: i64 = 200;
/// Longueur maximale de la description et de l'unité.
pub const MAX_DESCRIPTION: usize = 500;
pub const MAX_UNIT: usize = 16;

/// Une définition lue en base.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stored {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub unit: String,
    pub calculation: Calculation,
    pub created_at: String,
}

impl Stored {
    /// Nom complet à citer dans une requête.
    pub fn metric(&self) -> String {
        calculated::metric_name(&self.name)
    }
}

fn read(row: &db::Row) -> Result<Option<Stored>> {
    let raw: String = row.try_get("calculation")?;
    let name: String = row.try_get("name")?;
    // Une définition illisible (écrite par une version plus récente) est ignorée
    // plutôt que de faire échouer toutes les requêtes qui n'en parlent pas.
    let Ok(calculation) = serde_json::from_str::<Calculation>(&raw) else {
        tracing::warn!(name, "métrique calculée illisible, ignorée");
        return Ok(None);
    };
    Ok(Some(Stored {
        id: row.try_get("id")?,
        name,
        description: row.try_get("description")?,
        unit: row.try_get("unit")?,
        calculation,
        created_at: row.try_get("created_at")?,
    }))
}

pub async fn list(pool: &Db) -> Result<Vec<Stored>> {
    let rows = db::query(
        "SELECT id, name, description, unit, calculation, created_at
         FROM calculated_metrics ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des métriques calculées")?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.extend(read(row)?);
    }
    Ok(out)
}

pub async fn count(pool: &Db) -> Result<i64> {
    db::query_scalar("SELECT COUNT(*) FROM calculated_metrics")
        .fetch_one(pool)
        .await
        .context("comptage des métriques calculées")
}

pub async fn insert(
    pool: &Db,
    name: &str,
    description: &str,
    unit: &str,
    calculation: &Calculation,
) -> Result<i64> {
    let now = db::now();
    db::query_scalar(
        "INSERT INTO calculated_metrics
             (name, description, unit, calculation, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(description)
    .bind(unit)
    .bind(serde_json::to_string(calculation)?)
    .bind(&now)
    .bind(&now)
    .fetch_one(pool)
    .await
    .context("création d'une métrique calculée")
}

/// Remplace les champs de la définition `id`. `false` : elle n'existe pas.
pub async fn update(
    pool: &Db,
    id: i64,
    name: &str,
    description: &str,
    unit: &str,
    calculation: &Calculation,
) -> Result<bool> {
    let done = db::query(
        "UPDATE calculated_metrics
         SET name = ?, description = ?, unit = ?, calculation = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(name)
    .bind(description)
    .bind(unit)
    .bind(serde_json::to_string(calculation)?)
    .bind(db::now())
    .bind(id)
    .execute(pool)
    .await
    .context("modification d'une métrique calculée")?;
    Ok(done.rows_affected() > 0)
}

pub async fn delete(pool: &Db, id: i64) -> Result<bool> {
    let done = db::query("DELETE FROM calculated_metrics WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression d'une métrique calculée")?;
    Ok(done.rows_affected() > 0)
}

/// Remplace dans `query` les références aux métriques `definitions`.
pub fn expand_with(query: &str, definitions: &[Stored]) -> String {
    calculated::expand(query, |name| {
        definitions.iter().find(|d| d.name == name).map(|d| &d.calculation)
    })
}

/// Comme [`expand_with`], en lisant les définitions. Une base illisible laisse
/// la requête telle quelle : mieux vaut une série absente qu'un cycle perdu.
pub async fn expand(pool: &Db, query: &str) -> String {
    if !query.contains(calculated::PREFIX) {
        return query.to_string();
    }
    match list(pool).await {
        Ok(definitions) => expand_with(query, &definitions),
        Err(error) => {
            tracing::warn!(?error, "métriques calculées non lues");
            query.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(name: &str, calculation: Calculation) -> Stored {
        Stored {
            id: 1,
            name: name.to_string(),
            description: String::new(),
            unit: String::new(),
            calculation,
            created_at: String::new(),
        }
    }

    #[test]
    fn expand_with_cherche_la_definition_par_son_nom() {
        let defs = vec![stored(
            "net_total",
            Calculation::Sum { inputs: vec!["rx".into(), "tx".into()], group_by: None },
        )];
        assert_eq!(expand_with("dumbmonit_calc_net_total > 5", &defs), "(rx + tx) > 5");
        assert_eq!(expand_with("dumbmonit_calc_missing > 5", &defs), "dumbmonit_calc_missing > 5");
        assert_eq!(defs[0].metric(), "dumbmonit_calc_net_total");
    }
}
