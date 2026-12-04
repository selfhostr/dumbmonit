//! Paquets d'intégration installés sur cette instance.
//!
//! Le format, la vérification et la collecte vivent dans `dumbmonit-pack` ; ici,
//! seulement ce qui tient au serveur : la table `packs`, l'enregistrement des
//! collecteurs dans le registre (sans redémarrage), les règles d'alerte livrées
//! par un paquet et les seuils réglés par équipement.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use dumbmonit_collectors::snmp::Catalog;
use dumbmonit_pack::{KIND_PREFIX, Pack, PackCollector, PackRule};
use dumbmonit_proto::Target;
use serde::Serialize;
use tracing::{info, warn};

use crate::alerting::model::{AnomalyParams, TargetSelector};
use crate::collectors::Registry;
use crate::db::{self, Db};

pub mod registry;

/// Rappel d'une alerte de paquet tant qu'elle dure : celui des règles livrées.
const REPEAT: Duration = Duration::from_secs(6 * 3600);

/// Un paquet tel qu'il est enregistré.
#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub id: String,
    pub version: String,
    pub sha256: String,
    pub enabled: bool,
    /// UTC, sans suffixe, comme tous les horodatages du serveur.
    pub installed_at: String,
    #[serde(skip)]
    pub yaml: String,
}

fn installed(row: &db::Row) -> Result<Installed> {
    Ok(Installed {
        id: row.try_get("id")?,
        version: row.try_get("version")?,
        sha256: row.try_get("sha256")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        installed_at: row.try_get("installed_at")?,
        yaml: row.try_get("yaml")?,
    })
}

pub async fn list(pool: &Db) -> Result<Vec<Installed>> {
    let rows =
        db::query("SELECT id, version, yaml, sha256, enabled, installed_at FROM packs ORDER BY id")
            .fetch_all(pool)
            .await
            .context("lecture des paquets")?;
    rows.iter().map(installed).collect()
}

pub async fn get(pool: &Db, id: &str) -> Result<Option<Installed>> {
    let row = db::query(
        "SELECT id, version, yaml, sha256, enabled, installed_at FROM packs WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("lecture du paquet")?;
    row.as_ref().map(installed).transpose()
}

/// Ce qu'une installation a changé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Saved {
    Created,
    Updated,
    Unchanged,
}

/// Enregistre un paquet vérifié. Une mise à jour garde l'état activé ou non.
pub async fn save(pool: &Db, pack: &Pack) -> Result<Saved> {
    let existing = get(pool, pack.id()).await?;
    if existing.as_ref().is_some_and(|existing| existing.sha256 == pack.sha256()) {
        return Ok(Saved::Unchanged);
    }
    db::query(
        "INSERT INTO packs (id, version, yaml, sha256, enabled) VALUES (?, ?, ?, ?, 1)
         ON CONFLICT(id) DO UPDATE SET version = excluded.version, yaml = excluded.yaml,
             sha256 = excluded.sha256, installed_at = ?",
    )
    .bind(pack.id())
    .bind(pack.version())
    .bind(pack.yaml())
    .bind(pack.sha256())
    .bind(crate::db::now())
    .execute(pool)
    .await
    .context("enregistrement du paquet")?;
    Ok(if existing.is_some() { Saved::Updated } else { Saved::Created })
}

/// Préfixe des uid de règles d'un paquet.
pub fn rule_prefix(id: &str) -> String {
    format!("pack:{id}:")
}

/// Supprime un paquet et ses règles ; faux s'il n'existait pas.
pub async fn remove(pool: &Db, id: &str) -> Result<bool> {
    let mut tx = pool.begin().await?;
    let prefix = rule_prefix(id);
    db::query("DELETE FROM alert_rules WHERE substr(uid, 1, CAST(? AS INTEGER)) = ?")
        .bind(prefix.len() as i64)
        .bind(&prefix)
        .execute(&mut *tx)
        .await
        .context("suppression des règles du paquet")?;
    db::query("DELETE FROM rule_overrides WHERE substr(rule_uid, 1, CAST(? AS INTEGER)) = ?")
        .bind(prefix.len() as i64)
        .bind(&prefix)
        .execute(&mut *tx)
        .await
        .context("suppression des seuils du paquet")?;
    let removed = db::query("DELETE FROM packs WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("suppression du paquet")?
        .rows_affected()
        > 0;
    tx.commit().await?;
    Ok(removed)
}

pub async fn set_enabled(pool: &Db, id: &str, enabled: bool) -> Result<bool> {
    Ok(db::query("UPDATE packs SET enabled = ? WHERE id = ?")
        .bind(i64::from(enabled))
        .bind(id)
        .execute(pool)
        .await
        .context("activation du paquet")?
        .rows_affected()
        > 0)
}

/// Nombre d'équipements qui utilisent le type d'un paquet.
pub async fn targets_using(pool: &Db, id: &str) -> Result<i64> {
    Ok(db::query("SELECT COUNT(*) AS n FROM targets WHERE kind = ?")
        .bind(format!("{KIND_PREFIX}{id}"))
        .fetch_one(pool)
        .await
        .context("décompte des équipements du paquet")?
        .try_get("n")?)
}

/// Installe les règles d'un paquet qui n'existent pas encore.
///
/// `ON CONFLICT DO NOTHING` sur `uid`, comme les règles livrées : une règle que
/// l'utilisateur a modifiée n'est jamais réécrite par une mise à jour du paquet.
pub async fn install_rules(pool: &Db, pack: &Pack) -> Result<usize> {
    let selector = serde_json::to_string(&TargetSelector::All)?;
    let params = serde_json::to_string(&AnomalyParams::default())?;
    let mut inserted = 0;
    for rule in pack.rules() {
        inserted += insert_rule(pool, rule, &selector, &params).await?;
    }
    Ok(inserted)
}

async fn insert_rule(pool: &Db, rule: &PackRule, selector: &str, params: &str) -> Result<usize> {
    let result = db::query(
        "INSERT INTO alert_rules
             (uid, name, description, kind, query, operator, threshold, clear_threshold,
              for_secs, severity, selector, channels, params, unit, repeat_secs,
              escalate_after_secs, enabled, builtin)
         VALUES (?, ?, ?, 'threshold', ?, ?, ?, NULL, ?, ?, ?, '[]', ?, ?, ?, NULL, 1, 0)
         ON CONFLICT DO NOTHING",
    )
    .bind(&rule.uid)
    .bind(&rule.title)
    .bind(&rule.description)
    .bind(&rule.expr)
    .bind(&rule.op)
    .bind(rule.threshold)
    .bind(rule.for_secs as i64)
    .bind(&rule.severity)
    .bind(selector)
    .bind(params)
    .bind(&rule.unit)
    .bind(REPEAT.as_secs() as i64)
    .execute(pool)
    .await
    .with_context(|| format!("insertion de la règle « {} »", rule.uid))?;
    Ok(result.rows_affected() as usize)
}

/// Les paquets activés, relus et vérifiés. Un paquet devenu illisible (format
/// resserré par une nouvelle version, par exemple) est signalé et ignoré :
/// les autres restent en service.
pub async fn load_enabled(pool: &Db) -> Result<Vec<Arc<Pack>>> {
    let mut packs = Vec::new();
    for row in list(pool).await? {
        if !row.enabled {
            continue;
        }
        match Pack::parse(&row.yaml) {
            Ok(pack) => packs.push(Arc::new(pack)),
            Err(error) => {
                warn!(pack = %row.id, %error, "paquet d'intégration ignoré : il ne passe plus la vérification")
            }
        }
    }
    Ok(packs)
}

/// YAML des paquets actifs, par type de cible : ce qu'une sonde relayée
/// emporte pour que l'agent relais exécute le paquet (il n'en a pas d'autre
/// copie). Tenu par [`activate`] et [`deactivate`], comme le registre.
static RELAYED: LazyLock<RwLock<HashMap<String, Arc<str>>>> = LazyLock::new(Default::default);

/// Le YAML du paquet actif de ce type, pour une sonde relayée ; `None` pour
/// tout autre type.
pub fn relay_source(kind: &str) -> Option<Arc<str>> {
    if !kind.starts_with(KIND_PREFIX) {
        return None;
    }
    RELAYED.read().ok()?.get(kind).cloned()
}

fn forget_relayed(kind: &str) {
    if let Ok(mut held) = RELAYED.write() {
        held.remove(kind);
    }
}

/// Enregistre le collecteur d'un paquet ; sans effet pour un paquet SNMP seul.
pub fn activate(registry: &Registry, pack: &Arc<Pack>) -> Result<(), String> {
    if !pack.has_collector() {
        return Ok(());
    }
    registry.register_runtime(Arc::new(PackCollector::new(pack.clone())))?;
    if let Ok(mut held) = RELAYED.write() {
        held.insert(pack.kind().to_string(), Arc::from(pack.yaml()));
    }
    Ok(())
}

pub fn deactivate(registry: &Registry, id: &str) {
    let kind = format!("{KIND_PREFIX}{id}");
    registry.unregister_runtime(&kind);
    forget_relayed(&kind);
}

/// Aligne le registre sur la table : chaque paquet activé est enregistré, tout
/// type `pack.*` qui n'y correspond plus est retiré. Sert au démarrage et après
/// une restauration.
pub async fn sync_registry(pool: &Db, registry: &Registry) -> Result<()> {
    let packs = load_enabled(pool).await?;
    let wanted: HashSet<String> = packs.iter().map(|pack| pack.kind().to_string()).collect();
    for kind in registry.runtime_kinds() {
        if kind.starts_with(KIND_PREFIX) && !wanted.contains(&*kind) {
            registry.unregister_runtime(&kind);
            forget_relayed(&kind);
        }
    }
    for pack in &packs {
        if let Err(error) = activate(registry, pack) {
            warn!(pack = pack.id(), %error, "paquet d'intégration non enregistré");
        }
    }
    if !packs.is_empty() {
        info!(packs = ?packs.iter().map(|p| p.id()).collect::<Vec<_>>(), "integration packs loaded");
    }
    Ok(())
}

/// Le catalogue SNMP livré, complété des profils des paquets activés.
///
/// Lu une fois au démarrage : un profil SNMP installé ensuite attend le
/// prochain redémarrage (l'API le dit).
pub fn snmp_catalog(base: &Catalog, packs: &[Arc<Pack>]) -> Option<Catalog> {
    let profiles: Vec<_> = packs.iter().flat_map(|pack| pack.snmp_profiles()).collect();
    if profiles.is_empty() {
        return None;
    }
    let mut catalog = base.clone();
    for profile in profiles {
        if let Err(error) = catalog.add_source(&profile.id, &profile.source) {
            warn!(profile = %profile.id, %error, "profil SNMP de paquet ignoré");
        }
    }
    Some(catalog)
}

/// Règles livrées des types devenus paquets ([`dumbmonit_collectors::MOVED_TO_PACKS`]),
/// retirées avec eux : chaque paquet installe les siennes (`pack:<id>:<nom>`).
const MOVED_RULES: &[&str] = &[
    "meraki_device_offline",
    "meraki_uplink_failed",
    "meraki_license_problem",
    "meraki_license_expiring",
    "paloalto_interface_down",
    "paloalto_ha_peer_lost",
    "paloalto_ha_out_of_sync",
    "paloalto_ha_not_functional",
    "paloalto_session_table_full",
    "paloalto_cpu_high",
    "paloalto_memory_high",
    "paloalto_license_expiring",
    "paloalto_commit_failed",
    "sonicwall_interface_down",
    "unifiprotect_camera_offline",
    "unifiprotect_camera_not_recording",
    "unifiprotect_disk_unhealthy",
    "unifiprotect_recording_disabled",
];

/// Une cible du paquet existe déjà à cette adresse (unicité type + adresse) :
/// l'ancienne reste telle quelle, et son erreur dit quoi faire (comme le faisait
/// `UPDATE OR IGNORE`, propre à SQLite).
const MOVE_KIND: &str = "UPDATE targets SET kind = ?1, last_error = ?2 WHERE kind = ?3
     AND NOT EXISTS (SELECT 1 FROM targets AS other
                     WHERE other.kind = ?1 AND other.address = targets.address)";

/// Fait passer les cibles des types devenus paquets communautaires au type du
/// paquet (`meraki` → `pack.meraki`) et retire les règles livrées de ces types.
///
/// L'identifiant chiffré, les étiquettes (donc les réglages) et l'historique de
/// la cible ne bougent pas : seul son type change. Tant que le paquet n'est pas
/// installé, la cible reste visible et son erreur dit lequel installer
/// ([`dumbmonit_collectors::pack_to_install`]). Idempotente : sert au démarrage
/// et après la restauration d'une sauvegarde plus ancienne. Rend le nombre de
/// cibles converties.
pub async fn convert_moved_kinds(pool: &Db) -> Result<u64> {
    let mut tx = pool.begin().await?;
    let mut converted = 0;
    for kind in dumbmonit_collectors::MOVED_TO_PACKS.iter().copied() {
        let pack_kind = format!("{KIND_PREFIX}{kind}");
        let result = db::query(MOVE_KIND)
            .bind(&pack_kind)
            .bind(dumbmonit_collectors::pack_to_install(&pack_kind))
            .bind(kind)
            .execute(&mut *tx)
            .await
            .with_context(|| format!("conversion des cibles « {kind} »"))?;
        converted += result.rows_affected();
    }
    // Le paquet Meraki n'a plus de filtre de réseaux : l'étiquette deviendrait
    // une étiquette de série sans effet. Retirée en Rust, pareil sur les deux moteurs.
    let meraki: Vec<(i64, String)> =
        db::query_as("SELECT id, tags FROM targets WHERE kind = 'pack.meraki'")
            .fetch_all(&mut *tx)
            .await
            .context("réglages des cibles Meraki")?;
    for (id, tags) in meraki {
        let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&tags) else {
            continue;
        };
        if map.remove("networks").is_some_and(|value| !value.is_null()) {
            db::query("UPDATE targets SET tags = ? WHERE id = ?")
                .bind(serde_json::Value::Object(map).to_string())
                .bind(id)
                .execute(&mut *tx)
                .await
                .context("réglages des cibles Meraki")?;
        }
    }
    for uid in MOVED_RULES.iter().copied() {
        for sql in [
            "DELETE FROM alert_rules WHERE uid = ? AND builtin = 1",
            "DELETE FROM rule_overrides WHERE rule_uid = ?",
            "DELETE FROM alert_state WHERE rule_uid = ?",
        ] {
            db::query(sql)
                .bind(uid)
                .execute(&mut *tx)
                .await
                .with_context(|| format!("retrait de la règle « {uid} »"))?;
        }
    }
    tx.commit().await?;
    if converted > 0 {
        info!(converted, "devices moved to their community pack type");
    }
    Ok(converted)
}

/// Seuils réglés sur l'équipement : une règle de paquet dont le seuil vient
/// d'une option (`threshold: "{{option.x}}"`) prend, pour chaque équipement, la
/// valeur de cette option. Écrit comme une surcharge de seuil ; l'option de
/// l'équipement a le dernier mot, une option vidée rend le seuil de la règle.
pub async fn apply_thresholds(pool: &Db, target: &Target) {
    let Some(id) = dumbmonit_pack::id_from_kind(&target.kind) else { return };
    let Ok(Some(row)) = get(pool, id).await else { return };
    let Ok(pack) = Pack::parse(&row.yaml) else { return };
    for rule in pack.rules() {
        let Some(option) = &rule.threshold_option else { continue };
        let value = target.tags.get(option).and_then(|raw| raw.trim().parse::<f64>().ok());
        if let Err(error) = write_threshold(pool, &rule.uid, target.id, value).await {
            warn!(rule = %rule.uid, target_id = target.id, %error, "seuil de paquet non enregistré");
        }
    }
}

async fn write_threshold(
    pool: &Db,
    rule_uid: &str,
    target_id: i64,
    threshold: Option<f64>,
) -> Result<()> {
    match threshold {
        Some(value) => {
            db::query(
                "INSERT INTO rule_overrides (rule_uid, target_id, threshold) VALUES (?, ?, ?)
                 ON CONFLICT(rule_uid, target_id) DO UPDATE SET threshold = excluded.threshold,
                     updated_at = ?",
            )
            .bind(rule_uid)
            .bind(target_id)
            .bind(value)
            .bind(crate::db::now())
            .execute(pool)
            .await?;
        }
        None => {
            db::query(
                "UPDATE rule_overrides SET threshold = NULL, updated_at = ?
                 WHERE rule_uid = ? AND target_id = ?",
            )
            .bind(crate::db::now())
            .bind(rule_uid)
            .bind(target_id)
            .execute(pool)
            .await?;
            db::query(
                "DELETE FROM rule_overrides WHERE rule_uid = ? AND target_id = ?
                     AND threshold IS NULL AND clear_threshold IS NULL AND enabled IS NULL",
            )
            .bind(rule_uid)
            .bind(target_id)
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}
