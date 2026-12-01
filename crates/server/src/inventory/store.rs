//! Lecture et écriture des tables `inventory_*`.
//!
//! Chaque source (`agent`, `metrics`, `probe`) possède ses lignes d'un équipement :
//! un relevé remplace les siennes et rien d'autre. La différence avec le relevé
//! précédent devient l'historique des changements, sauf au tout premier relevé
//! d'une source, qui ne fait que poser la référence.

use std::collections::{HashMap, HashSet};

use dumbmonit_proto::{INVENTORY_PACKAGE, InventoryFact, TargetId};

use crate::db::{self, Db, now};

/// Au-delà, les changements de paquets d'un même relevé sont résumés en une ligne :
/// une mise à niveau de distribution en touche des centaines.
pub const MAX_PACKAGE_CHANGES: usize = 200;

/// Une ligne de la fiche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub target_id: TargetId,
    pub source: String,
    pub category: String,
    pub key: String,
    pub label: String,
    pub value: String,
    /// Depuis quand la valeur actuelle est en place.
    pub changed_at: String,
}

/// Un changement constaté entre deux relevés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: i64,
    pub target_id: TargetId,
    pub at: String,
    pub source: String,
    pub category: String,
    pub key: String,
    pub label: String,
    /// `added`, `removed` ou `changed`.
    pub kind: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Added,
    Removed,
    Changed,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "added" => Some(Self::Added),
            "removed" => Some(Self::Removed),
            "changed" => Some(Self::Changed),
            _ => None,
        }
    }
}

/// Un écart entre l'état gardé et le nouveau relevé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    pub kind: Kind,
    pub category: String,
    pub key: String,
    pub label: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

/// Compare l'état gardé (`old`) au relevé (`new`, déjà nettoyé). Les écarts sortent
/// triés par catégorie puis clé, ce qui rend l'historique et les tests stables.
pub fn diff(old: &[Item], new: &[InventoryFact]) -> Vec<Delta> {
    let kept: HashMap<(&str, &str), &Item> =
        old.iter().map(|item| ((item.category.as_str(), item.key.as_str()), item)).collect();
    let mut deltas = Vec::new();
    let mut present: HashSet<(&str, &str)> = HashSet::new();
    for fact in new {
        let id = (fact.category.as_str(), fact.key.as_str());
        present.insert(id);
        match kept.get(&id) {
            None => deltas.push(Delta {
                kind: Kind::Added,
                category: fact.category.clone(),
                key: fact.key.clone(),
                label: fact.label.clone(),
                old_value: None,
                new_value: Some(fact.value.clone()),
            }),
            Some(item) if item.value != fact.value => deltas.push(Delta {
                kind: Kind::Changed,
                category: fact.category.clone(),
                key: fact.key.clone(),
                label: fact.label.clone(),
                old_value: Some(item.value.clone()),
                new_value: Some(fact.value.clone()),
            }),
            Some(_) => {}
        }
    }
    for item in old {
        if !present.contains(&(item.category.as_str(), item.key.as_str())) {
            deltas.push(Delta {
                kind: Kind::Removed,
                category: item.category.clone(),
                key: item.key.clone(),
                label: item.label.clone(),
                old_value: Some(item.value.clone()),
                new_value: None,
            });
        }
    }
    deltas.sort_by(|a, b| (&a.category, &a.key).cmp(&(&b.category, &b.key)));
    deltas
}

/// Les écarts à garder dans l'historique : tous, sauf les paquets au-delà de
/// [`MAX_PACKAGE_CHANGES`], résumés en une ligne.
pub fn history_of(deltas: &[Delta]) -> Vec<Delta> {
    let mut kept = Vec::new();
    let mut packages = 0usize;
    let mut skipped = 0usize;
    for delta in deltas {
        if delta.category == INVENTORY_PACKAGE {
            packages += 1;
            if packages > MAX_PACKAGE_CHANGES {
                skipped += 1;
                continue;
            }
        }
        kept.push(delta.clone());
    }
    if skipped > 0 {
        kept.push(Delta {
            kind: Kind::Changed,
            category: INVENTORY_PACKAGE.to_string(),
            key: "*".to_string(),
            label: format!("{skipped} more packages"),
            old_value: None,
            new_value: None,
        });
    }
    kept
}

/// Résultat d'un relevé rangé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Synced {
    /// Premier relevé de cette source : référence posée, aucun changement noté.
    pub baseline: bool,
    pub changes: usize,
}

/// Range un relevé : met la fiche à jour et note les changements.
pub async fn sync(
    pool: &Db,
    target_id: TargetId,
    source: &str,
    facts: &[InventoryFact],
) -> sqlx::Result<Synced> {
    let rows = db::query(
        "SELECT category, item_key, label, value, changed_at FROM inventory_items \
         WHERE target_id = ? AND source = ?",
    )
    .bind(target_id)
    .bind(source)
    .fetch_all(pool)
    .await?;
    let old: Vec<Item> = rows
        .iter()
        .map(|row| Item {
            target_id,
            source: source.to_string(),
            category: row.get("category"),
            key: row.get("item_key"),
            label: row.get("label"),
            value: row.get("value"),
            changed_at: row.get("changed_at"),
        })
        .collect();
    let known =
        db::query("SELECT synced_at FROM inventory_sources WHERE target_id = ? AND source = ?")
            .bind(target_id)
            .bind(source)
            .fetch_optional(pool)
            .await?
            .is_some();
    let deltas = diff(&old, facts);
    let stamp = now();

    let mut tx = pool.begin().await?;
    for delta in &deltas {
        match delta.kind {
            Kind::Added => {
                db::query(
                    "INSERT INTO inventory_items \
                     (target_id, source, category, item_key, label, value, changed_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(target_id)
                .bind(source)
                .bind(&delta.category)
                .bind(&delta.key)
                .bind(&delta.label)
                .bind(delta.new_value.clone().unwrap_or_default())
                .bind(&stamp)
                .execute(&mut *tx)
                .await?;
            }
            Kind::Changed => {
                db::query(
                    "UPDATE inventory_items SET label = ?, value = ?, changed_at = ? \
                     WHERE target_id = ? AND source = ? AND category = ? AND item_key = ?",
                )
                .bind(&delta.label)
                .bind(delta.new_value.clone().unwrap_or_default())
                .bind(&stamp)
                .bind(target_id)
                .bind(source)
                .bind(&delta.category)
                .bind(&delta.key)
                .execute(&mut *tx)
                .await?;
            }
            Kind::Removed => {
                db::query(
                    "DELETE FROM inventory_items \
                     WHERE target_id = ? AND source = ? AND category = ? AND item_key = ?",
                )
                .bind(target_id)
                .bind(source)
                .bind(&delta.category)
                .bind(&delta.key)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    let history = if known { history_of(&deltas) } else { Vec::new() };
    for delta in &history {
        db::query(
            "INSERT INTO inventory_changes \
             (target_id, at, source, category, item_key, label, kind, old_value, new_value) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(target_id)
        .bind(&stamp)
        .bind(source)
        .bind(&delta.category)
        .bind(&delta.key)
        .bind(&delta.label)
        .bind(delta.kind.as_str())
        .bind(delta.old_value.clone())
        .bind(delta.new_value.clone())
        .execute(&mut *tx)
        .await?;
    }
    db::query(
        "INSERT INTO inventory_sources (target_id, source, synced_at) VALUES (?, ?, ?) \
         ON CONFLICT (target_id, source) DO UPDATE SET synced_at = excluded.synced_at",
    )
    .bind(target_id)
    .bind(source)
    .bind(&stamp)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Synced { baseline: !known, changes: history.len() })
}

/// Filtres communs à la fiche d'un équipement et à la vue globale.
#[derive(Debug, Clone, Default)]
pub struct ItemFilter {
    pub target_id: Option<TargetId>,
    pub category: Option<String>,
    /// Recherche (sans casse) dans le libellé, la clé et la valeur.
    pub query: Option<String>,
}

/// Échappe `%`, `_` et `!` pour un `LIKE ... ESCAPE '!'` (le point d'exclamation
/// plutôt que l'antislash : aucun moteur ni réécriture de paramètres n'en fait un cas).
pub fn like_pattern(raw: &str) -> String {
    let mut out = String::from("%");
    for c in raw.trim().to_lowercase().chars() {
        if matches!(c, '%' | '_' | '!') {
            out.push('!');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Les lignes de la fiche qui répondent au filtre, triées par équipement, catégorie
/// puis libellé. Le filtrage par équipes se fait chez l'appelant.
pub async fn items(pool: &Db, filter: &ItemFilter) -> sqlx::Result<Vec<Item>> {
    let mut sql = String::from(
        "SELECT target_id, source, category, item_key, label, value, changed_at \
         FROM inventory_items WHERE 1 = 1",
    );
    if filter.target_id.is_some() {
        sql.push_str(" AND target_id = ?");
    }
    if filter.category.is_some() {
        sql.push_str(" AND category = ?");
    }
    if filter.query.is_some() {
        sql.push_str(
            " AND (LOWER(label) LIKE ? ESCAPE '!' OR LOWER(item_key) LIKE ? ESCAPE '!' \
             OR LOWER(value) LIKE ? ESCAPE '!')",
        );
    }
    sql.push_str(" ORDER BY target_id, category, label, item_key");
    // `AssertSqlSafe` : le texte n'est fait que de morceaux constants ci-dessus ;
    // chaque valeur du filtre passe par un paramètre lié.
    let mut query = db::query(sqlx::AssertSqlSafe(sql));
    if let Some(target_id) = filter.target_id {
        query = query.bind(target_id);
    }
    if let Some(category) = &filter.category {
        query = query.bind(category.clone());
    }
    if let Some(text) = &filter.query {
        let pattern = like_pattern(text);
        query = query.bind(pattern.clone()).bind(pattern.clone()).bind(pattern);
    }
    let rows = query.fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|row| Item {
            target_id: row.get("target_id"),
            source: row.get("source"),
            category: row.get("category"),
            key: row.get("item_key"),
            label: row.get("label"),
            value: row.get("value"),
            changed_at: row.get("changed_at"),
        })
        .collect())
}

/// Filtre de l'historique.
#[derive(Debug, Clone, Default)]
pub struct ChangeFilter {
    pub target_id: Option<TargetId>,
    pub category: Option<String>,
    pub kind: Option<String>,
    pub query: Option<String>,
    /// Borne basse (`YYYY-MM-DD HH:MM:SS`, UTC).
    pub since: Option<String>,
}

/// Les changements, du plus récent au plus ancien, plafonnés à `limit`.
pub async fn changes(pool: &Db, filter: &ChangeFilter, limit: i64) -> sqlx::Result<Vec<Change>> {
    let mut sql = String::from(
        "SELECT id, target_id, at, source, category, item_key, label, kind, old_value, new_value \
         FROM inventory_changes WHERE 1 = 1",
    );
    if filter.target_id.is_some() {
        sql.push_str(" AND target_id = ?");
    }
    if filter.category.is_some() {
        sql.push_str(" AND category = ?");
    }
    if filter.kind.is_some() {
        sql.push_str(" AND kind = ?");
    }
    if filter.since.is_some() {
        sql.push_str(" AND at >= ?");
    }
    if filter.query.is_some() {
        sql.push_str(
            " AND (LOWER(label) LIKE ? ESCAPE '!' OR LOWER(COALESCE(old_value, '')) LIKE ? \
             ESCAPE '!' OR LOWER(COALESCE(new_value, '')) LIKE ? ESCAPE '!')",
        );
    }
    sql.push_str(" ORDER BY at DESC, id DESC LIMIT ?");
    let mut query = db::query(sqlx::AssertSqlSafe(sql));
    if let Some(target_id) = filter.target_id {
        query = query.bind(target_id);
    }
    if let Some(category) = &filter.category {
        query = query.bind(category.clone());
    }
    if let Some(kind) = &filter.kind {
        query = query.bind(kind.clone());
    }
    if let Some(since) = &filter.since {
        query = query.bind(since.clone());
    }
    if let Some(text) = &filter.query {
        let pattern = like_pattern(text);
        query = query.bind(pattern.clone()).bind(pattern.clone()).bind(pattern);
    }
    let rows = query.bind(limit).fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|row| Change {
            id: row.get("id"),
            target_id: row.get("target_id"),
            at: row.get("at"),
            source: row.get("source"),
            category: row.get("category"),
            key: row.get("item_key"),
            label: row.get("label"),
            kind: row.get("kind"),
            old_value: row.get("old_value"),
            new_value: row.get("new_value"),
        })
        .collect())
}

/// Dernier relevé réussi de chaque équipement, toutes sources confondues.
pub async fn last_synced(pool: &Db) -> sqlx::Result<HashMap<TargetId, String>> {
    let rows = db::query(
        "SELECT target_id, MAX(synced_at) AS synced_at FROM inventory_sources GROUP BY target_id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|row| (row.get("target_id"), row.get("synced_at"))).collect())
}

/// Nom et type de chaque équipement, pour habiller les lignes de la vue globale.
pub async fn target_names(pool: &Db) -> sqlx::Result<HashMap<TargetId, (String, String)>> {
    let rows = db::query("SELECT id, name, kind FROM targets").fetch_all(pool).await?;
    Ok(rows.iter().map(|row| (row.get("id"), (row.get("name"), row.get("kind")))).collect())
}

/// Oublie l'historique plus vieux que `keep_days` jours ; rend le nombre de lignes.
pub async fn purge(pool: &Db, keep_days: i64) -> sqlx::Result<u64> {
    let cutoff = db::timestamp(chrono::Utc::now() - chrono::Duration::days(keep_days));
    let done =
        db::query("DELETE FROM inventory_changes WHERE at < ?").bind(cutoff).execute(pool).await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dumbmonit_proto::{INVENTORY_DISK, INVENTORY_SYSTEM};

    fn item(category: &str, key: &str, value: &str) -> Item {
        Item {
            target_id: 1,
            source: "probe".into(),
            category: category.into(),
            key: key.into(),
            label: key.into(),
            value: value.into(),
            changed_at: "2026-12-01 00:00:00".into(),
        }
    }

    #[test]
    fn a_diff_tells_added_changed_and_removed_apart() {
        let old = vec![
            item(INVENTORY_DISK, "Drive 0", "WD · SN1"),
            item(INVENTORY_DISK, "Drive 1", "WD · SN2"),
            item(INVENTORY_SYSTEM, "model", "R640"),
        ];
        let new = vec![
            InventoryFact::named(INVENTORY_DISK, "Drive 0", "WD · SN9"),
            InventoryFact::new(INVENTORY_SYSTEM, "model", "Model", "R640"),
            InventoryFact::named(INVENTORY_PACKAGE, "openssl", "3.0"),
        ];
        let deltas = diff(&old, &new);
        let summary: Vec<(Kind, &str)> = deltas.iter().map(|d| (d.kind, d.key.as_str())).collect();
        assert_eq!(
            summary,
            vec![
                (Kind::Changed, "Drive 0"),
                (Kind::Removed, "Drive 1"),
                (Kind::Added, "openssl"),
            ]
        );
        assert_eq!(deltas[0].old_value.as_deref(), Some("WD · SN1"));
        assert_eq!(deltas[0].new_value.as_deref(), Some("WD · SN9"));
    }

    #[test]
    fn identical_states_make_no_change() {
        let old = vec![item(INVENTORY_SYSTEM, "model", "R640")];
        let new = vec![InventoryFact::new(INVENTORY_SYSTEM, "model", "Model", "R640")];
        assert!(diff(&old, &new).is_empty());
    }

    #[test]
    fn package_history_is_summarised_past_the_cap() {
        let deltas: Vec<Delta> = (0..MAX_PACKAGE_CHANGES + 30)
            .map(|n| Delta {
                kind: Kind::Added,
                category: INVENTORY_PACKAGE.into(),
                key: format!("p{n:04}"),
                label: format!("p{n:04}"),
                old_value: None,
                new_value: Some("1".into()),
            })
            .collect();
        let history = history_of(&deltas);
        assert_eq!(history.len(), MAX_PACKAGE_CHANGES + 1);
        assert_eq!(history.last().unwrap().label, "30 more packages");
    }

    #[test]
    fn like_patterns_escape_wildcards() {
        assert_eq!(like_pattern(" Open_SSL%! "), "%open!_ssl!%!!%");
    }
}
