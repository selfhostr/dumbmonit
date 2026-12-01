//! Persistance des services métier (`business_services`, `business_components`,
//! `business_history`, migration 0460) et lecture de l'instantané du calcul.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result};
use dumbmonit_proto::Credential;
use serde::Serialize;

use super::{
    Aggregation, AlertInfo, HISTORY_KEPT, INTERVAL_SECS, KIND, ServiceDef, ServiceInput, Snapshot,
    State, TargetInfo,
};
use crate::alerting::Phase;
use crate::alerting::model::{RULE_HOST_DOWN, RULE_SERVICE_DOWN};
use crate::alerting::overrides::RuleOverride;
use crate::crypto::Cipher;
use crate::db::targets::TargetInput;
use crate::db::{self, Db};

/// Un service métier tel qu'enregistré.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Service {
    pub id: i64,
    /// Cible qui porte le service : c'est elle que les SLO, les rapports et
    /// les pages de statut désignent.
    pub target_id: i64,
    pub name: String,
    pub description: String,
    pub group: String,
    pub aggregation: Aggregation,
    pub min_ok: u32,
    pub alert: bool,
    /// Dernier état calculé et sa cause.
    pub state: State,
    pub cause: String,
    pub state_since: Option<String>,
    pub components: Vec<i64>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Un changement d'état du service.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub state: State,
    pub cause: String,
    pub at: String,
}

const SELECT: &str = "SELECT s.id, s.target_id, t.name, t.group_name, t.enabled, s.description, \
                      s.aggregation, s.min_ok, s.alert, s.state, s.cause, s.state_since, \
                      s.created_at, s.updated_at \
                      FROM business_services s JOIN targets t ON t.id = s.target_id";

fn from_row(row: &db::Row) -> Result<Service> {
    let aggregation: String = row.try_get("aggregation")?;
    let state: String = row.try_get("state")?;
    Ok(Service {
        id: row.try_get("id")?,
        target_id: row.try_get("target_id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        group: row.try_get("group_name")?,
        aggregation: Aggregation::parse(&aggregation).unwrap_or(Aggregation::All),
        min_ok: row.try_get::<i64, _>("min_ok")?.clamp(1, i64::from(u32::MAX)) as u32,
        alert: row.try_get::<i64, _>("alert")? != 0,
        state: State::parse(&state),
        cause: row.try_get("cause")?,
        state_since: row.try_get("state_since")?,
        components: Vec::new(),
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Composants de chaque service, dans l'ordre d'affichage.
async fn components(pool: &Db) -> Result<HashMap<i64, Vec<i64>>> {
    let rows = db::query(
        "SELECT service_id, component_target_id FROM business_components
         ORDER BY service_id, position, component_target_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des composants des services métier")?;
    let mut out: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in &rows {
        let component: i64 = row.try_get("component_target_id")?;
        out.entry(row.try_get("service_id")?).or_default().push(component);
    }
    Ok(out)
}

pub async fn list(pool: &Db) -> Result<Vec<Service>> {
    let rows = db::query(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY t.name, s.id")))
        .fetch_all(pool)
        .await
        .context("lecture des services métier")?;
    let mut by_service = components(pool).await?;
    rows.iter()
        .map(|row| {
            let mut service = from_row(row)?;
            service.components = by_service.remove(&service.id).unwrap_or_default();
            Ok(service)
        })
        .collect()
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<Service>> {
    let row = db::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE s.id = ?")))
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture d'un service métier")?;
    finish(pool, row).await
}

/// Le service que porte la cible `target_id`, s'il y en a un.
pub async fn by_target(pool: &Db, target_id: i64) -> Result<Option<Service>> {
    let row = db::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE s.target_id = ?")))
        .bind(target_id)
        .fetch_optional(pool)
        .await
        .context("lecture d'un service métier par sa cible")?;
    finish(pool, row).await
}

async fn finish(pool: &Db, row: Option<db::Row>) -> Result<Option<Service>> {
    let Some(row) = row else { return Ok(None) };
    let mut service = from_row(&row)?;
    let rows = db::query(
        "SELECT component_target_id FROM business_components WHERE service_id = ?
         ORDER BY position, component_target_id",
    )
    .bind(service.id)
    .fetch_all(pool)
    .await
    .context("lecture des composants d'un service métier")?;
    service.components =
        rows.iter().map(|r| r.try_get("component_target_id")).collect::<Result<_, _>>()?;
    Ok(Some(service))
}

pub async fn count(pool: &Db) -> Result<i64> {
    db::query_scalar("SELECT COUNT(*) FROM business_services")
        .fetch_one(pool)
        .await
        .context("décompte des services métier")
}

/// Vrai si un autre service que `except` porte déjà ce nom.
pub async fn name_taken(pool: &Db, name: &str, except: Option<i64>) -> Result<bool> {
    let found: Option<i64> = db::query_scalar(
        "SELECT s.id FROM business_services s JOIN targets t ON t.id = s.target_id
         WHERE t.name = ? AND s.id IS DISTINCT FROM ?",
    )
    .bind(name)
    .bind(except)
    .fetch_optional(pool)
    .await
    .context("recherche du nom d'un service métier")?;
    Ok(found.is_some())
}

/// Les cibles de la liste qui n'existent pas.
pub async fn missing_targets(pool: &Db, ids: &[i64]) -> Result<Vec<i64>> {
    let mut missing = Vec::new();
    for id in ids {
        let found: Option<i64> = db::query_scalar("SELECT id FROM targets WHERE id = ?")
            .bind(*id)
            .fetch_optional(pool)
            .await
            .context("recherche d'un composant")?;
        if found.is_none() {
            missing.push(*id);
        }
    }
    Ok(missing)
}

/// Services et composants, indexés par la cible du service : de quoi vérifier
/// l'absence de cycle.
pub async fn definitions(pool: &Db) -> Result<HashMap<i64, ServiceDef>> {
    Ok(list(pool)
        .await?
        .into_iter()
        .map(|s| {
            let def = ServiceDef {
                aggregation: s.aggregation,
                min_ok: s.min_ok,
                components: s.components,
            };
            (s.target_id, def)
        })
        .collect())
}

async fn set_components(tx: &mut db::Tx, service: i64, components: &[i64]) -> Result<()> {
    db::query("DELETE FROM business_components WHERE service_id = ?")
        .bind(service)
        .execute(&mut *tx)
        .await
        .context("remise à zéro des composants")?;
    for (position, component) in components.iter().enumerate() {
        db::query(
            "INSERT INTO business_components (service_id, component_target_id, position)
             VALUES (?, ?, ?)",
        )
        .bind(service)
        .bind(*component)
        .bind(position as i64)
        .execute(&mut *tx)
        .await
        .context("ajout d'un composant")?;
    }
    Ok(())
}

/// Pose ou lève la surcharge qui coupe `service_down` pour la cible du service.
pub async fn apply_alert(pool: &Db, target_id: i64, alert: bool) -> Result<()> {
    if alert {
        crate::notify::policy_store::delete_override(pool, RULE_SERVICE_DOWN, target_id).await?;
    } else {
        crate::notify::policy_store::upsert_override(
            pool,
            &RuleOverride {
                rule_uid: RULE_SERVICE_DOWN.to_string(),
                target_id,
                threshold: None,
                clear_threshold: None,
                enabled: Some(false),
            },
        )
        .await?;
    }
    Ok(())
}

/// Crée la cible du service puis le service ; renvoie l'identifiant du service.
pub async fn create(pool: &Db, cipher: &Cipher, input: &ServiceInput) -> Result<i64> {
    let address = format!("{KIND}:{:016x}", rand::random::<u64>());
    let target_id = db::targets::create(
        pool,
        cipher,
        &TargetInput {
            name: input.name.clone(),
            address,
            kind: KIND.to_string(),
            profile_id: None,
            parent_id: None,
            via_agent: None,
            interval: Duration::from_secs(INTERVAL_SECS),
            enabled: true,
            tags: Default::default(),
            credential: Some(Credential::None),
            group_name: input.group.clone(),
        },
    )
    .await?;
    let created = async {
        let mut tx = pool.begin().await.context("ouverture de la transaction")?;
        let id: i64 = db::query_scalar(
            "INSERT INTO business_services (target_id, description, aggregation, min_ok, alert)
             VALUES (?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(target_id)
        .bind(&input.description)
        .bind(input.aggregation.as_str())
        .bind(i64::from(input.min_ok))
        .bind(i64::from(input.alert))
        .fetch_one(&mut *tx)
        .await
        .context("création d'un service métier")?;
        set_components(&mut tx, id, &input.components).await?;
        tx.commit().await.context("validation du service métier")?;
        Ok::<i64, anyhow::Error>(id)
    }
    .await;
    match created {
        Ok(id) => {
            apply_alert(pool, target_id, input.alert).await?;
            Ok(id)
        }
        Err(error) => {
            // La cible sans service n'aurait aucun sens : on la retire.
            let _ = db::targets::delete(pool, target_id).await;
            Err(error)
        }
    }
}

pub async fn update(pool: &Db, id: i64, input: &ServiceInput) -> Result<bool> {
    let Some(current) = get(pool, id).await? else { return Ok(false) };
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    db::query("UPDATE targets SET name = ?, group_name = ?, updated_at = ? WHERE id = ?")
        .bind(&input.name)
        .bind(&input.group)
        .bind(db::now_iso_z())
        .bind(current.target_id)
        .execute(&mut *tx)
        .await
        .context("mise à jour de la cible d'un service métier")?;
    db::query(
        "UPDATE business_services SET description = ?, aggregation = ?, min_ok = ?, alert = ?,
             updated_at = ?
         WHERE id = ?",
    )
    .bind(&input.description)
    .bind(input.aggregation.as_str())
    .bind(i64::from(input.min_ok))
    .bind(i64::from(input.alert))
    .bind(db::now_iso_z())
    .bind(id)
    .execute(&mut *tx)
    .await
    .context("mise à jour d'un service métier")?;
    set_components(&mut tx, id, &input.components).await?;
    tx.commit().await.context("validation du service métier")?;
    apply_alert(pool, current.target_id, input.alert).await?;
    crate::scheduler::wake();
    Ok(true)
}

/// Supprime le service avec sa cible (la base en cascade le reste).
pub async fn delete(pool: &Db, id: i64) -> Result<Option<i64>> {
    let Some(current) = get(pool, id).await? else { return Ok(None) };
    db::targets::delete(pool, current.target_id).await?;
    Ok(Some(current.target_id))
}

/// Les changements d'état du service, du plus récent au plus ancien.
pub async fn history(pool: &Db, id: i64, limit: i64) -> Result<Vec<Change>> {
    let rows = db::query(
        "SELECT state, cause, at FROM business_history WHERE service_id = ?
         ORDER BY id DESC LIMIT ?",
    )
    .bind(id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .context("lecture de l'historique d'un service métier")?;
    rows.iter()
        .map(|row| {
            let state: String = row.try_get("state")?;
            Ok(Change {
                state: State::parse(&state),
                cause: row.try_get("cause")?,
                at: row.try_get("at")?,
            })
        })
        .collect()
}

/// Retient l'état calculé ; ne journalise que les changements d'état. Renvoie
/// vrai quand l'état a changé.
pub async fn record_state(pool: &Db, service: &Service, state: State, cause: &str) -> Result<bool> {
    if service.state == state && service.cause == cause {
        return Ok(false);
    }
    let changed = service.state != state;
    let now = db::now_iso_z();
    if changed {
        db::query(
            "UPDATE business_services SET state = ?, cause = ?, state_since = ? WHERE id = ?",
        )
        .bind(state.as_str())
        .bind(cause)
        .bind(&now)
        .bind(service.id)
        .execute(pool)
        .await
        .context("enregistrement de l'état d'un service métier")?;
        db::query("INSERT INTO business_history (service_id, state, cause, at) VALUES (?, ?, ?, ?)")
            .bind(service.id)
            .bind(state.as_str())
            .bind(cause)
            .bind(&now)
            .execute(pool)
            .await
            .context("journal d'un service métier")?;
        db::query(
            "DELETE FROM business_history WHERE service_id = ?
               AND id NOT IN (SELECT id FROM business_history WHERE service_id = ?
                              ORDER BY id DESC LIMIT ?)",
        )
        .bind(service.id)
        .bind(service.id)
        .bind(HISTORY_KEPT)
        .execute(pool)
        .await
        .context("élagage du journal d'un service métier")?;
    } else {
        db::query("UPDATE business_services SET cause = ? WHERE id = ?")
            .bind(cause)
            .bind(service.id)
            .execute(pool)
            .await
            .context("enregistrement de la cause d'un service métier")?;
    }
    Ok(changed)
}

/// Humanise l'identifiant d'une règle (`disk_full` → « Disk full »).
fn rule_name(uid: &str) -> String {
    let spaced = uid.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Lit tout ce qu'il faut pour juger les services : cibles, services, alertes en cours.
pub async fn snapshot(pool: &Db) -> Result<Snapshot> {
    let rows = db::query("SELECT id, name, kind, enabled, last_probe_at, last_error FROM targets")
        .fetch_all(pool)
        .await
        .context("lecture des cibles d'un service métier")?;
    let mut targets = HashMap::new();
    for row in &rows {
        let error: Option<String> = row.try_get("last_error")?;
        let last_probe: Option<String> = row.try_get("last_probe_at")?;
        targets.insert(
            row.try_get("id")?,
            TargetInfo {
                name: row.try_get("name")?,
                kind: row.try_get("kind")?,
                enabled: row.try_get::<i64, _>("enabled")? != 0,
                probed: last_probe.is_some(),
                error: error.filter(|e| !e.is_empty()),
            },
        );
    }
    let services = definitions(pool).await?;
    let mut alerts: HashMap<i64, Vec<AlertInfo>> = HashMap::new();
    for alert in db::alerts::list_active(pool).await? {
        let Some(target) = alert.target_id else { continue };
        let state = &alert.state;
        // Seules comptent les alertes qui sonnent : ni en attente, ni coupées
        // par une maintenance, ni écartées.
        if state.phase != Phase::Firing || state.silenced || state.dismissed_at.is_some() {
            continue;
        }
        let down = [RULE_HOST_DOWN, RULE_SERVICE_DOWN].contains(&alert.rule_uid.as_str());
        let name = rule_name(&alert.rule_uid);
        alerts.entry(target).or_default().push(AlertInfo { name, down });
    }
    Ok(Snapshot { targets, services, alerts })
}
