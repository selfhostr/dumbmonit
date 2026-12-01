//! Groupes de relais (migration 0480) : plusieurs agents relais d'un site se
//! partagent les moniteurs confiés au groupe. La répartition elle-même est
//! calculée par [`crate::collectors::relay_groups`] ; ici, seulement ce qui
//! est rangé.
//!
//! **Garde-fou** : une affectation (`relay_group_targets.agent_id`) n'est
//! suivie que si elle est encore valable au moment de la lecture —
//! l'agent est membre du groupe du moniteur, c'est une machine à agent qui
//! se connecte en direct (pas de relais derrière un relais), et le groupe, le
//! moniteur et l'agent sont du même client. Une ligne périmée (agent sorti du
//! groupe, client changé) ne fait donc jamais partir une sonde, ni son secret,
//! vers un relais qui n'a plus à la recevoir : voir [`relay_group_routes`].

use std::collections::HashMap;

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;
use serde::Serialize;

use crate::db::{self, Db};

/// Délai de bascule par défaut : deux minutes de silence.
pub const DEFAULT_FAILOVER_SECS: u64 = 120;
/// Plancher du délai de bascule : un relais en attente longue revient au plus
/// toutes les 25 s ; en dessous d'une minute, un simple aller-retour lent
/// ferait basculer ses moniteurs (et la base le refuse aussi).
pub const MIN_FAILOVER_SECS: u64 = 60;
/// Plafond du délai de bascule : une heure.
pub const MAX_FAILOVER_SECS: u64 = 3600;

/// Affectations valables, `(target_id, agent_id)`, en sous-requête SQL.
///
/// Une macro plutôt qu'une constante : `concat!` l'insère dans des requêtes
/// statiques (le pilote refuse le SQL assemblé à l'exécution).
macro_rules! relay_group_routes {
    () => {
        "SELECT g.target_id AS target_id, g.agent_id AS agent_id
         FROM relay_group_targets g
         JOIN relay_groups r ON r.id = g.group_id
         JOIN relay_group_members m ON m.agent_id = g.agent_id AND m.group_id = g.group_id
         JOIN targets t ON t.id = g.target_id
         JOIN targets a ON a.id = g.agent_id
         WHERE g.agent_id IS NOT NULL
           AND t.kind <> 'agent' AND t.via_agent IS NULL AND t.client_id = r.client_id
           AND a.kind = 'agent' AND a.via_agent IS NULL AND a.client_id = r.client_id"
    };
}
pub(crate) use relay_group_routes;

/// Un groupe de relais tel qu'il est rangé.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RelayGroup {
    pub id: i64,
    pub name: String,
    pub client_id: i64,
    pub failover_delay_secs: u64,
    /// Agents relais du groupe, par identifiant croissant.
    pub members: Vec<TargetId>,
}

/// Un moniteur confié à un groupe, et le relais qui le sonde en ce moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupTarget {
    pub target_id: TargetId,
    pub group_id: i64,
    /// Relais affecté, tel qu'enregistré (peut être périmé : voir
    /// [`relay_group_routes`]).
    pub agent_id: Option<TargetId>,
    pub enabled: bool,
}

fn row_to_group(row: &db::Row) -> Result<RelayGroup> {
    Ok(RelayGroup {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        client_id: row.try_get("client_id")?,
        failover_delay_secs: u64::try_from(row.try_get::<i64, _>("failover_delay_secs")?)
            .unwrap_or(DEFAULT_FAILOVER_SECS),
        members: Vec::new(),
    })
}

/// Tous les groupes, par nom, avec leurs membres.
pub async fn list(pool: &Db) -> Result<Vec<RelayGroup>> {
    let rows = db::query(
        "SELECT id, name, client_id, failover_delay_secs FROM relay_groups ORDER BY name, id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des groupes de relais")?;
    let mut groups = rows.iter().map(row_to_group).collect::<Result<Vec<_>>>()?;
    let members =
        db::query("SELECT group_id, agent_id FROM relay_group_members ORDER BY group_id, agent_id")
            .fetch_all(pool)
            .await
            .context("lecture des membres des groupes de relais")?;
    for row in members {
        let group: i64 = row.try_get("group_id")?;
        if let Some(found) = groups.iter_mut().find(|g| g.id == group) {
            found.members.push(row.try_get("agent_id")?);
        }
    }
    Ok(groups)
}

pub async fn get(pool: &Db, id: i64) -> Result<Option<RelayGroup>> {
    Ok(list(pool).await?.into_iter().find(|group| group.id == id))
}

/// Crée un groupe vide ; rend son identifiant.
pub async fn create(
    pool: &Db,
    name: &str,
    client_id: i64,
    failover_delay_secs: u64,
) -> Result<i64> {
    let row = db::query(
        "INSERT INTO relay_groups (name, client_id, failover_delay_secs, created_at)
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(client_id)
    .bind(i64::try_from(failover_delay_secs).unwrap_or(i64::MAX))
    .bind(db::now())
    .fetch_one(pool)
    .await
    .context("création du groupe de relais")?;
    Ok(row.try_get("id")?)
}

/// Renomme un groupe, change son délai de bascule et son client. Faux s'il
/// n'existe pas.
pub async fn update(
    pool: &Db,
    id: i64,
    name: &str,
    client_id: i64,
    failover_delay_secs: u64,
) -> Result<bool> {
    let result = db::query(
        "UPDATE relay_groups SET name = ?, client_id = ?, failover_delay_secs = ? WHERE id = ?",
    )
    .bind(name)
    .bind(client_id)
    .bind(i64::try_from(failover_delay_secs).unwrap_or(i64::MAX))
    .bind(id)
    .execute(pool)
    .await
    .context("mise à jour du groupe de relais")?;
    Ok(result.rows_affected() > 0)
}

/// Remplace les membres d'un groupe. Un agent membre d'un autre groupe y est
/// retiré : l'appelant a vérifié avant (et l'a refusé) ; c'est le dernier mot
/// de la clé primaire. Les moniteurs du groupe affectés à un relais sorti
/// seront répartis de nouveau au prochain passage.
pub async fn set_members(pool: &Db, id: i64, members: &[TargetId]) -> Result<()> {
    let mut tx = pool.begin().await.context("ouverture de la transaction des membres")?;
    db::query("DELETE FROM relay_group_members WHERE group_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("retrait des membres du groupe de relais")?;
    for agent in members {
        db::query(
            "INSERT INTO relay_group_members (agent_id, group_id) VALUES (?, ?)
             ON CONFLICT(agent_id) DO UPDATE SET group_id = excluded.group_id",
        )
        .bind(agent)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("ajout d'un membre au groupe de relais")?;
    }
    tx.commit().await.context("validation des membres du groupe de relais")?;
    crate::scheduler::wake();
    Ok(())
}

/// Supprime un groupe. Faux s'il n'existe pas.
pub async fn delete(pool: &Db, id: i64) -> Result<bool> {
    let result = db::query("DELETE FROM relay_groups WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("suppression du groupe de relais")?;
    crate::scheduler::wake();
    Ok(result.rows_affected() > 0)
}

/// Groupe dont cet agent est membre.
pub async fn group_of_member(pool: &Db, agent: TargetId) -> Result<Option<i64>> {
    db::query_scalar("SELECT group_id FROM relay_group_members WHERE agent_id = ?")
        .bind(agent)
        .fetch_optional(pool)
        .await
        .context("groupe d'un relais")
}

/// Groupe d'un moniteur, s'il est confié à un groupe.
pub async fn group_of_target(pool: &Db, target: TargetId) -> Result<Option<i64>> {
    db::query_scalar("SELECT group_id FROM relay_group_targets WHERE target_id = ?")
        .bind(target)
        .fetch_optional(pool)
        .await
        .context("groupe d'un moniteur")
}

/// Confie un moniteur à un groupe (`Some`) ou le lui retire (`None`). Rester
/// dans le même groupe garde le relais affecté ; changer de groupe le remet
/// à répartir.
pub async fn set_target_group(pool: &Db, target: TargetId, group: Option<i64>) -> Result<()> {
    match group {
        None => {
            db::query("DELETE FROM relay_group_targets WHERE target_id = ?")
                .bind(target)
                .execute(pool)
                .await
                .context("retrait d'un moniteur de son groupe de relais")?;
        }
        Some(group) => {
            db::query(
                "INSERT INTO relay_group_targets (target_id, group_id, agent_id, assigned_at)
                 VALUES (?, ?, NULL, NULL)
                 ON CONFLICT(target_id) DO UPDATE SET
                     agent_id = CASE WHEN relay_group_targets.group_id = excluded.group_id
                                     THEN relay_group_targets.agent_id END,
                     assigned_at = CASE WHEN relay_group_targets.group_id = excluded.group_id
                                        THEN relay_group_targets.assigned_at END,
                     group_id = excluded.group_id",
            )
            .bind(target)
            .bind(group)
            .execute(pool)
            .await
            .context("affectation d'un moniteur à un groupe de relais")?;
        }
    }
    crate::scheduler::wake();
    Ok(())
}

/// Moniteurs confiés à des groupes, avec leur relais enregistré. Seulement
/// ceux qu'un relais du groupe peut recevoir : pas une machine à agent, pas
/// un moniteur qui a aussi un relais choisi, et du même client que le groupe.
pub async fn targets(pool: &Db) -> Result<Vec<GroupTarget>> {
    let rows = db::query(
        "SELECT g.target_id, g.group_id, g.agent_id, t.enabled
         FROM relay_group_targets g
         JOIN relay_groups r ON r.id = g.group_id
         JOIN targets t ON t.id = g.target_id
         WHERE t.kind <> 'agent' AND t.via_agent IS NULL AND t.client_id = r.client_id
         ORDER BY g.target_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des moniteurs des groupes de relais")?;
    rows.iter()
        .map(|row| {
            Ok(GroupTarget {
                target_id: row.try_get("target_id")?,
                group_id: row.try_get("group_id")?,
                agent_id: row.try_get("agent_id")?,
                enabled: row.try_get::<i64, _>("enabled")? != 0,
            })
        })
        .collect()
}

/// Ce qu'un moniteur confié à un groupe montre : son groupe, et le relais qui
/// le sonde en ce moment (`None` : aucun relais du groupe n'est disponible).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetGroupView {
    pub group_id: i64,
    pub agent_id: Option<TargetId>,
}

/// Groupe et relais effectif de chaque moniteur confié à un groupe.
pub async fn target_views(pool: &Db) -> Result<HashMap<TargetId, TargetGroupView>> {
    let rows = db::query(concat!(
        "SELECT g.target_id, g.group_id, gr.agent_id
         FROM relay_group_targets g
         LEFT JOIN (",
        relay_group_routes!(),
        ") gr ON gr.target_id = g.target_id"
    ))
    .fetch_all(pool)
    .await
    .context("lecture des groupes des moniteurs")?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get("target_id")?,
                TargetGroupView {
                    group_id: row.try_get("group_id")?,
                    agent_id: row.try_get("agent_id")?,
                },
            ))
        })
        .collect()
}

/// Groupe et relais effectif d'un moniteur.
pub async fn target_view(pool: &Db, target: TargetId) -> Result<Option<TargetGroupView>> {
    Ok(target_views(pool).await?.remove(&target))
}

/// Relais valables des groupes : seulement ceux qui ont le droit de recevoir
/// les moniteurs de leur groupe (machine à agent, connexion directe, même
/// client que le groupe). Par groupe, identifiants croissants.
pub async fn eligible_members(pool: &Db) -> Result<HashMap<i64, Vec<TargetId>>> {
    let rows = db::query(
        "SELECT m.group_id, m.agent_id
         FROM relay_group_members m
         JOIN relay_groups r ON r.id = m.group_id
         JOIN targets a ON a.id = m.agent_id
         WHERE a.kind = 'agent' AND a.via_agent IS NULL AND a.client_id = r.client_id
         ORDER BY m.group_id, m.agent_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des relais valables des groupes")?;
    let mut map: HashMap<i64, Vec<TargetId>> = HashMap::new();
    for row in rows {
        map.entry(row.try_get("group_id")?).or_default().push(row.try_get("agent_id")?);
    }
    Ok(map)
}

/// Moniteurs actifs que chaque relais sonde en direct (`via_agent`), hors
/// groupes : la charge de départ de l'équilibreur.
pub async fn direct_loads(pool: &Db) -> Result<HashMap<TargetId, usize>> {
    let rows = db::query(
        "SELECT via_agent, COUNT(*) AS n FROM targets
         WHERE via_agent IS NOT NULL AND kind <> 'agent' AND enabled = 1
         GROUP BY via_agent",
    )
    .fetch_all(pool)
    .await
    .context("charge directe des relais")?;
    rows.into_iter()
        .map(|row| Ok((row.try_get("via_agent")?, row.try_get::<i64, _>("n")?.max(0) as usize)))
        .collect()
}

/// Enregistre de nouvelles affectations, d'un bloc.
pub async fn save_assignments(pool: &Db, changes: &[(TargetId, TargetId)]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let now = db::now();
    let mut tx = pool.begin().await.context("ouverture de la transaction des affectations")?;
    for (target, agent) in changes {
        db::query(
            "UPDATE relay_group_targets SET agent_id = ?, assigned_at = ? WHERE target_id = ?",
        )
        .bind(agent)
        .bind(&now)
        .bind(target)
        .execute(&mut *tx)
        .await
        .context("affectation d'un moniteur à un relais du groupe")?;
    }
    tx.commit().await.context("validation des affectations")?;
    Ok(())
}

/// Moniteurs confiés à un groupe qu'aucun relais du groupe ne sonde pour
/// l'instant, avec le nom de leur groupe. Le serveur ne les sonde **pas** à
/// leur place : ils sont dans un autre réseau.
pub async fn unrouted(pool: &Db) -> Result<HashMap<TargetId, String>> {
    let rows = db::query(concat!(
        "SELECT g.target_id, r.name
         FROM relay_group_targets g
         JOIN relay_groups r ON r.id = g.group_id
         JOIN targets t ON t.id = g.target_id
         WHERE t.kind <> 'agent' AND t.via_agent IS NULL
           AND g.target_id NOT IN (SELECT x.target_id FROM (",
        relay_group_routes!(),
        ") x)"
    ))
    .fetch_all(pool)
    .await
    .context("lecture des moniteurs de groupe sans relais")?;
    rows.into_iter().map(|row| Ok((row.try_get("target_id")?, row.try_get("name")?))).collect()
}

/// Par où passe la sonde d'un moniteur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Le serveur l'interroge lui-même.
    Direct,
    /// Cet agent relais l'interroge (relais choisi, ou relais du groupe).
    Relay(TargetId),
    /// Confié au groupe nommé, dont aucun relais n'est disponible : personne
    /// ne l'interroge, surtout pas le serveur.
    Unrouted(String),
}

/// Le chemin de la sonde d'un moniteur : son relais s'il en a un, sinon le
/// relais que son groupe lui a choisi, sinon le serveur.
pub async fn route(pool: &Db, target: TargetId) -> Result<Route> {
    if let Some(agent) = db::targets::relay_of(pool, target).await? {
        return Ok(Route::Relay(agent));
    }
    let row = db::query(concat!(
        "SELECT r.name, gr.agent_id
         FROM relay_group_targets g
         JOIN relay_groups r ON r.id = g.group_id
         LEFT JOIN (",
        relay_group_routes!(),
        ") gr ON gr.target_id = g.target_id
         WHERE g.target_id = ?"
    ))
    .bind(target)
    .fetch_optional(pool)
    .await
    .context("chemin de la sonde d'un moniteur")?;
    let Some(row) = row else { return Ok(Route::Direct) };
    Ok(match row.try_get::<Option<TargetId>, _>("agent_id")? {
        Some(agent) => Route::Relay(agent),
        None => Route::Unrouted(row.try_get("name")?),
    })
}

/// Message d'un moniteur dont le groupe n'a aucun relais disponible. Sans le
/// préfixe « Timed out » : c'est un réglage à revoir (groupe vide, relais pas
/// en mode relais), pas une panne de l'équipement — affiché, pas notifié.
pub fn unrouted_message(group: &str) -> String {
    format!(
        "No relay of the group \"{group}\" can probe this monitor: add a connected relay agent \
         to the group"
    )
}

/// Nom du groupe de chaque moniteur confié à un groupe (export, GitOps,
/// carte de topologie).
pub async fn group_names(pool: &Db) -> Result<HashMap<TargetId, String>> {
    let rows = db::query(
        "SELECT g.target_id, r.name FROM relay_group_targets g
         JOIN relay_groups r ON r.id = g.group_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des groupes de relais des moniteurs")?;
    rows.into_iter().map(|row| Ok((row.try_get("target_id")?, row.try_get("name")?))).collect()
}

/// Nombre de moniteurs de chaque groupe.
pub async fn target_counts(pool: &Db) -> Result<HashMap<i64, usize>> {
    let rows =
        db::query("SELECT group_id, COUNT(*) AS n FROM relay_group_targets GROUP BY group_id")
            .fetch_all(pool)
            .await
            .context("décompte des moniteurs des groupes de relais")?;
    rows.into_iter()
        .map(|row| Ok((row.try_get("group_id")?, row.try_get::<i64, _>("n")?.max(0) as usize)))
        .collect()
}
