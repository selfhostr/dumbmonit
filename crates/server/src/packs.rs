//! Intégrations livrées sous forme de paquet (Meraki, PAN-OS, SonicWall, UniFi
//! Protect, node_exporter, prise Shelly, Speedtest Tracker).
//!
//! Le format, la vérification et la collecte vivent dans `dumbmonit-pack`, qui
//! enregistre aussi leurs collecteurs (`dumbmonit_pack::builtin`). Ici, ce qui
//! tient au serveur : leurs règles d'alerte, livrées comme les autres, et les
//! seuils réglés par équipement.

use std::time::Duration;

use anyhow::{Context, Result};
use dumbmonit_pack::PackRule;
use dumbmonit_proto::Target;
use tracing::warn;

use crate::alerting::model::{AnomalyParams, Operator, Rule, RuleKind, Severity, TargetSelector};
use crate::db::{self, Db};

/// Rappel d'une alerte tant qu'elle dure : celui des autres règles livrées.
const REPEAT: Duration = Duration::from_secs(6 * 3600);

/// Les règles des intégrations déclarées en YAML, au format des règles livrées
/// (`uid` `<préfixe><nom>`, `meraki_device_offline`) : insérées au démarrage,
/// remises à zéro et mises à jour comme elles.
pub fn builtin_rules() -> Vec<Rule> {
    dumbmonit_pack::builtin::packs().iter().flat_map(|pack| pack.rules()).map(rule).collect()
}

fn rule(spec: &PackRule) -> Rule {
    Rule {
        // `id = 0` : la règle n'est pas encore en base, l'insertion l'attribuera.
        id: 0,
        uid: spec.uid.clone(),
        name: spec.title.clone(),
        description: spec.description.clone(),
        kind: RuleKind::Threshold,
        query: spec.expr.clone(),
        operator: Operator::parse(&spec.op),
        threshold: spec.threshold,
        clear_threshold: None,
        for_duration: Duration::from_secs(spec.for_secs),
        severity: Severity::parse(&spec.severity),
        selector: TargetSelector::All,
        channels: Vec::new(),
        params: AnomalyParams::default(),
        unit: spec.unit.clone(),
        repeat_interval: Some(REPEAT),
        escalate_after: None,
        enabled: true,
        builtin: true,
    }
}

/// Ce que faisait la migration 0640 : une cible encore au type d'un ancien
/// paquet à installer (`pack.shelly-plug`) prend le type livré (`shelly_plug`),
/// sauf si une cible de ce type existe déjà à la même adresse (unicité type +
/// adresse). L'erreur qui demandait d'installer le paquet est effacée.
const RENAME_KIND: &str = "UPDATE targets SET kind = ?1, last_error = NULL WHERE kind = ?2
     AND NOT EXISTS (SELECT 1 FROM targets AS other
                     WHERE other.kind = ?1 AND other.address = targets.address)";

/// Fait reprendre leur type livré aux cibles d'une sauvegarde du temps des
/// paquets à installer (`pack.<id>`). Idempotente ; rend le nombre de cibles
/// renommées.
pub async fn rename_legacy_kinds(pool: &Db) -> Result<u64> {
    let mut renamed = 0;
    for pack in dumbmonit_pack::builtin::packs() {
        let legacy = format!("pack.{}", pack.id());
        renamed += db::query(RENAME_KIND)
            .bind(pack.kind())
            .bind(&legacy)
            .execute(pool)
            .await
            .with_context(|| format!("renommage des cibles « {legacy} »"))?
            .rows_affected();
    }
    Ok(renamed)
}

/// Seuils réglés sur l'équipement : une règle dont le seuil vient d'une option
/// (`threshold: "{{option.x}}"`) prend, pour chaque équipement, la valeur de
/// cette option. Écrit comme une surcharge de seuil ; l'option de l'équipement
/// a le dernier mot, une option vidée rend le seuil de la règle.
pub async fn apply_thresholds(pool: &Db, target: &Target) {
    let Some(pack) = dumbmonit_pack::builtin::for_kind(&target.kind) else { return };
    for rule in pack.rules() {
        let Some(option) = &rule.threshold_option else { continue };
        let value = target.tags.get(option).and_then(|raw| raw.trim().parse::<f64>().ok());
        if let Err(error) = write_threshold(pool, &rule.uid, target.id, value).await {
            warn!(rule = %rule.uid, target_id = target.id, %error, "seuil non enregistré");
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
