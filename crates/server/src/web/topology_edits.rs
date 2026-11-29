//! Corrections de la carte de topologie et règles apprises : modèle, lecture en
//! base et forme portable des nœuds. Les gestionnaires, l'application à la
//! carte et les suggestions restent dans `api::topology_edits` ; la sauvegarde
//! lit et restaure ce qui est ici.

use dumbmonit_proto::TargetId;
use serde::{Deserialize, Serialize};

use crate::db::{self, Db};

/// Longueur maximale d'un identifiant de nœud.
pub const MAX_NODE_CHARS: usize = 300;

// ------------------------------------------------------------------- nœuds

/// Ce qu'un identifiant de nœud désigne : l'équipement lui-même (`t12`), ou
/// un invité (`g12:web`) ou un nœud de cluster (`n12:pve1`) de l'hyperviseur 12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRef<'a> {
    Target(TargetId),
    Guest(TargetId, &'a str),
    PveNode(TargetId, &'a str),
}

impl NodeRef<'_> {
    /// L'équipement visé, ou l'hyperviseur qui porte l'invité ou le nœud.
    pub fn host(&self) -> TargetId {
        match self {
            Self::Target(id) | Self::Guest(id, _) | Self::PveNode(id, _) => *id,
        }
    }
}

pub fn parse_node(id: &str) -> Option<NodeRef<'_>> {
    if id.len() > MAX_NODE_CHARS {
        return None;
    }
    let (prefix, rest) = id.split_at_checked(1)?;
    if prefix == "t" {
        let target: TargetId = rest.parse().ok()?;
        return (target > 0).then_some(NodeRef::Target(target));
    }
    let (host, name) = rest.split_once(':')?;
    let host: TargetId = host.parse().ok()?;
    if host <= 0 || name.is_empty() {
        return None;
    }
    match prefix {
        "g" => Some(NodeRef::Guest(host, name)),
        "n" => Some(NodeRef::PveNode(host, name)),
        _ => None,
    }
}

/// L'équipement d'un nœud `t<id>` ; `None` pour un invité ou un nœud de cluster.
pub fn target_node(id: &str) -> Option<TargetId> {
    match parse_node(id)? {
        NodeRef::Target(target) => Some(target),
        _ => None,
    }
}

/// Un nœud en deux morceaux portables : l'équipement (ou l'hyperviseur), et
/// `g:<nom>` ou `n:<nœud>` pour ce qui vit dessous. Sert à la sauvegarde.
pub fn node_parts(id: &str) -> Option<(TargetId, Option<String>)> {
    Some(match parse_node(id)? {
        NodeRef::Target(target) => (target, None),
        NodeRef::Guest(host, name) => (host, Some(format!("g:{name}"))),
        NodeRef::PveNode(host, name) => (host, Some(format!("n:{name}"))),
    })
}

/// L'inverse de [`node_parts`], avec l'identifiant d'équipement d'ici.
pub fn node_from_parts(host: TargetId, child: Option<&str>) -> Option<String> {
    let id = match child {
        None => format!("t{host}"),
        Some(child) => match child.split_once(':')? {
            ("g", name) if !name.is_empty() => format!("g{host}:{name}"),
            ("n", name) if !name.is_empty() => format!("n{host}:{name}"),
            _ => return None,
        },
    };
    parse_node(&id).is_some().then_some(id)
}

// -------------------------------------------------------------- corrections

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrectionKind {
    Forbid,
    Link,
    Parent,
    Site,
    Group,
}

impl CorrectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forbid => "forbid",
            Self::Link => "link",
            Self::Parent => "parent",
            Self::Site => "site",
            Self::Group => "group",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "forbid" => Some(Self::Forbid),
            "link" => Some(Self::Link),
            "parent" => Some(Self::Parent),
            "site" => Some(Self::Site),
            "group" => Some(Self::Group),
            _ => None,
        }
    }
}

/// Une correction de la carte.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Correction {
    pub id: i64,
    pub kind: CorrectionKind,
    /// Côté amont : le nouveau parent, ou l'origine du lien interdit ou forcé.
    pub from: Option<String>,
    pub to: String,
    /// Type du lien interdit ou forcé.
    pub source: Option<String>,
    /// Site (vide : site principal) ou regroupement.
    pub value: Option<String>,
    /// Rattachement : aussi le parent d'alerte de l'équipement.
    pub use_for_alerts: bool,
    pub author: String,
    /// UTC, sans suffixe.
    pub created_at: String,
    /// Parent d'alerte d'avant la correction, rendu quand on la retire.
    #[serde(skip)]
    pub previous_parent: Option<TargetId>,
}

/// Colonnes d'une correction : un littéral, que `sqlx` accepte sans audit.
macro_rules! correction_columns {
    () => {
        "SELECT id, kind, from_node, to_node, source, value, use_for_alerts, previous_parent,
             author, created_at FROM topology_corrections"
    };
}
pub const CORRECTIONS_ALL: &str = concat!(correction_columns!(), " ORDER BY id");
pub const CORRECTION_ONE: &str = concat!(correction_columns!(), " WHERE id = ?");

pub fn correction_row(row: &db::Row) -> Result<Correction, sqlx::Error> {
    let kind: String = row.try_get("kind")?;
    Ok(Correction {
        id: row.try_get("id")?,
        kind: CorrectionKind::parse(&kind)
            .ok_or_else(|| sqlx::Error::Decode(format!("correction inconnue : {kind}").into()))?,
        from: row.try_get("from_node")?,
        to: row.try_get("to_node")?,
        source: row.try_get("source")?,
        value: row.try_get("value")?,
        use_for_alerts: row.try_get::<i64, _>("use_for_alerts")? != 0,
        previous_parent: row.try_get("previous_parent")?,
        author: row.try_get("author")?,
        created_at: row.try_get("created_at")?,
    })
}

/// Toutes les corrections, les plus anciennes d'abord.
pub async fn load_corrections(pool: &Db) -> anyhow::Result<Vec<Correction>> {
    let rows = db::query(CORRECTIONS_ALL).fetch_all(pool).await?;
    Ok(rows.iter().map(correction_row).collect::<Result<Vec<_>, _>>()?)
}

// ------------------------------------------------------------------- règles

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    Forbid,
    Parent,
}

impl RuleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forbid => "forbid",
            Self::Parent => "parent",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "forbid" => Some(Self::Forbid),
            "parent" => Some(Self::Parent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleStatus {
    Active,
    Dismissed,
}

impl RuleStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "active" => Some(Self::Active),
            "dismissed" => Some(Self::Dismissed),
            _ => None,
        }
    }
}

/// Ce que dit une règle : son périmètre (sous-réseau ou adresse, type
/// d'équipement) et son effet (lien interdit, ou parent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSpec {
    pub kind: RuleKind,
    #[serde(default)]
    pub subnet: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub target_kind: Option<String>,
    /// `forbid` : le type de lien interdit.
    #[serde(default)]
    pub source: Option<String>,
    /// `parent` : le nœud dont le périmètre dépend.
    #[serde(default)]
    pub parent: Option<String>,
}

impl RuleSpec {
    /// Résumé stable : deux suggestions identiques ont la même clé.
    pub fn key(&self) -> String {
        let part = |value: &Option<String>| value.clone().unwrap_or_default();
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.kind.as_str(),
            part(&self.subnet),
            part(&self.address),
            part(&self.target_kind),
            part(&self.source),
            part(&self.parent)
        )
    }
}

/// Une règle acceptée (`active`) ou refusée (`dismissed`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    pub id: i64,
    pub status: RuleStatus,
    #[serde(flatten)]
    pub spec: RuleSpec,
    /// Corrections qui l'ont fait naître.
    pub evidence: i64,
    pub author: String,
    pub created_at: String,
    /// Liens qu'elle pose ou retire sur la carte actuelle.
    pub matches: usize,
}

/// Une règle que les corrections laissent deviner, à accepter ou refuser.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suggestion {
    pub key: String,
    #[serde(flatten)]
    pub spec: RuleSpec,
    /// Nombre de corrections qui la fondent, et lesquelles.
    pub evidence: usize,
    pub corrections: Vec<i64>,
    /// Autres liens qu'elle changerait aujourd'hui sur la carte.
    pub matches: usize,
}

pub fn rule_row(row: &db::Row) -> Result<Rule, sqlx::Error> {
    let kind: String = row.try_get("kind")?;
    let status: String = row.try_get("status")?;
    let unreadable = |what: &str| sqlx::Error::Decode(format!("règle illisible : {what}").into());
    Ok(Rule {
        id: row.try_get("id")?,
        status: RuleStatus::parse(&status).ok_or_else(|| unreadable(&status))?,
        spec: RuleSpec {
            kind: RuleKind::parse(&kind).ok_or_else(|| unreadable(&kind))?,
            subnet: row.try_get("subnet")?,
            address: row.try_get("address")?,
            target_kind: row.try_get("target_kind")?,
            source: row.try_get("source")?,
            parent: row.try_get("parent_node")?,
        },
        evidence: row.try_get("evidence")?,
        author: row.try_get("author")?,
        created_at: row.try_get("created_at")?,
        matches: 0,
    })
}

macro_rules! rule_columns {
    () => {
        "SELECT id, kind, status, subnet, address, target_kind, source, parent_node, evidence,
             author, created_at FROM topology_rules"
    };
}
pub const RULES_ALL: &str = concat!(rule_columns!(), " ORDER BY id");
pub const RULE_ONE: &str = concat!(rule_columns!(), " WHERE id = ?");

/// Toutes les règles, les plus anciennes d'abord.
pub async fn load_rules(pool: &Db) -> anyhow::Result<Vec<Rule>> {
    let rows = db::query(RULES_ALL).fetch_all(pool).await?;
    Ok(rows.iter().map(rule_row).collect::<Result<Vec<_>, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_identifiant_de_noeud_se_lit_et_voyage() {
        assert_eq!(parse_node("t12"), Some(NodeRef::Target(12)));
        assert_eq!(parse_node("g3:web:01"), Some(NodeRef::Guest(3, "web:01")));
        assert_eq!(parse_node("n3:pve1"), Some(NodeRef::PveNode(3, "pve1")));
        for wrong in ["", "t", "t0", "tx", "g3", "g3:", "x3:a", "gx:a"] {
            assert_eq!(parse_node(wrong), None, "{wrong}");
        }
        assert_eq!(node_parts("g3:web"), Some((3, Some("g:web".into()))));
        assert_eq!(node_from_parts(9, Some("g:web")).as_deref(), Some("g9:web"));
        assert_eq!(node_from_parts(9, None).as_deref(), Some("t9"));
        assert_eq!(node_from_parts(9, Some("z:web")), None);
    }
}
