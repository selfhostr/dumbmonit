//! Exécution d'un plan ([`super::plan`]).
//!
//! Le plan a été fait sur une photographie ; entre-temps, un autre cycle a pu
//! passer. Chaque écriture qui pourrait doubler un moniteur s'appuie donc sur
//! la base, pas sur la photographie :
//!
//! - un enfant n'est enregistré que si sa clé d'origine est libre (contrainte
//!   d'unicité) ; perdu, le moniteur tout juste créé est supprimé aussitôt ;
//! - un moniteur ping ne se crée pas deux fois pour la même adresse (unicité
//!   type + adresse des moniteurs) : celui qui est apparu entre-temps est lié ;
//! - un parent n'est posé que s'il ne ferme aucune boucle, relue en base.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use anyhow::Result;
use dumbmonit_proto::{Credential, TargetId};
use serde::Serialize;

use super::plan::{Action, Existing, Step};
use crate::db;
use crate::db::auto_children::{self as store, Link, NewLink, Rules};
use crate::state::AppState;

/// Type des moniteurs créés : la sonde de présence d'une machine.
pub const CHILD_KIND: &str = "ping";

/// Période des moniteurs créés.
const CHILD_INTERVAL: Duration = Duration::from_secs(60);

/// Ce qu'une synchronisation a fait.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub created: usize,
    pub linked: usize,
    pub updated: usize,
    pub marked: usize,
    pub removed: usize,
    pub released: usize,
    /// Écritures abandonnées parce qu'un autre cycle les avait déjà faites.
    pub raced: usize,
    pub errors: Vec<String>,
}

impl Outcome {
    /// Vrai quand rien n'a changé.
    pub fn is_quiet(&self) -> bool {
        let changes = [self.created, self.linked, self.updated, self.marked, self.removed];
        changes.iter().sum::<usize>() + self.released == 0 && self.errors.is_empty()
    }
}

/// Ce que l'exécution consulte.
pub struct Run<'a> {
    pub state: &'a AppState,
    pub root: &'a Existing,
    pub rules: &'a Rules,
    pub links: HashMap<i64, &'a Link>,
    pub targets: HashMap<TargetId, &'a Existing>,
}

/// Exécute le plan, dans l'ordre (nœuds d'abord). Une étape en échec est
/// notée et n'arrête pas les suivantes.
pub async fn apply(run: &Run<'_>, steps: &[Step]) -> Outcome {
    let mut outcome = Outcome::default();
    // Nœuds créés dans cette passe, pour leurs invités.
    let mut placed: HashMap<String, TargetId> = HashMap::new();
    for step in steps {
        let result = match step.action {
            Action::Create => create(run, step, &mut placed, &mut outcome).await,
            Action::Link => match step.target_id {
                Some(id) => {
                    let parent = parent_of(run, step, &placed);
                    adopt(run, step, id, parent, &mut placed, &mut outcome).await
                }
                None => Ok(()),
            },
            Action::Update => update(run, step, &placed, &mut outcome).await,
            Action::Keep => keep(run, step, &placed).await,
            Action::Missing => mark(run, step, &mut outcome).await,
            Action::Remove | Action::Release => retire(run, step, &mut outcome).await,
            Action::Skip => Ok(()),
        };
        if let Err(error) = result {
            outcome.errors.push(format!("{}: {error:#}", step.name));
        }
    }
    outcome
}

/// Le parent voulu : un moniteur existant, le nœud créé dans la passe, à
/// défaut le parent lui-même.
fn parent_of(run: &Run<'_>, step: &Step, placed: &HashMap<String, TargetId>) -> TargetId {
    step.parent_id
        .or_else(|| step.parent_key.as_ref().and_then(|key| placed.get(key).copied()))
        .unwrap_or(run.root.id)
}

async fn create(
    run: &Run<'_>,
    step: &Step,
    placed: &mut HashMap<String, TargetId>,
    outcome: &mut Outcome,
) -> Result<()> {
    let Some(address) = step.address.clone() else { return Ok(()) };
    let pool = &run.state.pool;
    let parent = parent_of(run, step, placed);
    let folder = if run.rules.folder.is_empty() { &run.root.group_name } else { &run.rules.folder };
    let input = db::targets::TargetInput {
        name: step.name.clone(),
        address: address.clone(),
        kind: CHILD_KIND.to_string(),
        profile_id: None,
        parent_id: Some(parent),
        // Un parent joint par un agent relais l'est depuis un réseau distant :
        // ses enfants aussi.
        via_agent: run.root.via_agent,
        interval: CHILD_INTERVAL,
        enabled: true,
        tags: BTreeMap::new(),
        credential: Some(Credential::None),
        group_name: folder.clone(),
    };
    let id = match db::targets::create(pool, &run.state.cipher, &input).await {
        Ok(id) => id,
        Err(error) if db::unique_violation(&error).is_some() => {
            // Un moniteur ping de cette adresse est apparu entre le plan et
            // l'écriture : il est lié, jamais doublé.
            let found = db::targets::find_by_address(pool, CHILD_KIND, &address).await?;
            let Some((id, None)) = found else {
                anyhow::bail!("a ping monitor for {address} exists and is managed elsewhere");
            };
            return adopt(run, step, id, parent, placed, outcome).await;
        }
        Err(error) => return Err(error),
    };
    let link = NewLink {
        origin_key: &step.key,
        source_id: Some(run.root.id),
        target_id: Some(id),
        item_kind: step.kind.as_str(),
        external_name: &step.name,
        address: &address,
        adopted: false,
        parent_set: Some(parent),
        missing_since: None,
    };
    if !store::insert_link(pool, &link).await? {
        // Un autre cycle a enregistré cet enfant entre-temps : le moniteur
        // tout juste créé, encore jamais sondé, est de trop.
        db::targets::delete(pool, id).await?;
        outcome.raced += 1;
        return Ok(());
    }
    placed.insert(step.key.clone(), id);
    outcome.created += 1;
    Ok(())
}

/// Lie un moniteur existant à l'enfant et le range sous son parent.
async fn adopt(
    run: &Run<'_>,
    step: &Step,
    id: TargetId,
    parent: TargetId,
    placed: &mut HashMap<String, TargetId>,
    outcome: &mut Outcome,
) -> Result<()> {
    let pool = &run.state.pool;
    let previous = step.link_id.and_then(|link| run.links.get(&link).copied());
    let claimed = match previous {
        // Le moniteur d'un enfant disparu passe à celui-ci (machine recréée
        // sous un autre identifiant, même adresse).
        Some(link) => {
            let (root, kind) = (run.root.id, step.kind.as_str());
            let moved = store::rekey(pool, link.id, &step.key, root, kind).await?;
            if moved {
                let address = &link.address;
                store::touch(pool, link.id, root, &step.name, address, Some(parent)).await?;
            }
            moved
        }
        None => {
            let link = NewLink {
                origin_key: &step.key,
                source_id: Some(run.root.id),
                target_id: Some(id),
                item_kind: step.kind.as_str(),
                external_name: &step.name,
                address: "",
                adopted: true,
                parent_set: Some(parent),
                missing_since: None,
            };
            store::insert_link(pool, &link).await?
        }
    };
    if !claimed {
        outcome.raced += 1;
        return Ok(());
    }
    if previous.is_some_and(|link| link.paused) {
        set_enabled(run.state, id, true).await?;
    }
    set_parent(pool, id, parent).await?;
    placed.insert(step.key.clone(), id);
    outcome.linked += 1;
    Ok(())
}

async fn update(
    run: &Run<'_>,
    step: &Step,
    placed: &HashMap<String, TargetId>,
    outcome: &mut Outcome,
) -> Result<()> {
    let Some(id) = step.target_id else { return Ok(()) };
    let Some(link) = step.link_id.and_then(|link| run.links.get(&link).copied()) else {
        return Ok(());
    };
    let pool = &run.state.pool;
    let mut parent_set = link.parent_set;
    if step.changes.contains(&"parent") {
        let parent = parent_of(run, step, placed);
        if set_parent(pool, id, parent).await? {
            parent_set = Some(parent);
        }
    }
    if step.changes.contains(&"name") {
        db::query("UPDATE targets SET name = ?, updated_at = ? WHERE id = ?")
            .bind(&step.name)
            .bind(db::now_iso_z())
            .bind(id)
            .execute(pool)
            .await?;
    }
    let mut address = link.address.clone();
    if let Some(new) = step.address.as_ref().filter(|_| step.changes.contains(&"address")) {
        let changed = db::query("UPDATE targets SET address = ?, updated_at = ? WHERE id = ?")
            .bind(new)
            .bind(db::now_iso_z())
            .bind(id)
            .execute(pool)
            .await;
        match changed {
            Ok(_) => address = new.clone(),
            // Un autre moniteur ping vise déjà la nouvelle adresse : on garde
            // l'ancienne et on le dit.
            Err(error) if error.as_database_error().is_some_and(|e| e.is_unique_violation()) => {
                outcome.errors.push(format!(
                    "{}: another ping monitor already uses {new}; the address was kept",
                    step.name
                ));
            }
            Err(error) => return Err(error.into()),
        }
    }
    if step.changes.contains(&"restore") && link.paused {
        set_enabled(run.state, id, true).await?;
    }
    store::touch(pool, link.id, run.root.id, &step.name, &address, parent_set).await?;
    outcome.updated += 1;
    Ok(())
}

/// Rien de visible ; l'enfant change seulement de parent d'origine, ou
/// note le parent qu'il a (lot restauré sans lui).
async fn keep(run: &Run<'_>, step: &Step, placed: &HashMap<String, TargetId>) -> Result<()> {
    let Some(link) = step.link_id.and_then(|link| run.links.get(&link).copied()) else {
        return Ok(());
    };
    if step.take_over || link.parent_set.is_none() {
        let parent = link.parent_set.unwrap_or_else(|| parent_of(run, step, placed));
        let pool = &run.state.pool;
        store::touch(pool, link.id, run.root.id, &step.name, &link.address, Some(parent)).await?;
    }
    Ok(())
}

/// Marque un enfant disparu ; un moniteur créé ici est mis en pause et ses
/// alertes éteintes sans bruit.
async fn mark(run: &Run<'_>, step: &Step, outcome: &mut Outcome) -> Result<()> {
    let Some(link) = step.link_id.and_then(|link| run.links.get(&link).copied()) else {
        return Ok(());
    };
    if link.missing_since.is_some() {
        return Ok(());
    }
    let target = link.target_id.and_then(|id| run.targets.get(&id).copied());
    let pause = !link.adopted && target.is_some_and(|t| t.enabled);
    if let Some(target) = target.filter(|_| pause) {
        set_enabled(run.state, target.id, false).await?;
        crate::web::targets::forget_alerts_of(run.state, target.id).await;
    }
    store::mark_missing(&run.state.pool, link.id, pause).await?;
    outcome.marked += 1;
    Ok(())
}

/// Retire un enfant disparu depuis plus que le délai : supprime le moniteur
/// créé ici, délie celui qui existait avant.
async fn retire(run: &Run<'_>, step: &Step, outcome: &mut Outcome) -> Result<()> {
    let Some(link) = step.link_id.and_then(|link| run.links.get(&link).copied()) else {
        return Ok(());
    };
    let pool = &run.state.pool;
    store::delete_link(pool, link.id).await?;
    match link.target_id {
        Some(id) if !link.adopted && step.action == Action::Remove => {
            if db::targets::delete(pool, id).await? {
                crate::web::targets::forget(run.state, id).await;
            }
            outcome.removed += 1;
        }
        _ => outcome.released += 1,
    }
    Ok(())
}

async fn set_enabled(state: &AppState, id: TargetId, enabled: bool) -> Result<()> {
    db::query("UPDATE targets SET enabled = ?, updated_at = ? WHERE id = ?")
        .bind(i64::from(enabled))
        .bind(db::now_iso_z())
        .bind(id)
        .execute(&state.pool)
        .await?;
    if enabled {
        crate::scheduler::wake();
    }
    Ok(())
}

/// Range `id` sous `parent`, sauf si la base dit que cela fermerait une
/// boucle. Vrai si le parent est posé.
async fn set_parent(pool: &db::Db, id: TargetId, parent: TargetId) -> Result<bool> {
    if id == parent || would_loop(pool, id, parent).await? {
        return Ok(false);
    }
    db::query("UPDATE targets SET parent_id = ?, updated_at = ? WHERE id = ?")
        .bind(parent)
        .bind(db::now_iso_z())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(true)
}

/// Vrai quand `parent` dépend déjà de `child`.
async fn would_loop(pool: &db::Db, child: TargetId, parent: TargetId) -> Result<bool> {
    let mut at = Some(parent);
    let mut seen = HashSet::new();
    while let Some(id) = at {
        if id == child {
            return Ok(true);
        }
        if !seen.insert(id) {
            return Ok(false);
        }
        let next: Option<Option<TargetId>> =
            db::query_scalar("SELECT parent_id FROM targets WHERE id = ?")
                .bind(id)
                .fetch_optional(pool)
                .await?;
        at = next.flatten();
    }
    Ok(false)
}
