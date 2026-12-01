//! Tableaux de bord personnalisés (migration 0400) : une grille sobre de
//! widgets, pas un second Grafana.
//!
//! Cinq types de widget à régler : graphe d'une à quatre requêtes, valeur
//! unique (avec seuils), état des moniteurs d'un dossier, top N et carte des
//! emplacements. S'y ajoutent, sans réglage, les panneaux de la vue
//! d'ensemble ([`OVERVIEW_KINDS`]) : la phrase d'état, les trois chiffres, les
//! problèmes en cours, ce qui arrive, les sites, les services et les derniers
//! évènements — les mêmes composants que la page, pour qu'un tableau puisse la
//! remplacer comme page d'accueil ([`home`]).
//!
//! Un tableau ne porte que sa mise en page et ses requêtes : les données
//! viennent des routes existantes (`/metrics/query*`, `/targets`, `/locations`,
//! `/overview/widgets`, `/alerts`, `/deadlines`…), filtrées pour celui qui
//! regarde. Partager un tableau ne partage donc jamais une donnée que l'autre
//! ne voit pas déjà, et un compte limité par ses équipes ou ses clients ne voit
//! dans ces panneaux que ses moniteurs.
//!
//! L'API est dans `dumbmonit-api` (`api/dashboards.rs`), le stockage dans
//! [`store`] et [`home`], la sauvegarde dans `backup/dashboards.rs`.

pub mod home;
pub mod store;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Colonnes de la grille.
pub const GRID_COLUMNS: u32 = 12;
/// Hauteur maximale d'un widget, en lignes.
pub const MAX_HEIGHT: u32 = 24;
/// Ligne la plus basse où un widget peut commencer.
const MAX_ROW: u32 = 480;
/// Widgets par tableau.
pub const MAX_WIDGETS: usize = 40;
/// Tableaux qu'un compte peut posséder.
pub const MAX_PER_ACCOUNT: i64 = 100;
pub const MAX_NAME_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 80;
const MAX_QUERY_CHARS: usize = 2000;
const MAX_LABEL_CHARS: usize = 60;
const MAX_UNIT_CHARS: usize = 16;
const MAX_FOLDER_CHARS: usize = 200;
/// Requêtes d'un graphe.
pub const MAX_SERIES: usize = 4;
/// Lignes d'un top N.
pub const MAX_TOP: u64 = 20;
/// Panneaux de la vue d'ensemble, sans réglage : phrase d'état, trois chiffres,
/// problèmes en cours, à venir (maintenances, échéances), santé par site,
/// services, derniers évènements.
pub const OVERVIEW_KINDS: [&str; 7] =
    ["status_line", "figures", "problems", "upcoming", "sites", "services", "events"];
/// Types de widget connus.
pub const WIDGET_KINDS: [&str; 12] = [
    "chart",
    "stat",
    "group",
    "top",
    "map",
    "status_line",
    "figures",
    "problems",
    "upcoming",
    "sites",
    "services",
    "events",
];
/// Fenêtres de temps proposées, en secondes (15 min à 30 jours).
pub const RANGES: [i64; 6] = [900, 3600, 21_600, 86_400, 604_800, 2_592_000];
/// Fenêtre par défaut : une heure.
pub const DEFAULT_RANGE: i64 = 3600;

/// Un widget placé sur la grille. `config` dépend du type (voir [`clean_config`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    #[serde(default)]
    pub config: Value,
}

/// Ce que l'interface envoie pour créer ou remplacer un tableau. Les clés
/// inconnues sont ignorées : un fichier exporté (`format`, `version`) se
/// renvoie tel quel.
#[derive(Debug, Clone, Deserialize)]
pub struct Payload {
    pub name: String,
    #[serde(default)]
    pub shared: bool,
    #[serde(default = "default_range")]
    pub range_secs: i64,
    #[serde(default)]
    pub widgets: Vec<Widget>,
}

fn default_range() -> i64 {
    DEFAULT_RANGE
}

/// Un tableau validé, prêt à être écrit.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub name: String,
    pub shared: bool,
    pub range_secs: i64,
    pub widgets: Vec<Widget>,
}

fn text(config: &Map<String, Value>, key: &str, max: usize) -> Result<String, String> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(s.trim().to_string()),
        Some(Value::String(_)) => Err(format!("\"{key}\" must be at most {max} characters.")),
        Some(_) => Err(format!("\"{key}\" must be a string.")),
    }
}

fn number(config: &Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| format!("\"{key}\" must be a finite number.")),
        Some(_) => Err(format!("\"{key}\" must be a number.")),
    }
}

fn query(config: &Map<String, Value>) -> Result<String, String> {
    let query = text(config, "query", MAX_QUERY_CHARS)?;
    if query.is_empty() {
        return Err("This widget needs a query.".into());
    }
    Ok(query)
}

/// Ne garde de la configuration d'un widget que les clés de son type, du bon
/// type, bornées.
pub fn clean_config(kind: &str, raw: &Value) -> Result<Value, String> {
    let empty = Map::new();
    let config = match raw {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => return Err("A widget's config must be an object.".into()),
    };
    let unit = text(config, "unit", MAX_UNIT_CHARS)?;
    Ok(match kind {
        "chart" => {
            let raw_series = match config.get("series") {
                Some(Value::Array(items)) => items.as_slice(),
                None | Some(Value::Null) => &[][..],
                Some(_) => return Err("\"series\" must be a list.".into()),
            };
            if raw_series.is_empty() || raw_series.len() > MAX_SERIES {
                return Err(format!("A chart draws 1 to {MAX_SERIES} queries."));
            }
            let mut series = Vec::with_capacity(raw_series.len());
            for item in raw_series {
                let Value::Object(item) = item else {
                    return Err("Each chart query must be an object.".into());
                };
                series.push(json!({
                    "query": query(item)?,
                    "label": text(item, "label", MAX_LABEL_CHARS)?,
                }));
            }
            json!({ "series": series, "unit": unit })
        }
        "stat" => {
            let direction = match text(config, "direction", 8)?.as_str() {
                "" | "above" => "above",
                "below" => "below",
                _ => return Err("\"direction\" must be \"above\" or \"below\".".into()),
            };
            let mut out = json!({ "query": query(config)?, "unit": unit, "direction": direction });
            for key in ["warn", "crit"] {
                if let Some(value) = number(config, key)? {
                    out[key] = json!(value);
                }
            }
            out
        }
        "group" => json!({ "folder": text(config, "folder", MAX_FOLDER_CHARS)? }),
        "top" => {
            let limit = number(config, "limit")?.unwrap_or(5.0);
            if !(1.0..=MAX_TOP as f64).contains(&limit) {
                return Err(format!("\"limit\" must be between 1 and {MAX_TOP}."));
            }
            let order = match text(config, "order", 8)?.as_str() {
                "" | "desc" => "desc",
                "asc" => "asc",
                _ => return Err("\"order\" must be \"desc\" or \"asc\".".into()),
            };
            json!({ "query": query(config)?, "unit": unit, "limit": limit.round() as u64,
                    "order": order })
        }
        // La carte (les emplacements et leurs moniteurs) et les panneaux de la
        // vue d'ensemble n'ont pas de réglage.
        _ => json!({}),
    })
}

/// Valide la grille : types connus, identifiants uniques, cases dans la grille.
pub fn clean_widgets(widgets: Vec<Widget>) -> Result<Vec<Widget>, String> {
    if widgets.len() > MAX_WIDGETS {
        return Err(format!("At most {MAX_WIDGETS} widgets per dashboard."));
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(widgets.len());
    for mut widget in widgets {
        let id_ok = !widget.id.is_empty()
            && widget.id.len() <= 40
            && widget.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !id_ok {
            return Err("A widget id is 1 to 40 letters, digits, '-' or '_'.".into());
        }
        if !seen.insert(widget.id.clone()) {
            return Err(format!("Duplicate widget id \"{}\".", widget.id));
        }
        if !WIDGET_KINDS.contains(&widget.kind.as_str()) {
            return Err(format!("Unknown widget type \"{}\".", widget.kind));
        }
        widget.title = widget.title.trim().to_string();
        if widget.title.chars().count() > MAX_TITLE_CHARS {
            return Err(format!("A widget title is at most {MAX_TITLE_CHARS} characters."));
        }
        let fits = widget.w >= 1
            && widget.h >= 1
            && widget.h <= MAX_HEIGHT
            && widget.x < GRID_COLUMNS
            && widget.w <= GRID_COLUMNS - widget.x
            && widget.y <= MAX_ROW;
        if !fits {
            return Err("A widget does not fit the 12-column grid.".into());
        }
        widget.config = clean_config(&widget.kind, &widget.config)?;
        out.push(widget);
    }
    Ok(out)
}

/// Nom d'un tableau : non vide, borné.
pub fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The dashboard needs a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("The name must be at most {MAX_NAME_CHARS} characters."));
    }
    Ok(name.to_string())
}

/// Valide un tableau soumis.
pub fn validate(payload: Payload) -> Result<Draft, String> {
    let name = clean_name(&payload.name)?;
    if !RANGES.contains(&payload.range_secs) {
        return Err("The time range is one of 15 minutes, 1, 6 or 24 hours, 7 or 30 days.".into());
    }
    Ok(Draft {
        name,
        shared: payload.shared,
        range_secs: payload.range_secs,
        widgets: clean_widgets(payload.widgets)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(id: &str, kind: &str, x: u32, w: u32, config: Value) -> Widget {
        Widget { id: id.into(), kind: kind.into(), title: " t ".into(), x, y: 0, w, h: 4, config }
    }

    fn payload(widgets: Vec<Widget>) -> Payload {
        Payload { name: " Home ".into(), shared: false, range_secs: 3600, widgets }
    }

    #[test]
    fn un_tableau_valide_est_nettoye() {
        let grid = vec![widget(
            "a",
            "chart",
            0,
            6,
            json!({"series": [{"query": " up ", "label": "Up", "evil": 1}], "unit": "%", "x": 2}),
        )];
        let draft = validate(payload(grid)).expect("tableau valide");
        assert_eq!(draft.name, "Home");
        assert_eq!(draft.widgets[0].title, "t");
        assert_eq!(
            draft.widgets[0].config,
            json!({"series": [{"query": "up", "label": "Up"}], "unit": "%"})
        );
    }

    #[test]
    fn les_widgets_tiennent_dans_la_grille_et_sont_connus() {
        let map = |x, w| widget("a", "map", x, w, json!({}));
        assert!(validate(payload(vec![map(0, 12)])).is_ok());
        assert!(validate(payload(vec![map(8, 6)])).is_err());
        assert!(validate(payload(vec![map(0, 0)])).is_err());
        assert!(validate(payload(vec![widget("a", "iframe", 0, 3, json!({}))])).is_err());
        assert!(validate(payload(vec![widget("a b", "map", 0, 3, json!({}))])).is_err());
        assert!(validate(payload(vec![map(0, 3), map(3, 3)])).is_err(), "identifiant en double");
        let many: Vec<Widget> =
            (0..=MAX_WIDGETS).map(|i| widget(&format!("w{i}"), "map", 0, 3, json!({}))).collect();
        assert!(validate(payload(many)).is_err());
    }

    #[test]
    fn requetes_seuils_et_bornes_sont_verifies() {
        let chart = |series: Value| widget("a", "chart", 0, 6, json!({ "series": series }));
        assert!(validate(payload(vec![chart(json!([]))])).is_err());
        assert!(validate(payload(vec![chart(json!([{"query": ""}]))])).is_err());
        let five = json!([{"query": "a"}, {"query": "b"}, {"query": "c"}, {"query": "d"},
                          {"query": "e"}]);
        assert!(validate(payload(vec![chart(five)])).is_err());

        let stat = |config: Value| widget("a", "stat", 0, 3, config);
        assert!(validate(payload(vec![stat(json!({}))])).is_err());
        let ok = validate(payload(vec![stat(json!({"query": "up", "warn": 80, "crit": 95}))]))
            .expect("valeur valide");
        assert_eq!(ok.widgets[0].config["direction"], "above");
        assert_eq!(ok.widgets[0].config["crit"], json!(95.0));
        let bad = stat(json!({"query": "up", "direction": "sideways"}));
        assert!(validate(payload(vec![bad])).is_err());
        assert!(validate(payload(vec![stat(json!({"query": "up", "warn": "high"}))])).is_err());

        let top = |config: Value| widget("a", "top", 0, 4, config);
        let ok = validate(payload(vec![top(json!({"query": "up"}))])).expect("top valide");
        assert_eq!(ok.widgets[0].config["limit"], json!(5));
        assert_eq!(ok.widgets[0].config["order"], "desc");
        assert!(validate(payload(vec![top(json!({"query": "up", "limit": 50}))])).is_err());
        assert!(validate(payload(vec![top(json!({"query": "up", "order": "up"}))])).is_err());
    }

    #[test]
    fn les_panneaux_de_la_vue_d_ensemble_n_ont_pas_de_reglage() {
        for (i, kind) in OVERVIEW_KINDS.iter().enumerate() {
            assert!(WIDGET_KINDS.contains(kind), "{kind}");
            let id = format!("o{i}");
            let grid = vec![widget(&id, kind, 0, 6, json!({"query": "up", "limit": 3}))];
            let draft = validate(payload(grid)).expect("panneau valide");
            assert_eq!(draft.widgets[0].config, json!({}), "{kind}");
        }
        assert!(validate(payload(vec![widget("a", "overview", 0, 6, json!({}))])).is_err());
    }

    #[test]
    fn nom_et_fenetre_sont_bornes() {
        let mut p = payload(vec![]);
        p.name = "   ".into();
        assert!(validate(p).is_err());
        let mut p = payload(vec![]);
        p.range_secs = 10;
        assert!(validate(p).is_err());
        let mut p = payload(vec![]);
        p.range_secs = 604_800;
        assert!(validate(p).is_ok());
    }

    #[test]
    fn un_fichier_exporte_se_relit_comme_un_envoi() {
        let file = json!({
            "format": "dumbmonit.dashboard", "version": 1, "name": "NAS",
            "range_secs": 86400,
            "widgets": [{"id": "m", "type": "map", "x": 0, "y": 0, "w": 6, "h": 5}]
        });
        let parsed = serde_json::from_value::<Payload>(file).expect("lisible");
        let draft = validate(parsed).expect("valide");
        assert_eq!((draft.name.as_str(), draft.range_secs, draft.shared), ("NAS", 86400, false));
        assert_eq!(draft.widgets[0].config, json!({}));
    }
}
