//! Empreinte du contenu d'une page (`alert_on_change`).
//!
//! La sonde ne garde rien d'une interrogation à l'autre : elle publie
//! `probe_http_content_fingerprint`, 32 bits du SHA-256 du texte visible, et la
//! règle livrée « Page content changed » compare la série à elle-même
//! (`changes_prometheus`), comme pour la réponse DNS. Rien à stocker, rien à
//! perdre au redémarrage, et la sonde tourne aussi bien sur un relais.
//!
//! On compare le texte qu'un visiteur lit, pas le HTML, qui change à chaque
//! déploiement (jetons, noms de fichiers). Le menu, l'en-tête et le pied de
//! page sont écartés (voir [`crate::page_text::zones`]). `content_selector`
//! restreint la lecture à une zone (`main`, `#prix`), `content_ignore` retire
//! les lignes sans intérêt (une date, un compteur), une expression par ligne.

use dumbmonit_proto::{ProbeError, Target};
use regex::{Regex, RegexBuilder};

use crate::page_text::{
    self,
    zones::{Selector, Zones},
};
use crate::uptime::tags;

/// Expressions d'exclusion au plus : au-delà, c'est la zone qu'il faut choisir
/// autrement.
const MAX_IGNORE_PATTERNS: usize = 50;
/// Taille maximale d'une expression compilée.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Ce que la sonde compare d'une interrogation à l'autre.
#[derive(Debug, Clone)]
pub struct ContentWatch {
    zones: Zones,
    ignore: Vec<Regex>,
}

impl ContentWatch {
    /// `None` tant que `alert_on_change` n'est pas posé.
    pub fn from_target(target: &Target) -> Result<Option<Self>, ProbeError> {
        if !tags::parse_bool(target, "alert_on_change", false)? {
            return Ok(None);
        }
        let raw_content = tags::tag(target, "content_selector").unwrap_or_default();
        let content = Selector::parse_list(raw_content)
            .map_err(|error| ProbeError::Config(format!("\"content_selector\": {error}")))?;
        let ignore = parse_ignore(tags::tag(target, "content_ignore").unwrap_or_default())?;
        Ok(Some(Self { zones: Zones { content, exclude: Vec::new(), drop_chrome: true }, ignore }))
    }

    /// Lignes de texte comparées, une fois les lignes exclues retirées.
    pub fn lines(&self, body: &str) -> Vec<String> {
        page_text::parse_with(body, &self.zones)
            .lines
            .into_iter()
            .filter(|line| !self.ignore.iter().any(|re| re.is_match(line)))
            .collect()
    }

    /// 32 bits du SHA-256 du texte comparé : ils tiennent exactement dans un
    /// `f64`, et laissent une chance sur quatre milliards qu'un changement
    /// passe inaperçu.
    pub fn fingerprint(&self, body: &str) -> u32 {
        let text = self.lines(body).join("\n");
        let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        let bytes = digest.as_ref();
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

/// Une expression par ligne ; les lignes vides sont ignorées.
fn parse_ignore(raw: &str) -> Result<Vec<Regex>, ProbeError> {
    let patterns: Vec<&str> = raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if patterns.len() > MAX_IGNORE_PATTERNS {
        return Err(ProbeError::Config(format!(
            "\"content_ignore\" holds {} expressions, {MAX_IGNORE_PATTERNS} at most",
            patterns.len()
        )));
    }
    patterns
        .into_iter()
        .map(|pattern| {
            RegexBuilder::new(pattern).size_limit(REGEX_SIZE_LIMIT).build().map_err(|error| {
                ProbeError::Config(format!("\"content_ignore\": invalid expression: {error}"))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uptime::tags::test_support::cible;

    fn watch(tags: &[(&str, &str)]) -> Result<Option<ContentWatch>, ProbeError> {
        ContentWatch::from_target(&cible("http", "https://exemple.fr", tags))
    }

    #[test]
    fn sans_loption_rien_nest_compare() {
        assert!(watch(&[]).unwrap().is_none());
        assert!(watch(&[("content_selector", "main")]).unwrap().is_none());
    }

    #[test]
    fn le_menu_et_le_html_ne_changent_pas_lempreinte() {
        let watch = watch(&[("alert_on_change", "true")]).unwrap().unwrap();
        let a = "<nav>Accueil</nav><main><p>Prix : 10 CHF</p></main>\
                 <script src=app.1234.js></script>";
        let b = "<nav>Accueil Blog</nav><main class=x><p>Prix :   10 CHF</p></main>\
                 <script src=app.5678.js></script>";
        assert_eq!(watch.fingerprint(a), watch.fingerprint(b));
        let c = "<nav>Accueil</nav><main><p>Prix : 12 CHF</p></main>";
        assert_ne!(watch.fingerprint(a), watch.fingerprint(c));
    }

    #[test]
    fn la_zone_et_les_lignes_ignorees_sont_appliquees() {
        let watch = watch(&[
            ("alert_on_change", "true"),
            ("content_selector", "#prix"),
            ("content_ignore", "^Mis à jour\n\n  "),
        ])
        .unwrap()
        .unwrap();
        let page = "<p>Actualités du jour</p><div id=prix><p>10 CHF</p>\
                    <p>Mis à jour le 3 mai</p></div>";
        assert_eq!(watch.lines(page), vec!["10 CHF"]);
    }

    #[test]
    fn une_option_invalide_est_une_erreur_de_configuration() {
        for tags in [
            &[("alert_on_change", "true"), ("content_selector", "main p")][..],
            &[("alert_on_change", "true"), ("content_ignore", "(")][..],
            &[("alert_on_change", "peut-être")][..],
        ] {
            assert!(matches!(watch(tags), Err(ProbeError::Config(_))), "{tags:?}");
        }
    }
}
