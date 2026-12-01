//! Accès aux règles, à l'état des alertes, aux silences, aux canaux et aux
//! baselines. Jalons 4 et 5.
//!
//! Comme le reste de la couche base, on utilise l'API d'exécution de sqlx et non les
//! macros `query!` : la version 0.9 refuse toute requête construite dynamiquement,
//! et surtout les macros exigeraient une base de référence à la compilation, ce qui
//! compliquerait la construction du conteneur pour zéro bénéfice ici.

use std::collections::HashMap;

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use crate::alerting::baseline::{Bucket, SeriesBaseline};
use crate::alerting::cycle::{
    BaselineStore, DISABLED_RULE_REASON, FORGOTTEN_TARGET_REASON, HistoryEntry, StoredAlert,
};
use crate::alerting::group::AlertOutcome;
use crate::alerting::machine::{AlertState, Phase};
use crate::alerting::model::{
    Operator, Rule, RuleKind, Severity, TargetId, TargetNode, TargetSelector,
};
use crate::alerting::rules;
use crate::alerting::silence::{Schedule, Silence, recovered};
use crate::crypto::Cipher;
use crate::db::{self, Db};
use crate::notify::{ChannelConfig, DeliveryReport};

/// Horodatage textuel, à la milliseconde.
///
/// La précision compte : la purge des empreintes obsolètes compare `last_eval_at` à
/// l'instant du cycle, et deux cycles peuvent se suivre dans la même seconde.
fn to_sql(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn from_sql(raw: Option<String>) -> Option<DateTime<Utc>> {
    raw.and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
        .map(|value| value.with_timezone(&Utc))
}

fn json_or_default<T: serde::de::DeserializeOwned + Default>(raw: &str) -> T {
    serde_json::from_str(raw).unwrap_or_default()
}

// --------------------------------------------------------------------------
// Règles
// --------------------------------------------------------------------------

/// Insère les règles livrées absentes de la base.
///
/// `ON CONFLICT DO NOTHING` sur `uid` : une règle que l'utilisateur a modifiée, désactivée
/// ou réglée à un autre seuil n'est jamais réécrite. Seule une règle qu'il a
/// supprimée réapparaît — compromis assumé, il peut la désactiver pour de bon.
///
/// Une seule transaction : sur PostgreSQL, une validation par règle coûterait une
/// écriture synchrone du journal chacune, au démarrage.
pub async fn seed_builtin_rules(pool: &Db) -> Result<usize> {
    let mut inserted = 0;
    let mut tx = pool.begin().await.context("ouverture de la transaction")?;
    for rule in rules::builtin_rules() {
        let result = db::query(
            "INSERT INTO alert_rules
                 (uid, name, description, kind, query, operator, threshold, clear_threshold,
                  for_secs, severity, selector, channels, params, unit, repeat_secs,
                  escalate_after_secs, enabled, builtin)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1)
             ON CONFLICT DO NOTHING",
        )
        .bind(&rule.uid)
        .bind(&rule.name)
        .bind(&rule.description)
        .bind(rule.kind.as_str())
        .bind(&rule.query)
        .bind(rule.operator.as_str())
        .bind(rule.threshold)
        .bind(rule.clear_threshold)
        .bind(rule.for_duration.as_secs() as i64)
        .bind(rule.severity.as_str())
        .bind(serde_json::to_string(&rule.selector)?)
        .bind(serde_json::to_string(&rule.channels)?)
        .bind(serde_json::to_string(&rule.params)?)
        .bind(&rule.unit)
        .bind(rule.repeat_interval.map(|d| d.as_secs() as i64))
        .bind(rule.escalate_after.map(|d| d.as_secs() as i64))
        .bind(rule.enabled)
        .execute(&mut *tx)
        .await
        .with_context(|| format!("insertion de la règle livrée « {} »", rule.uid))?;
        inserted += result.rows_affected() as usize;

        // Le libellé d'une règle livrée est du texte produit, pas un réglage : il suit
        // les versions (traduction, reformulation) sans toucher aux seuils, canaux ou
        // à l'activation, qui restent la propriété de l'utilisateur.
        // La requête d'une règle livrée est aussi du code produit : une correction
        // (par exemple `== bool 0`) doit atteindre les bases existantes.
        db::query(
            "UPDATE alert_rules SET name = ?, description = ?, unit = ?, query = ?
             WHERE uid = ? AND builtin = 1",
        )
        .bind(&rule.name)
        .bind(&rule.description)
        .bind(&rule.unit)
        .bind(&rule.query)
        .bind(&rule.uid)
        .execute(&mut *tx)
        .await
        .with_context(|| format!("mise à jour du libellé de la règle livrée « {} »", rule.uid))?;
    }
    tx.commit().await.context("validation des règles livrées")?;
    Ok(inserted)
}

fn rule_from_row(row: &db::Row) -> Result<Rule> {
    let for_secs: i64 = row.try_get("for_secs")?;
    let repeat: Option<i64> = row.try_get("repeat_secs")?;
    let escalate: Option<i64> = row.try_get("escalate_after_secs")?;
    let selector: String = row.try_get("selector")?;
    let channels: String = row.try_get("channels")?;
    let params: String = row.try_get("params")?;
    let kind: String = row.try_get("kind")?;
    let operator: String = row.try_get("operator")?;
    let severity: String = row.try_get("severity")?;

    Ok(Rule {
        id: row.try_get("id")?,
        uid: row.try_get("uid")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        kind: RuleKind::parse(&kind),
        query: row.try_get("query")?,
        operator: Operator::parse(&operator),
        threshold: row.try_get("threshold")?,
        clear_threshold: row.try_get("clear_threshold")?,
        for_duration: std::time::Duration::from_secs(for_secs.max(0) as u64),
        severity: Severity::parse(&severity),
        // Une règle dont le JSON serait corrompu retombe sur le sélecteur le plus
        // large plutôt que de faire échouer tout le chargement : mieux vaut une règle
        // trop bavarde qu'un moteur d'alerting qui refuse de démarrer.
        selector: json_or_default::<TargetSelector>(&selector),
        channels: json_or_default::<Vec<i64>>(&channels),
        params: serde_json::from_str(&params).unwrap_or_default(),
        unit: row.try_get("unit")?,
        repeat_interval: repeat
            .filter(|secs| *secs > 0)
            .map(|secs| std::time::Duration::from_secs(secs as u64)),
        escalate_after: escalate
            .filter(|secs| *secs > 0)
            .map(|secs| std::time::Duration::from_secs(secs as u64)),
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        builtin: row.try_get::<i64, _>("builtin")? != 0,
    })
}

pub async fn list_rules(pool: &Db) -> Result<Vec<Rule>> {
    let rows = db::query(
        "SELECT id, uid, name, description, kind, query, operator, threshold, clear_threshold,
                for_secs, severity, selector, channels, params, unit, repeat_secs,
                escalate_after_secs, enabled, builtin
         FROM alert_rules ORDER BY builtin DESC, name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des règles d'alerte")?;
    rows.iter().map(rule_from_row).collect()
}

pub async fn list_enabled_rules(pool: &Db) -> Result<Vec<Rule>> {
    let rows = db::query(
        "SELECT id, uid, name, description, kind, query, operator, threshold, clear_threshold,
                for_secs, severity, selector, channels, params, unit, repeat_secs,
                escalate_after_secs, enabled, builtin
         FROM alert_rules WHERE enabled = 1 ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des règles actives")?;
    rows.iter().map(rule_from_row).collect()
}

/// Dernier passage en alerte de chaque règle, d'après l'historique (RFC 3339).
pub async fn last_fired_by_rule(pool: &Db) -> Result<std::collections::HashMap<String, String>> {
    let rows = db::query(
        "SELECT rule_uid, MAX(at) AS last FROM alert_history
         WHERE to_phase = 'firing' GROUP BY rule_uid",
    )
    .fetch_all(pool)
    .await
    .context("lecture du dernier déclenchement des règles")?;
    rows.iter()
        .map(|row| Ok((row.try_get("rule_uid")?, row.try_get("last")?)))
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

/// Crée ou remplace une règle, désignée par son `uid`.
pub async fn upsert_rule(pool: &Db, rule: &Rule) -> Result<i64> {
    let now = crate::db::now();
    let row = db::query(
        "INSERT INTO alert_rules
             (uid, name, description, kind, query, operator, threshold, clear_threshold,
              for_secs, severity, selector, channels, params, unit, repeat_secs,
              escalate_after_secs, enabled, builtin, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(uid) DO UPDATE SET
             name = excluded.name, description = excluded.description, kind = excluded.kind,
             query = excluded.query, operator = excluded.operator,
             threshold = excluded.threshold, clear_threshold = excluded.clear_threshold,
             for_secs = excluded.for_secs,
             severity = excluded.severity, selector = excluded.selector,
             channels = excluded.channels, params = excluded.params, unit = excluded.unit,
             repeat_secs = excluded.repeat_secs,
             escalate_after_secs = excluded.escalate_after_secs,
             enabled = excluded.enabled, updated_at = ?
         RETURNING id",
    )
    .bind(&rule.uid)
    .bind(&rule.name)
    .bind(&rule.description)
    .bind(rule.kind.as_str())
    .bind(&rule.query)
    .bind(rule.operator.as_str())
    .bind(rule.threshold)
    .bind(rule.clear_threshold)
    .bind(rule.for_duration.as_secs() as i64)
    .bind(rule.severity.as_str())
    .bind(serde_json::to_string(&rule.selector)?)
    .bind(serde_json::to_string(&rule.channels)?)
    .bind(serde_json::to_string(&rule.params)?)
    .bind(&rule.unit)
    .bind(rule.repeat_interval.map(|d| d.as_secs() as i64))
    .bind(rule.escalate_after.map(|d| d.as_secs() as i64))
    .bind(i64::from(rule.enabled))
    .bind(i64::from(rule.builtin))
    .bind(&now)
    .bind(&now)
    .fetch_one(pool)
    .await
    .context("enregistrement de la règle")?;
    Ok(row.try_get("id")?)
}

/// Clé de `alert_rules.params` où la règle garde la condition guidée qui l'a
/// produite (voir [`crate::alerting::guided`]). Le moteur ne la lit jamais : la
/// requête, l'opérateur et le seuil de la règle sont déjà ceux de la condition,
/// et c'est l'éditeur qui rouvre la règle en mode guidé. Elle voyage avec les
/// réglages dans la sauvegarde.
pub const CONDITION_KEY: &str = "condition";

/// Pose (ou retire, avec `None`) la condition guidée d'une règle.
pub async fn set_rule_condition(pool: &Db, id: i64, condition: Option<&Value>) -> Result<()> {
    let raw: Option<String> = db::query_scalar("SELECT params FROM alert_rules WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .context("lecture des réglages de la règle")?;
    let Some(raw) = raw else { return Ok(()) };
    let mut params: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    if !params.is_object() {
        params = Value::Object(serde_json::Map::new());
    }
    let Some(map) = params.as_object_mut() else { return Ok(()) };
    let changed = match condition {
        Some(value) => map.insert(CONDITION_KEY.to_string(), value.clone()).as_ref() != Some(value),
        None => map.remove(CONDITION_KEY).is_some(),
    };
    if changed {
        db::query("UPDATE alert_rules SET params = ? WHERE id = ?")
            .bind(serde_json::to_string(&params)?)
            .bind(id)
            .execute(pool)
            .await
            .context("enregistrement de la condition guidée")?;
    }
    Ok(())
}

/// Conditions guidées des règles qui en ont une, par identifiant de règle.
pub async fn rule_conditions(pool: &Db) -> Result<HashMap<i64, Value>> {
    let rows = db::query("SELECT id, params FROM alert_rules")
        .fetch_all(pool)
        .await
        .context("lecture des conditions guidées")?;
    let mut out = HashMap::new();
    for row in &rows {
        let params: String = row.try_get("params")?;
        let Ok(mut params) = serde_json::from_str::<Value>(&params) else { continue };
        if let Some(condition) = params.get_mut(CONDITION_KEY).map(Value::take) {
            out.insert(row.try_get("id")?, condition);
        }
    }
    Ok(out)
}

/// Supprime une règle et tout ce qui s'y rattache, en une seule transaction.
pub async fn delete_rule(pool: &Db, id: i64) -> Result<bool> {
    let mut tx = pool.begin().await.context("ouverture de la transaction de suppression")?;
    let uid: Option<String> = db::query("SELECT uid FROM alert_rules WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .context("lecture de la règle à supprimer")?
        .map(|row| row.try_get("uid"))
        .transpose()?;

    let Some(uid) = uid else { return Ok(false) };

    db::query("DELETE FROM alert_rules WHERE id = ?").bind(id).execute(&mut *tx).await?;
    // Les états orphelins seraient purgés au cycle suivant, mais les laisser
    // traîner ferait apparaître des alertes fantômes dans l'interface entre-temps.
    forget_rule_states(&mut tx, &uid, None).await?;
    // Les surcharges par équipement n'ont pas de clé étrangère vers la règle : une
    // règle recréée sous le même nom reprend le même uid et en hériterait.
    db::query("DELETE FROM rule_overrides WHERE rule_uid = ?")
        .bind(&uid)
        .execute(&mut *tx)
        .await
        .context("suppression des surcharges de la règle")?;
    tx.commit().await.context("validation de la suppression de la règle")?;
    Ok(true)
}

/// Active ou désactive une règle.
///
/// Désactivée, la règle n'est plus évaluée : ses alertes resteraient figées dans
/// l'interface, ou disparaîtraient à la purge sans laisser de trace. Elles sont
/// donc soldées sur-le-champ, sans notification — l'utilisateur vient de dire
/// que la règle ne compte plus —, les actives laissant une transition dans
/// l'historique, comme pour une cible oubliée.
pub async fn set_rule_enabled(pool: &Db, id: i64, enabled: bool) -> Result<bool> {
    let mut tx = pool.begin().await.context("ouverture de la transaction d'activation")?;
    let uid: Option<String> = db::query(
        "UPDATE alert_rules SET enabled = ?, updated_at = ? WHERE id = ?
         RETURNING uid",
    )
    .bind(i64::from(enabled))
    .bind(crate::db::now())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .context("activation de la règle")?
    .map(|row| row.try_get("uid"))
    .transpose()?;

    let Some(uid) = uid else { return Ok(false) };
    if !enabled {
        forget_rule_states(&mut tx, &uid, Some((DISABLED_RULE_REASON, Utc::now()))).await?;
    }
    tx.commit().await.context("validation de l'activation")?;
    Ok(true)
}

/// Efface les alertes d'une règle et les notifications qui les attendaient.
/// Avec `history`, les alertes actives laissent d'abord une résolution muette
/// dans l'historique.
pub(crate) async fn forget_rule_states(
    tx: &mut db::Tx,
    uid: &str,
    history: Option<(&str, DateTime<Utc>)>,
) -> Result<()> {
    if let Some((reason, now)) = history {
        db::query(
            "INSERT INTO alert_history
                 (fingerprint, rule_uid, target_id, from_phase, to_phase, severity, value,
                  notified, reason, at)
             SELECT fingerprint, rule_uid, target_id, phase, 'resolved', severity, value,
                    0, ?, ?
             FROM alert_state
             WHERE rule_uid = ? AND phase IN ('pending', 'firing')",
        )
        .bind(reason)
        .bind(to_sql(now))
        .bind(uid)
        .execute(&mut **tx)
        .await
        .context("journalisation des alertes de la règle")?;
    }
    db::query(
        "DELETE FROM notify_queue
         WHERE fingerprint IN (SELECT fingerprint FROM alert_state WHERE rule_uid = ?)",
    )
    .bind(uid)
    .execute(&mut **tx)
    .await
    .context("retrait des notifications en attente de la règle")?;
    db::query("DELETE FROM alert_state WHERE rule_uid = ?")
        .bind(uid)
        .execute(&mut **tx)
        .await
        .context("effacement des alertes de la règle")?;
    Ok(())
}

// --------------------------------------------------------------------------
// Topologie des cibles
// --------------------------------------------------------------------------

/// Charge la vue des cibles utile à l'alerting.
///
/// Les cibles désactivées sont incluses : elles peuvent être le parent d'une cible
/// active, et les retirer casserait la chaîne de suppression.
pub async fn list_target_nodes(pool: &Db) -> Result<Vec<TargetNode>> {
    // Un moniteur confié à un groupe de relais dépend du relais que le groupe
    // lui a choisi : quand tout le groupe tombe, chacun reste rattaché au sien
    // et passe en `suppressed` derrière lui.
    let rows = db::query(concat!(
        "SELECT t.id, t.name, t.address, t.kind, t.parent_id,
                COALESCE(t.via_agent, gr.agent_id) AS via_agent, t.interval_secs, t.tags,
                t.enabled, t.last_error
         FROM targets t
         LEFT JOIN (",
        crate::db::relay_groups::relay_group_routes!(),
        ") gr ON gr.target_id = t.id"
    ))
    .fetch_all(pool)
    .await
    .context("lecture de la topologie des cibles")?;

    rows.iter()
        .map(|row| {
            let tags: String = row.try_get("tags")?;
            let enabled = row.try_get::<i64, _>("enabled")? != 0;
            let last_error: Option<String> = row.try_get("last_error")?;
            Ok(TargetNode {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                address: row.try_get("address")?,
                kind: row.try_get("kind")?,
                parent_id: row.try_get("parent_id")?,
                via_agent: row.try_get("via_agent")?,
                interval_secs: u64::try_from(row.try_get::<i64, _>("interval_secs")?).unwrap_or(0),
                tags: json_or_default(&tags),
                enabled,
                // Une cible en pause garde son dernier verdict, qui ne dit plus
                // rien du présent : elle ne peut pas étouffer ses descendants.
                unreachable: enabled
                    && last_error.as_deref().is_some_and(crate::db::targets::error_means_down),
                service_down: enabled
                    && last_error
                        .as_deref()
                        .is_some_and(crate::db::targets::error_means_service_down),
            })
        })
        .collect()
}

/// Oublie sur-le-champ les alertes d'une cible supprimée ou désactivée.
///
/// Sans notification : l'utilisateur vient de dire que cet équipement ne compte
/// plus, un « résolu » ou un « en panne » à son sujet serait du bruit. Les
/// alertes actives laissent tout de même une transition dans l'historique, pour
/// que la chronologie de l'équipement reste lisible, et les lignes retenues dans
/// la file de notification sont retirées avant de partir. Renvoie le nombre
/// d'alertes effacées.
pub async fn forget_target(pool: &Db, target_id: TargetId, now: DateTime<Utc>) -> Result<u64> {
    let mut tx = pool.begin().await.context("ouverture de la transaction d'oubli")?;
    db::query(
        "INSERT INTO alert_history
             (fingerprint, rule_uid, target_id, from_phase, to_phase, severity, value,
              notified, reason, at)
         SELECT fingerprint, rule_uid, target_id, phase, 'resolved', severity, value,
                0, ?, ?
         FROM alert_state
         WHERE target_id = ? AND phase IN ('pending', 'firing')",
    )
    .bind(FORGOTTEN_TARGET_REASON)
    .bind(to_sql(now))
    .bind(target_id)
    .execute(&mut *tx)
    .await
    .context("journalisation des alertes oubliées")?;
    let removed = db::query("DELETE FROM alert_state WHERE target_id = ?")
        .bind(target_id)
        .execute(&mut *tx)
        .await
        .context("effacement des alertes de la cible")?
        .rows_affected();
    db::query("DELETE FROM notify_queue WHERE target_id = ?")
        .bind(target_id)
        .execute(&mut *tx)
        .await
        .context("retrait des notifications en attente de la cible")?;
    tx.commit().await.context("validation de l'oubli")?;
    Ok(removed)
}

// --------------------------------------------------------------------------
// État des alertes
// --------------------------------------------------------------------------

pub async fn load_states(pool: &Db) -> Result<Vec<StoredAlert>> {
    let rows = db::query(
        "SELECT fingerprint, rule_uid, target_id, series_key, labels, phase, suppressed,
                suppressed_by, silenced, learning, value, score, condition_since,
                firing_since, last_eval_at, last_notified_at, notify_count, resolved_at,
                unacked_relayed_at, acked_until, acked_by, ack_note, dismissed_at,
                dismissed_by, correlated_to, correlation_id
                dismissed_by, severity_override, severity_set_by, closed_at, closed_by
         FROM alert_state",
    )
    .fetch_all(pool)
    .await
    .context("lecture de l'état des alertes")?;

    rows.iter()
        .map(|row| {
            let labels: String = row.try_get("labels")?;
            let phase: String = row.try_get("phase")?;
            Ok(StoredAlert {
                fingerprint: row.try_get("fingerprint")?,
                rule_uid: row.try_get("rule_uid")?,
                target_id: row.try_get("target_id")?,
                series_key: row.try_get("series_key")?,
                labels: json_or_default(&labels),
                state: AlertState {
                    phase: Phase::parse(&phase),
                    condition_since: from_sql(row.try_get("condition_since")?),
                    firing_since: from_sql(row.try_get("firing_since")?),
                    resolved_at: from_sql(row.try_get("resolved_at")?),
                    last_eval_at: from_sql(row.try_get("last_eval_at")?),
                    last_notified_at: from_sql(row.try_get("last_notified_at")?),
                    notify_count: row.try_get::<i64, _>("notify_count")?.max(0) as u32,
                    unacked_relayed_at: from_sql(row.try_get("unacked_relayed_at")?),
                    suppressed: row.try_get::<i64, _>("suppressed")? != 0,
                    suppressed_by: row.try_get("suppressed_by")?,
                    correlated_to: row.try_get("correlated_to")?,
                    correlation_id: row.try_get("correlation_id")?,
                    silenced: row.try_get::<i64, _>("silenced")? != 0,
                    learning: row.try_get::<i64, _>("learning")? != 0,
                    value: row.try_get("value")?,
                    score: row.try_get("score")?,
                    acked_until: from_sql(row.try_get("acked_until")?),
                    acked_by: row.try_get("acked_by")?,
                    ack_note: row.try_get("ack_note")?,
                    dismissed_at: from_sql(row.try_get("dismissed_at")?),
                    dismissed_by: row.try_get("dismissed_by")?,
                    severity_override: severity_from_sql(row.try_get("severity_override")?),
                    severity_set_by: row.try_get("severity_set_by")?,
                    closed_at: from_sql(row.try_get("closed_at")?),
                    closed_by: row.try_get("closed_by")?,
                },
            })
        })
        .collect()
}

/// Écrit l'état issu d'un cycle. Une seule transaction : un cycle interrompu ne
/// laisse jamais la moitié des alertes dans l'état d'avant et l'autre dans celui
/// d'après.
///
/// L'acquittement et l'écartement sont les seules données de la ligne que le
/// cycle ne réécrit pas : ils sont posés par l'API, entre deux cycles, et un
/// cycle parti avant le clic les écraserait avec l'état d'avant. Sur une ligne existante, le cycle ne fait
/// que l'effacer — quand l'alerte n'est plus active, ou quand l'échéance est
/// passée — ; une ligne neuve reprend ce qu'il porte en mémoire (le cas d'une
/// alerte reprise sous une nouvelle empreinte).
///
/// La sévérité manuelle suit la même règle. La fermeture forcée, elle, dure
/// tant que la condition tient (`condition_since` daté) ; et si l'API l'a posée
/// pendant que ce cycle tournait (la ligne est fermée, le cycle ne le sait
/// pas), la phase, la résolution et la date de notification posées par l'API
/// sont gardées : le cycle suivant reprend la fermeture d'où elle est.
pub async fn save_states(pool: &Db, alerts: &[AlertOutcome]) -> Result<()> {
    if alerts.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await.context("ouverture de la transaction d'état")?;

    for alert in alerts {
        db::query(
            "INSERT INTO alert_state
                 (fingerprint, rule_uid, target_id, series_key, labels, phase, suppressed,
                  suppressed_by, silenced, learning, severity, value, score, condition_since,
                  firing_since, last_eval_at, last_notified_at, notify_count, resolved_at,
                  unacked_relayed_at, acked_until, acked_by, ack_note, dismissed_at,
                  dismissed_by, correlated_to, correlation_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                     ?)
                  dismissed_by, severity_override, severity_set_by, closed_at, closed_by)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                     ?, ?, ?, ?)
             ON CONFLICT(fingerprint) DO UPDATE SET
                 rule_uid = excluded.rule_uid, target_id = excluded.target_id,
                 series_key = excluded.series_key, labels = excluded.labels,
                 phase = CASE WHEN alert_state.closed_at IS NOT NULL
                               AND excluded.closed_at IS NULL
                               AND excluded.condition_since IS NOT NULL
                              THEN alert_state.phase ELSE excluded.phase END,
                 suppressed = excluded.suppressed,
                 suppressed_by = excluded.suppressed_by, silenced = excluded.silenced,
                 learning = excluded.learning, severity = excluded.severity,
                 value = excluded.value, score = excluded.score,
                 condition_since = excluded.condition_since,
                 firing_since = excluded.firing_since, last_eval_at = excluded.last_eval_at,
                 last_notified_at = CASE WHEN alert_state.closed_at IS NOT NULL
                                          AND excluded.closed_at IS NULL
                                          AND excluded.condition_since IS NOT NULL
                                         THEN alert_state.last_notified_at
                                         ELSE excluded.last_notified_at END,
                 notify_count = excluded.notify_count,
                 resolved_at = CASE WHEN alert_state.closed_at IS NOT NULL
                                     AND excluded.closed_at IS NULL
                                     AND excluded.condition_since IS NOT NULL
                                    THEN alert_state.resolved_at ELSE excluded.resolved_at END,
                 unacked_relayed_at = excluded.unacked_relayed_at,
                 correlated_to = excluded.correlated_to,
                 correlation_id = excluded.correlation_id,
                 acked_until = CASE WHEN excluded.phase IN ('pending', 'firing')
                                     AND alert_state.acked_until > excluded.last_eval_at
                                    THEN alert_state.acked_until END,
                 acked_by = CASE WHEN excluded.phase IN ('pending', 'firing')
                                  AND alert_state.acked_until > excluded.last_eval_at
                                 THEN alert_state.acked_by END,
                 ack_note = CASE WHEN excluded.phase IN ('pending', 'firing')
                                  AND alert_state.acked_until > excluded.last_eval_at
                                 THEN alert_state.ack_note END,
                 dismissed_at = CASE WHEN excluded.phase IN ('pending', 'firing')
                                     THEN alert_state.dismissed_at END,
                 dismissed_by = CASE WHEN excluded.phase IN ('pending', 'firing')
                                     THEN alert_state.dismissed_by END,
                 severity_override = CASE WHEN excluded.phase IN ('pending', 'firing')
                                          THEN alert_state.severity_override END,
                 severity_set_by = CASE WHEN excluded.phase IN ('pending', 'firing')
                                        THEN alert_state.severity_set_by END,
                 closed_at = CASE WHEN excluded.condition_since IS NOT NULL
                                  THEN COALESCE(alert_state.closed_at, excluded.closed_at) END,
                 closed_by = CASE WHEN excluded.condition_since IS NOT NULL
                                  THEN COALESCE(alert_state.closed_by, excluded.closed_by) END",
        )
        .bind(&alert.fingerprint)
        .bind(&alert.rule_uid)
        .bind(alert.target_id)
        .bind(&alert.series_key)
        .bind(serde_json::to_string(&alert.labels)?)
        .bind(alert.state.phase.as_str())
        .bind(i64::from(alert.state.suppressed))
        .bind(alert.state.suppressed_by)
        .bind(i64::from(alert.state.silenced))
        .bind(i64::from(alert.state.learning))
        .bind(alert.severity.as_str())
        .bind(alert.value)
        .bind(alert.score)
        .bind(alert.state.condition_since.map(to_sql))
        .bind(alert.state.firing_since.map(to_sql))
        .bind(alert.state.last_eval_at.map(to_sql))
        .bind(alert.state.last_notified_at.map(to_sql))
        .bind(i64::from(alert.state.notify_count))
        .bind(alert.state.resolved_at.map(to_sql))
        .bind(alert.state.unacked_relayed_at.map(to_sql))
        .bind(alert.state.acked_until.map(to_sql))
        .bind(&alert.state.acked_by)
        .bind(&alert.state.ack_note)
        .bind(alert.state.dismissed_at.map(to_sql))
        .bind(&alert.state.dismissed_by)
        .bind(&alert.state.correlated_to)
        .bind(alert.state.correlation_id)
        .bind(alert.state.severity_override.map(|severity| severity.as_str()))
        .bind(&alert.state.severity_set_by)
        .bind(alert.state.closed_at.map(to_sql))
        .bind(&alert.state.closed_by)
        .execute(&mut *tx)
        .await
        .context("écriture de l'état d'une alerte")?;
    }

    // Le cycle a lu cibles et règles avant de calculer : si l'utilisateur a
    // supprimé ou désactivé l'une d'elles entre-temps, l'écriture ci-dessus vient
    // de recréer des lignes que `forget_target` ou `set_rule_enabled` avaient
    // effacées — et le cycle suivant les « résoudrait » à grand bruit. La
    // transaction tient maintenant le verrou d'écriture et voit donc l'état le
    // plus récent : on retire ce qui n'a plus de cible ni de règle active.
    db::query(
        "DELETE FROM alert_state
         WHERE (target_id IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM targets t
                                WHERE t.id = alert_state.target_id AND t.enabled = 1))
            OR NOT EXISTS (SELECT 1 FROM alert_rules r
                           WHERE r.uid = alert_state.rule_uid AND r.enabled = 1)",
    )
    .execute(&mut *tx)
    .await
    .context("retrait des alertes d'une cible ou d'une règle retirée")?;

    tx.commit().await.context("validation de la transaction d'état")
}

/// Rafraîchit l'horodatage d'évaluation des empreintes gelées.
///
/// Sans cela, une panne prolongée de VictoriaMetrics ferait passer ces empreintes
/// pour obsolètes et la purge les effacerait — perdant au passage l'ancienneté des
/// alertes en cours.
pub async fn touch_states(pool: &Db, fingerprints: &[String], now: DateTime<Utc>) -> Result<()> {
    if fingerprints.is_empty() {
        return Ok(());
    }
    let stamp = to_sql(now);
    let mut tx = pool.begin().await?;
    for fingerprint in fingerprints {
        db::query("UPDATE alert_state SET last_eval_at = ? WHERE fingerprint = ?")
            .bind(&stamp)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await.context("rafraîchissement des empreintes gelées")
}

/// Consigne l'envoi d'une notification pour une empreinte.
pub async fn mark_notified(pool: &Db, fingerprints: &[String], now: DateTime<Utc>) -> Result<()> {
    if fingerprints.is_empty() {
        return Ok(());
    }
    let stamp = to_sql(now);
    let mut tx = pool.begin().await?;
    for fingerprint in fingerprints {
        db::query(
            "UPDATE alert_state
             SET last_notified_at = ?, notify_count = notify_count + 1
             WHERE fingerprint = ?",
        )
        .bind(&stamp)
        .bind(fingerprint)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await.context("enregistrement des notifications envoyées")
}

/// Consigne le relais vers le canal d'escalade pour des empreintes : c'est ce
/// qui garantit qu'il ne part qu'une fois par épisode.
pub async fn mark_unacked_relayed(
    pool: &Db,
    fingerprints: &[String],
    now: DateTime<Utc>,
) -> Result<()> {
    if fingerprints.is_empty() {
        return Ok(());
    }
    let stamp = to_sql(now);
    let mut tx = pool.begin().await?;
    for fingerprint in fingerprints {
        db::query("UPDATE alert_state SET unacked_relayed_at = ? WHERE fingerprint = ?")
            .bind(&stamp)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await.context("enregistrement des relais d'escalade")
}

/// Supprime les empreintes que le cycle n'a ni évaluées ni gelées.
pub async fn purge_states(pool: &Db, cycle_start: DateTime<Utc>) -> Result<u64> {
    let result = db::query("DELETE FROM alert_state WHERE last_eval_at < ?")
        .bind(to_sql(cycle_start))
        .execute(pool)
        .await
        .context("purge des empreintes obsolètes")?;
    Ok(result.rows_affected())
}

/// Colonnes communes à `list_active` et `get_active` : une seule définition
/// pour que les deux lectures restent en phase.
const ACTIVE_ALERT_COLUMNS: &str = "fingerprint, rule_uid, target_id, series_key, labels, phase, \
     suppressed, suppressed_by, silenced, learning, value, score, condition_since, \
     firing_since, last_eval_at, last_notified_at, notify_count, resolved_at, \
     unacked_relayed_at, acked_until, acked_by, ack_note, dismissed_at, dismissed_by, \
     correlated_to, correlation_id";
     severity_override, severity_set_by, closed_at, closed_by";

fn row_to_stored_alert(row: &db::Row) -> Result<StoredAlert> {
    let labels: String = row.try_get("labels")?;
    let phase: String = row.try_get("phase")?;
    Ok(StoredAlert {
        fingerprint: row.try_get("fingerprint")?,
        rule_uid: row.try_get("rule_uid")?,
        target_id: row.try_get("target_id")?,
        series_key: row.try_get("series_key")?,
        labels: json_or_default(&labels),
        state: AlertState {
            phase: Phase::parse(&phase),
            condition_since: from_sql(row.try_get("condition_since")?),
            firing_since: from_sql(row.try_get("firing_since")?),
            resolved_at: from_sql(row.try_get("resolved_at")?),
            last_eval_at: from_sql(row.try_get("last_eval_at")?),
            last_notified_at: from_sql(row.try_get("last_notified_at")?),
            notify_count: row.try_get::<i64, _>("notify_count")?.max(0) as u32,
            unacked_relayed_at: from_sql(row.try_get("unacked_relayed_at")?),
            suppressed: row.try_get::<i64, _>("suppressed")? != 0,
            suppressed_by: row.try_get("suppressed_by")?,
            correlated_to: row.try_get("correlated_to")?,
            correlation_id: row.try_get("correlation_id")?,
            silenced: row.try_get::<i64, _>("silenced")? != 0,
            learning: row.try_get::<i64, _>("learning")? != 0,
            value: row.try_get("value")?,
            score: row.try_get("score")?,
            acked_until: from_sql(row.try_get("acked_until")?),
            acked_by: row.try_get("acked_by")?,
            ack_note: row.try_get("ack_note")?,
            dismissed_at: from_sql(row.try_get("dismissed_at")?),
            dismissed_by: row.try_get("dismissed_by")?,
            severity_override: severity_from_sql(row.try_get("severity_override")?),
            severity_set_by: row.try_get("severity_set_by")?,
            closed_at: from_sql(row.try_get("closed_at")?),
            closed_by: row.try_get("closed_by")?,
        },
    })
}

/// Sévérité manuelle lue en base : `None` pour une colonne vide ou inconnue.
fn severity_from_sql(raw: Option<String>) -> Option<crate::alerting::model::Severity> {
    let raw = raw?;
    matches!(raw.as_str(), "info" | "warning" | "critical")
        .then(|| crate::alerting::model::Severity::parse(&raw))
}}

/// Alertes actives, pour l'API et l'interface.
pub async fn list_active(pool: &Db) -> Result<Vec<StoredAlert>> {
    // `AssertSqlSafe` : seule `ACTIVE_ALERT_COLUMNS`, une constante du module,
    // varie d'un appel à l'autre — rien qui vienne d'une entrée utilisateur.
    let rows = db::query(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTIVE_ALERT_COLUMNS}
         FROM alert_state
         WHERE phase IN ('pending', 'firing')
         ORDER BY firing_since DESC"
    )))
    .fetch_all(pool)
    .await
    .context("lecture des alertes actives")?;

    rows.iter().map(row_to_stored_alert).collect()
}

/// Acquittement à poser sur une alerte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ack {
    pub until: DateTime<Utc>,
    pub by: String,
    pub note: Option<String>,
}

/// Pose ou lève l'acquittement d'une alerte active.
///
/// `None` lève l'acquittement. Renvoie `false` si l'empreinte est inconnue ou
/// n'est plus active : acquitter une alerte résolue n'aurait pas de sens, et
/// l'interface ne la propose plus. En acquittant, les lignes de cette alerte
/// encore retenues dans la file de notification (fenêtre de regroupement,
/// heures calmes) sont retirées : l'utilisateur vient de dire qu'il sait, le
/// résumé n'a pas à le lui répéter. La mention d'une résolution survenue
/// pendant l'attente, elle, reste.
pub async fn set_ack(pool: &Db, fingerprint: &str, ack: Option<&Ack>) -> Result<bool> {
    let mut tx = pool.begin().await.context("ouverture de la transaction d'acquittement")?;
    let updated = db::query(
        "UPDATE alert_state SET acked_until = ?, acked_by = ?, ack_note = ?
         WHERE fingerprint = ? AND phase IN ('pending', 'firing')",
    )
    .bind(ack.map(|ack| to_sql(ack.until)))
    .bind(ack.map(|ack| ack.by.as_str()))
    .bind(ack.and_then(|ack| ack.note.as_deref()))
    .bind(fingerprint)
    .execute(&mut *tx)
    .await
    .context("acquittement de l'alerte")?
    .rows_affected();
    if updated == 0 {
        return Ok(false);
    }
    if ack.is_some() {
        db::query("DELETE FROM notify_queue WHERE fingerprint = ? AND resolved_meanwhile = 0")
            .bind(fingerprint)
            .execute(&mut *tx)
            .await
            .context("retrait des notifications en attente de l'alerte acquittée")?;
    }
    tx.commit().await.context("validation de l'acquittement")?;
    Ok(true)
}

/// Écarte (« j'ai compris ») ou rétablit une alerte active.
///
/// `by` à `None` annule l'écartement. Renvoie `false` si l'empreinte est
/// inconnue ou n'est plus active. En écartant, toutes les lignes de cette
/// alerte retenues dans la file de notification sont retirées : rien ne doit
/// plus partir pour cette occurrence, pas même dans un résumé groupé.
pub async fn set_dismiss(
    pool: &Db,
    fingerprint: &str,
    by: Option<&str>,
    now: DateTime<Utc>,
) -> Result<bool> {
    let mut tx = pool.begin().await.context("ouverture de la transaction d'écartement")?;
    let updated = db::query(
        "UPDATE alert_state SET dismissed_at = ?, dismissed_by = ?
         WHERE fingerprint = ? AND phase IN ('pending', 'firing')",
    )
    .bind(by.map(|_| to_sql(now)))
    .bind(by)
    .bind(fingerprint)
    .execute(&mut *tx)
    .await
    .context("écartement de l'alerte")?
    .rows_affected();
    if updated == 0 {
        return Ok(false);
    }
    if by.is_some() {
        db::query("DELETE FROM notify_queue WHERE fingerprint = ?")
            .bind(fingerprint)
            .execute(&mut *tx)
            .await
            .context("retrait des notifications en attente de l'alerte écartée")?;
    }
    tx.commit().await.context("validation de l'écartement")?;
    Ok(true)
}

/// Choisit à la main la sévérité d'une alerte active, ou rend celle de la règle
/// (`None`). Renvoie `false` si l'empreinte est inconnue ou n'est plus active.
/// La colonne `severity` est réécrite tout de suite, pour que les vues qui la
/// lisent n'attendent pas le cycle suivant.
pub async fn set_severity_override(
    pool: &Db,
    fingerprint: &str,
    choice: Option<(crate::alerting::model::Severity, &str)>,
    rule_severity: crate::alerting::model::Severity,
) -> Result<bool> {
    let shown = choice.map_or(rule_severity, |(severity, _)| severity);
    let updated = db::query(
        "UPDATE alert_state SET severity_override = ?, severity_set_by = ?, severity = ?
         WHERE fingerprint = ? AND phase IN ('pending', 'firing')",
    )
    .bind(choice.map(|(severity, _)| severity.as_str()))
    .bind(choice.map(|(_, by)| by))
    .bind(shown.as_str())
    .bind(fingerprint)
    .execute(pool)
    .await
    .context("sévérité manuelle de l'alerte")?
    .rows_affected();
    Ok(updated > 0)
}

/// Ce qu'une fermeture forcée a fermé, pour la réponse de l'API.
#[derive(Debug, Clone, PartialEq)]
pub struct Closed {
    pub fingerprint: String,
    pub rule_uid: String,
    pub target_id: Option<TargetId>,
}

/// Ferme à la main une alerte active : elle passe à `resolved` sans annonce,
/// une transition « closed by … » entre dans l'historique, et ce qui l'attendait
/// encore dans la file de notification est retiré. Le moteur la laisse ensuite
/// fermée tant que sa condition tient (voir `alerting::machine::advance`).
/// Renvoie `None` si l'empreinte est inconnue ou n'est plus active.
pub async fn close(
    pool: &Db,
    fingerprint: &str,
    by: &str,
    now: DateTime<Utc>,
) -> Result<Option<Closed>> {
    let mut tx = pool.begin().await.context("ouverture de la transaction de fermeture")?;
    let row = db::query(
        "SELECT rule_uid, target_id, phase, severity, value FROM alert_state
         WHERE fingerprint = ? AND phase IN ('pending', 'firing')",
    )
    .bind(fingerprint)
    .fetch_optional(&mut *tx)
    .await
    .context("lecture de l'alerte à fermer")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let rule_uid: String = row.try_get("rule_uid")?;
    let target_id: Option<TargetId> = row.try_get("target_id")?;
    let phase: String = row.try_get("phase")?;
    let severity: String = row.try_get("severity")?;
    let value: Option<f64> = row.try_get("value")?;
    let stamp = to_sql(now);
    db::query(
        "UPDATE alert_state
         SET phase = 'resolved', resolved_at = ?, last_notified_at = ?,
             acked_until = NULL, acked_by = NULL, ack_note = NULL,
             dismissed_at = NULL, dismissed_by = NULL,
             severity_override = NULL, severity_set_by = NULL,
             closed_at = ?, closed_by = ?,
             condition_since = COALESCE(condition_since, ?)
         WHERE fingerprint = ?",
    )
    .bind(&stamp)
    .bind(&stamp)
    .bind(&stamp)
    .bind(by)
    .bind(&stamp)
    .bind(fingerprint)
    .execute(&mut *tx)
    .await
    .context("fermeture de l'alerte")?;
    db::query(
        "INSERT INTO alert_history
             (fingerprint, rule_uid, target_id, from_phase, to_phase, severity, value,
              notified, reason, at)
         VALUES (?, ?, ?, ?, 'resolved', ?, ?, 0, ?, ?)",
    )
    .bind(fingerprint)
    .bind(&rule_uid)
    .bind(target_id)
    .bind(&phase)
    .bind(&severity)
    .bind(value)
    .bind(crate::alerting::machine::closed_reason(by))
    .bind(&stamp)
    .execute(&mut *tx)
    .await
    .context("journalisation de la fermeture")?;
    db::query("DELETE FROM notify_queue WHERE fingerprint = ?")
        .bind(fingerprint)
        .execute(&mut *tx)
        .await
        .context("retrait des notifications en attente de l'alerte fermée")?;
    tx.commit().await.context("validation de la fermeture")?;
    Ok(Some(Closed { fingerprint: fingerprint.to_string(), rule_uid, target_id }))
}

/// Une alerte active, par son empreinte — sa clé primaire — pour l'API.
///
/// Une recherche directe plutôt qu'un filtrage de `list_active` en mémoire :
/// l'empreinte est indexée, cette lecture ne dépend pas du nombre d'alertes
/// actives.
pub async fn get_active(pool: &Db, fingerprint: &str) -> Result<Option<StoredAlert>> {
    // `AssertSqlSafe` : même raison que dans `list_active` ci-dessus.
    let row = db::query(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTIVE_ALERT_COLUMNS}
         FROM alert_state
         WHERE fingerprint = ? AND phase IN ('pending', 'firing')"
    )))
    .bind(fingerprint)
    .fetch_optional(pool)
    .await
    .context("lecture de l'alerte active")?;

    row.as_ref().map(row_to_stored_alert).transpose()
}

// --------------------------------------------------------------------------
// Historique
// --------------------------------------------------------------------------

pub async fn record_history(
    pool: &Db,
    entries: &[HistoryEntry],
    notified: &std::collections::HashSet<String>,
) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    for entry in entries {
        db::query(
            "INSERT INTO alert_history
                 (fingerprint, rule_uid, target_id, from_phase, to_phase, severity, value,
                  notified, reason, at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&entry.fingerprint)
        .bind(&entry.rule_uid)
        .bind(entry.target_id)
        .bind(entry.transition.from.as_str())
        .bind(entry.transition.to.as_str())
        .bind(entry.severity.as_str())
        .bind(entry.value)
        .bind(i64::from(notified.contains(&entry.fingerprint)))
        .bind(&entry.reason)
        .bind(to_sql(entry.at))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await.context("écriture de l'historique des alertes")
}

/// Efface l'historique antérieur à la date donnée.
pub async fn purge_history(pool: &Db, before: DateTime<Utc>) -> Result<u64> {
    let result = db::query("DELETE FROM alert_history WHERE at < ?")
        .bind(to_sql(before))
        .execute(pool)
        .await
        .context("purge de l'historique")?;
    Ok(result.rows_affected())
}

// --------------------------------------------------------------------------
// Silences
// --------------------------------------------------------------------------

pub async fn list_silences(pool: &Db) -> Result<Vec<Silence>> {
    let rows = db::query(
        "SELECT id, name, comment, target_id, matchers, schedule, enabled
         FROM silences ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des silences")?;

    Ok(rows
        .iter()
        .filter_map(|row| {
            let matchers: String = row.try_get("matchers").ok()?;
            let schedule: String = row.try_get("schedule").ok()?;
            Some(Silence {
                id: row.try_get("id").ok()?,
                name: row.try_get("name").ok()?,
                comment: row.try_get("comment").ok()?,
                target_id: row.try_get("target_id").ok()?,
                matchers: json_or_default(&matchers),
                // Un silence dont la planification est illisible est ignoré plutôt
                // que traité comme permanent : se taire par accident est le pire
                // défaut possible pour un outil de supervision.
                schedule: serde_json::from_str(&schedule).ok()?,
                enabled: row.try_get::<i64, _>("enabled").ok()? != 0,
            })
        })
        .collect())
}

/// Les fenêtres de maintenance au sens strict : sans les silences « jusqu'au
/// rétablissement », qui disent « je m'en occupe » et non « maintenance prévue ».
/// Pages d'état publiques, mises à jour d'agents et remédiation automatique ne
/// doivent pas les prendre pour une maintenance.
pub async fn list_maintenance_silences(pool: &Db) -> Result<Vec<Silence>> {
    let mut silences = list_silences(pool).await?;
    silences.retain(|silence| !matches!(silence.schedule, Schedule::Recovery { .. }));
    Ok(silences)
}

pub async fn create_silence(pool: &Db, silence: &Silence) -> Result<i64> {
    let row = db::query(
        "INSERT INTO silences (name, comment, target_id, matchers, schedule, enabled)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&silence.name)
    .bind(&silence.comment)
    .bind(silence.target_id)
    .bind(serde_json::to_string(&silence.matchers)?)
    .bind(serde_json::to_string(&silence.schedule)?)
    .bind(i64::from(silence.enabled))
    .fetch_one(pool)
    .await
    .context("création du silence")?;
    Ok(row.try_get("id")?)
}

/// Remplace une fenêtre existante. Renvoie `false` si elle n'existe pas.
pub async fn update_silence(pool: &Db, silence: &Silence) -> Result<bool> {
    let result = db::query(
        "UPDATE silences SET name = ?, comment = ?, target_id = ?, matchers = ?, schedule = ?,
         enabled = ? WHERE id = ?",
    )
    .bind(&silence.name)
    .bind(&silence.comment)
    .bind(silence.target_id)
    .bind(serde_json::to_string(&silence.matchers)?)
    .bind(serde_json::to_string(&silence.schedule)?)
    .bind(i64::from(silence.enabled))
    .bind(silence.id)
    .execute(pool)
    .await
    .context("mise à jour du silence")?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete_silence(pool: &Db, id: i64) -> Result<bool> {
    let result = db::query("DELETE FROM silences WHERE id = ?").bind(id).execute(pool).await?;
    Ok(result.rows_affected() > 0)
}

/// Retire les fenêtres ponctuelles entièrement passées.
pub async fn purge_expired_silences(pool: &Db, now: DateTime<Utc>) -> Result<u64> {
    let silences = list_silences(pool).await?;
    let mut removed = 0;
    for silence in silences.iter().filter(|s| s.schedule.is_expired(now)) {
        if delete_silence(pool, silence.id).await? {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Lève les silences « jusqu'au rétablissement » dont l'équipement répond de nouveau.
///
/// Appelé à chaque cycle d'alerte : la panne suivante notifie alors comme à
/// l'ordinaire. Renvoie le nombre de silences levés.
pub async fn lift_recovered_silences(pool: &Db) -> Result<u64> {
    let mut lifted = 0;
    for silence in list_silences(pool).await? {
        let Schedule::Recovery { starts_at } = &silence.schedule else { continue };
        let Some(target_id) = silence.target_id else { continue };
        let row = db::query("SELECT last_probe_at, last_error FROM targets WHERE id = ?")
            .bind(target_id)
            .fetch_optional(pool)
            .await
            .context("lecture de l'état de l'équipement")?;
        let Some(row) = row else { continue };
        let last_error: Option<String> = row.try_get("last_error")?;
        let last_probe_at: Option<String> = row.try_get("last_probe_at")?;
        if recovered(last_error.as_deref(), last_probe_at.as_deref(), *starts_at)
            && delete_silence(pool, silence.id).await?
        {
            lifted += 1;
        }
    }
    Ok(lifted)
}

// --------------------------------------------------------------------------
// Canaux de notification
// --------------------------------------------------------------------------

/// Charge les canaux avec leurs secrets déchiffrés.
///
/// Un canal dont les secrets sont indéchiffrables — secret d'instance changé — est
/// chargé sans eux : le canal apparaîtra en erreur de configuration, ce qui est plus
/// exploitable qu'une disparition silencieuse.
pub async fn list_channels(pool: &Db, cipher: &Cipher) -> Result<Vec<ChannelConfig>> {
    let rows = db::query(
        "SELECT id, name, kind, enabled, settings, secret_enc FROM notification_channels
         ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des canaux de notification")?;

    let mut channels = Vec::with_capacity(rows.len());
    for row in &rows {
        let settings: String = row.try_get("settings")?;
        let encrypted: Option<Vec<u8>> = row.try_get("secret_enc")?;
        let name: String = row.try_get("name")?;

        let secrets = match encrypted {
            Some(bytes) => match cipher.decrypt(&bytes) {
                Ok(plain) => serde_json::from_slice(&plain).unwrap_or(Value::Null),
                Err(error) => {
                    // `error` ne contient jamais le clair : le déchiffrement échoue
                    // avant toute exploitation du contenu.
                    tracing::warn!(channel = %name, %error, "secrets de canal illisibles");
                    Value::Null
                }
            },
            None => Value::Null,
        };

        channels.push(ChannelConfig {
            id: row.try_get("id")?,
            name,
            kind: row.try_get("kind")?,
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            settings: serde_json::from_str(&settings).unwrap_or(Value::Null),
            secrets,
        });
    }
    Ok(channels)
}

/// Déplace vers les secrets chiffrés les en-têtes de webhook qu'une version
/// antérieure rangeait dans `settings`, lisibles par tout compte. Appelé au
/// démarrage et après une restauration ; renvoie le nombre de canaux corrigés.
///
/// Un canal dont les secrets ne se déchiffrent plus est laissé tel quel : les
/// réécrire perdrait le jeton qu'une ancienne clé pourrait encore rendre lisible.
/// L'API ne renvoie de toute façon jamais ces en-têtes.
pub async fn lift_legacy_webhook_headers(pool: &Db, cipher: &Cipher) -> Result<usize> {
    let rows = db::query(
        // Tri grossier en SQL, la vraie vérification (JSON valide, clé `headers`)
        // se fait en Rust : pareil sur les deux moteurs.
        "SELECT id, name, settings, secret_enc FROM notification_channels
         WHERE settings LIKE '%\"headers\"%'",
    )
    .fetch_all(pool)
    .await
    .context("recherche des anciens en-têtes de webhook")?;

    let mut lifted = 0;
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let name: String = row.try_get("name")?;
        let raw_settings: String = row.try_get("settings")?;
        let encrypted: Option<Vec<u8>> = row.try_get("secret_enc")?;
        let Ok(mut settings) = serde_json::from_str::<Value>(&raw_settings) else { continue };
        if settings.get("headers").is_none() {
            continue;
        }
        let mut secrets = match &encrypted {
            None => Value::Null,
            Some(bytes) => match cipher.decrypt(bytes) {
                Ok(plain) => serde_json::from_slice(&plain).unwrap_or(Value::Null),
                Err(error) => {
                    tracing::warn!(channel = %name, %error, "secrets illisibles : en-têtes laissés en place");
                    continue;
                }
            },
        };
        if !crate::notify::channel::lift_legacy_headers(&mut settings, &mut secrets) {
            continue;
        }
        let secret_enc = if secrets.is_null() {
            encrypted
        } else {
            Some(cipher.encrypt(serde_json::to_string(&secrets)?.as_bytes())?)
        };
        db::query("UPDATE notification_channels SET settings = ?, secret_enc = ? WHERE id = ?")
            .bind(serde_json::to_string(&settings)?)
            .bind(secret_enc)
            .bind(id)
            .execute(pool)
            .await
            .context("déplacement des en-têtes de webhook")?;
        lifted += 1;
    }
    if lifted > 0 {
        tracing::info!(channels = lifted, "webhook headers moved to encrypted secrets");
    }
    Ok(lifted)
}

pub async fn get_channel(pool: &Db, cipher: &Cipher, id: i64) -> Result<Option<ChannelConfig>> {
    Ok(list_channels(pool, cipher).await?.into_iter().find(|channel| channel.id == id))
}

/// Canal tel que l'API le soumet, avant chiffrement.
#[derive(Debug, Clone)]
pub struct ChannelDraft {
    /// `None` pour une création.
    pub id: Option<i64>,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub settings: Value,
    /// `None` conserve les secrets déjà enregistrés : l'interface peut ainsi
    /// renommer un canal sans redemander le jeton à l'utilisateur.
    pub secrets: Option<Value>,
}

/// Crée ou met à jour un canal. Les secrets sont chiffrés avant d'atteindre le disque.
pub async fn upsert_channel(pool: &Db, cipher: &Cipher, draft: &ChannelDraft) -> Result<i64> {
    let ChannelDraft { id, name, kind, enabled, settings, secrets } = draft;
    let encrypted = match secrets {
        Some(value) => Some(cipher.encrypt(serde_json::to_string(value)?.as_bytes())?),
        None => None,
    };

    if let Some(id) = *id {
        db::query(
            "UPDATE notification_channels
             SET name = ?, kind = ?, enabled = ?, settings = ?,
                 secret_enc = COALESCE(?, secret_enc), updated_at = ?
             WHERE id = ?",
        )
        .bind(name)
        .bind(kind)
        .bind(i64::from(*enabled))
        .bind(serde_json::to_string(settings)?)
        .bind(encrypted)
        .bind(crate::db::now())
        .bind(id)
        .execute(pool)
        .await
        .context("mise à jour du canal")?;
        return Ok(id);
    }

    let row = db::query(
        "INSERT INTO notification_channels (name, kind, enabled, settings, secret_enc)
         VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(kind)
    .bind(i64::from(*enabled))
    .bind(serde_json::to_string(settings)?)
    .bind(encrypted)
    .fetch_one(pool)
    .await
    .context("création du canal")?;
    Ok(row.try_get("id")?)
}

pub async fn delete_channel(pool: &Db, id: i64) -> Result<bool> {
    let result =
        db::query("DELETE FROM notification_channels WHERE id = ?").bind(id).execute(pool).await?;
    Ok(result.rows_affected() > 0)
}

/// Consigne le résultat d'un envoi, pour l'afficher à côté du canal.
pub async fn record_delivery(pool: &Db, report: &DeliveryReport, now: DateTime<Utc>) -> Result<()> {
    if report.is_success() {
        db::query(
            "UPDATE notification_channels SET last_sent_at = ?, last_error = NULL WHERE id = ?",
        )
        .bind(to_sql(now))
        .bind(report.channel_id)
        .execute(pool)
        .await?;
        // Premier message réellement parti, test compris (Réglages → À propos).
        crate::first_run::record(pool, crate::first_run::Milestone::FirstNotification).await;
    } else {
        db::query("UPDATE notification_channels SET last_error = ? WHERE id = ?")
            .bind(report.error.as_deref())
            .bind(report.channel_id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

// --------------------------------------------------------------------------
// Baselines d'anomalie
// --------------------------------------------------------------------------

/// Charge les baselines nécessaires au seau saisonnier courant.
///
/// Seul un cent-soixante-huitième des seaux est utile à un cycle donné : les charger
/// tous coûterait cent soixante-huit fois plus de lecture pour rien.
pub async fn load_baselines(pool: &Db, bucket: usize) -> Result<BaselineStore> {
    let series_rows = db::query("SELECT series_key, first_seen, updates FROM anomaly_series")
        .fetch_all(pool)
        .await
        .context("lecture des séries suivies")?;

    let mut series = HashMap::new();
    for row in &series_rows {
        let key: String = row.try_get("series_key")?;
        let first_seen: String = row.try_get("first_seen")?;
        let Some(first_seen) = from_sql(Some(first_seen)) else { continue };
        series.insert(
            key,
            SeriesBaseline { first_seen, updates: row.try_get::<i64, _>("updates")?.max(0) as u64 },
        );
    }

    let bucket_rows =
        db::query("SELECT series_key, ewma, mad, samples FROM anomaly_baselines WHERE bucket = ?")
            .bind(bucket as i64)
            .fetch_all(pool)
            .await
            .context("lecture des baselines")?;

    let mut buckets = HashMap::new();
    for row in &bucket_rows {
        let key: String = row.try_get("series_key")?;
        buckets.insert(
            (key, bucket),
            Bucket {
                ewma: row.try_get("ewma")?,
                mad: row.try_get("mad")?,
                samples: row.try_get::<i64, _>("samples")?.max(0) as u32,
            },
        );
    }

    Ok(BaselineStore::new(series, buckets))
}

/// Persiste les seuls seaux modifiés par le cycle.
pub async fn save_baselines(pool: &Db, store: &BaselineStore, now: DateTime<Utc>) -> Result<()> {
    let stamp = to_sql(now);
    let mut tx = pool.begin().await?;

    for (key, series) in store.dirty_series() {
        db::query(
            "INSERT INTO anomaly_series (series_key, first_seen, last_update, updates)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(series_key) DO UPDATE SET
                 last_update = excluded.last_update, updates = excluded.updates",
        )
        .bind(key)
        .bind(to_sql(series.first_seen))
        .bind(&stamp)
        .bind(series.updates as i64)
        .execute(&mut *tx)
        .await?;
    }

    for (key, index, bucket) in store.dirty() {
        db::query(
            "INSERT INTO anomaly_baselines (series_key, bucket, ewma, mad, samples, last_update)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(series_key, bucket) DO UPDATE SET
                 ewma = excluded.ewma, mad = excluded.mad, samples = excluded.samples,
                 last_update = excluded.last_update",
        )
        .bind(key)
        .bind(index as i64)
        .bind(bucket.ewma)
        .bind(bucket.mad)
        .bind(i64::from(bucket.samples))
        .bind(&stamp)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await.context("écriture des baselines")
}

/// Oublie les baselines des séries disparues.
///
/// Sans cette purge, renommer un équipement laisserait sa baseline en base pour
/// toujours ; on garde une marge très large, une série saisonnière n'ayant de sens
/// que sur plusieurs semaines.
pub async fn purge_stale_baselines(pool: &Db, before: DateTime<Utc>) -> Result<u64> {
    let stamp = to_sql(before);
    let removed = db::query("DELETE FROM anomaly_series WHERE last_update < ?")
        .bind(&stamp)
        .execute(pool)
        .await
        .context("purge des séries suivies")?
        .rows_affected();
    db::query(
        "DELETE FROM anomaly_baselines
         WHERE series_key NOT IN (SELECT series_key FROM anomaly_series)",
    )
    .execute(pool)
    .await
    .context("purge des baselines orphelines")?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_horodatages_font_l_aller_retour_a_la_milliseconde() {
        let at =
            DateTime::parse_from_rfc3339("2026-03-01T12:34:56.789Z").unwrap().with_timezone(&Utc);
        let encoded = to_sql(at);
        assert_eq!(encoded, "2026-03-01T12:34:56.789Z");
        assert_eq!(from_sql(Some(encoded)), Some(at));
    }

    #[test]
    fn un_horodatage_absent_ou_illisible_donne_none() {
        assert_eq!(from_sql(None), None);
        assert_eq!(from_sql(Some("hier".to_string())), None);
    }

    #[test]
    fn un_json_corrompu_retombe_sur_la_valeur_par_defaut() {
        // Une base éditée à la main ne doit pas empêcher le moteur de démarrer.
        assert_eq!(json_or_default::<TargetSelector>("{{{"), TargetSelector::All);
        assert_eq!(json_or_default::<Vec<i64>>("pas du json"), Vec::<i64>::new());
    }

    #[tokio::test]
    async fn la_topologie_porte_le_verdict_injoignable_des_cibles_actives_seulement() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("t.db")).await.unwrap();
        let cipher =
            crate::db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.unwrap();
        let input = |name: &str| crate::db::targets::TargetInput {
            name: name.into(),
            address: format!("{name}.lan"),
            kind: "agent".into(),
            profile_id: None,
            parent_id: None,
            via_agent: None,
            interval: std::time::Duration::from_secs(30),
            enabled: true,
            tags: Default::default(),
            credential: None,
            group_name: String::new(),
        };
        let silent = crate::db::targets::create(&pool, &cipher, &input("silent")).await.unwrap();
        let broken = crate::db::targets::create(&pool, &cipher, &input("broken")).await.unwrap();
        let paused = crate::db::targets::create(&pool, &cipher, &input("paused")).await.unwrap();
        let fine = crate::db::targets::create(&pool, &cipher, &input("fine")).await.unwrap();
        let failing = crate::db::targets::create(&pool, &cipher, &input("failing")).await.unwrap();

        let down = "Monitor unreachable: no measurement for 120 s (limit 90 s)";
        crate::db::targets::record_probe(&pool, silent, Some(down)).await.unwrap();
        crate::db::targets::record_probe(&pool, broken, Some("Bad credentials")).await.unwrap();
        crate::db::targets::record_probe(&pool, paused, Some(down)).await.unwrap();
        crate::db::targets::set_enabled(&pool, paused, false).await.unwrap();
        crate::db::targets::record_probe(&pool, fine, None).await.unwrap();
        let failed = "Service down: the icmp check failed (timeout)";
        crate::db::targets::record_probe(&pool, failing, Some(failed)).await.unwrap();

        let nodes = list_target_nodes(&pool).await.unwrap();
        let unreachable = |id: TargetId| nodes.iter().find(|n| n.id == id).unwrap().unreachable;
        assert!(unreachable(silent), "un délai dépassé ou un silence, c'est injoignable");
        assert!(!unreachable(broken), "une erreur de configuration n'est pas une panne");
        assert!(!unreachable(paused), "une cible en pause garde un verdict périmé");
        assert!(!unreachable(fine));

        // Une sonde de disponibilité en échec : en panne, mais pas injoignable.
        let service_down = |id: TargetId| nodes.iter().find(|n| n.id == id).unwrap().service_down;
        assert!(service_down(failing), "un ping sans réponse, c'est une panne");
        assert!(!unreachable(failing), "la cible n'étouffe pas ses propres alertes");
        assert!(![silent, broken, paused, fine].into_iter().any(service_down));
    }

    #[tokio::test]
    async fn un_silence_jusqu_au_retablissement_est_leve_au_retour_de_l_equipement() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("t.db")).await.unwrap();
        let cipher =
            crate::db::init_cipher(&pool, "secret-de-test-suffisamment-long").await.unwrap();
        let input = crate::db::targets::TargetInput {
            name: "nas".into(),
            address: "nas.lan".into(),
            kind: "agent".into(),
            profile_id: None,
            parent_id: None,
            via_agent: None,
            interval: std::time::Duration::from_secs(30),
            enabled: true,
            tags: Default::default(),
            credential: None,
            group_name: String::new(),
        };
        let id = crate::db::targets::create(&pool, &cipher, &input).await.unwrap();
        let silence = Silence {
            id: 0,
            name: "Acknowledged: nas".into(),
            comment: String::new(),
            target_id: Some(id),
            matchers: Default::default(),
            schedule: Schedule::Recovery { starts_at: Utc::now() - chrono::TimeDelta::hours(1) },
            enabled: true,
        };
        create_silence(&pool, &silence).await.unwrap();

        // Toujours en panne : le silence reste, et rien ne le fait expirer.
        crate::db::targets::record_probe(&pool, id, Some("Monitor unreachable")).await.unwrap();
        assert_eq!(lift_recovered_silences(&pool).await.unwrap(), 0);
        assert_eq!(list_silences(&pool).await.unwrap().len(), 1);
        assert_eq!(purge_expired_silences(&pool, Utc::now()).await.unwrap(), 0);

        // L'équipement répond : le silence est levé, la panne suivante notifiera.
        crate::db::targets::record_probe(&pool, id, None).await.unwrap();
        assert_eq!(lift_recovered_silences(&pool).await.unwrap(), 1);
        assert!(list_silences(&pool).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn modifier_un_silence_remplace_ses_champs_et_ignore_les_inconnus() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("t.db")).await.unwrap();
        let now = Utc::now();
        let mut silence = Silence {
            id: 0,
            name: "Mise à jour".into(),
            comment: String::new(),
            target_id: None,
            matchers: Default::default(),
            schedule: Schedule::Once { starts_at: now, ends_at: now + chrono::TimeDelta::hours(2) },
            enabled: true,
        };
        silence.id = create_silence(&pool, &silence).await.unwrap();

        // « Terminer maintenant » : la fin est ramenée à l'instant présent.
        silence.name = "Mise à jour terminée".into();
        silence.schedule = Schedule::Once { starts_at: now, ends_at: now };
        assert!(update_silence(&pool, &silence).await.unwrap());
        let stored = list_silences(&pool).await.unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "Mise à jour terminée");
        assert_eq!(stored[0].schedule, silence.schedule);

        silence.id += 100;
        assert!(!update_silence(&pool, &silence).await.unwrap());
    }
}
