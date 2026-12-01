//! Import, à l'exécution, de modèles fournis par l'utilisateur : exports de
//! templates Zabbix (YAML 6.0/7.0, ou XML) et fichiers de snmp_exporter
//! (`generator.yml`, ou `snmp.yml` généré, préféré : ses OID sont numériques),
//! définitions LibreNMS (YAML d'OS et de découverte)
//! et `telegraf.conf` (module [`telegraf`] : des moniteurs natifs, pas un paquet).
//!
//! Rien n'est embarqué : l'utilisateur apporte son fichier, on le convertit en
//! un paquet d'intégration ordinaire (profils SNMP, sources HTTP, règles), puis
//! le paquet obtenu passe la même vérification que tout paquet
//! ([`crate::Pack::parse`]). Chaque élément du fichier figure au rapport :
//! converti, converti en partie, ou ignoré avec sa raison. Jamais d'échec
//! silencieux.

mod librenms;
mod out;
mod snmp_exporter;
pub mod telegraf;
mod zabbix;

use serde::Serialize;
use serde_json::Value;

pub use out::{Outcome, ReportEntry};

use out::Draft;

/// Taille maximale d'un fichier importé.
pub const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Format reconnu du fichier fourni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    ZabbixYaml,
    ZabbixXml,
    SnmpExporterGenerator,
    SnmpExporterSnmp,
    /// Définitions LibreNMS : fichier d'OS et/ou fichier de découverte.
    Librenms,
}

/// Réglages choisis par l'utilisateur avant la conversion.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// Identifiant du paquet ; à défaut, tiré du nom du modèle.
    pub id: Option<String>,
    /// Libellé du paquet ; à défaut, le nom du modèle.
    pub label: Option<String>,
    /// Préfixes de `sysObjectID` auxquels appliquer les profils SNMP. Vide : le
    /// profil n'est jamais choisi d'office, on le désigne sur l'équipement.
    pub sysobjectid: Vec<String>,
}

/// Ce que la conversion a produit.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub snmp_profiles: Vec<String>,
    pub snmp_metrics: usize,
    pub http_sources: usize,
    pub http_metrics: usize,
    pub rules: Vec<String>,
    pub options: usize,
    pub converted: usize,
    pub partial: usize,
    pub ignored: usize,
}

/// Résultat complet : le paquet en YAML, son résumé, le rapport élément par
/// élément, et les erreurs qui empêchent de l'installer (vide sinon).
#[derive(Debug, Clone, Serialize)]
pub struct Conversion {
    pub format: SourceFormat,
    pub pack_id: String,
    pub label: String,
    pub yaml: String,
    pub summary: Summary,
    pub report: Vec<ReportEntry>,
    pub errors: Vec<String>,
}

impl Conversion {
    /// Vrai si le paquet peut être installé tel quel.
    pub fn is_installable(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Un fichier qu'on ne sait pas lire du tout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

/// Reconnaît le format d'un fichier et le convertit en paquet.
pub fn convert(text: &str, options: &ImportOptions) -> Result<Conversion, ImportError> {
    if text.len() > MAX_INPUT_BYTES {
        return Err(ImportError(format!(
            "the file is {} KiB, more than the {} KiB allowed",
            text.len() / 1024,
            MAX_INPUT_BYTES / 1024
        )));
    }
    check_prefixes(options)?;
    let (format, document) = detect(text)?;
    let mut draft = Draft::new(options);
    match format {
        SourceFormat::ZabbixYaml | SourceFormat::ZabbixXml => {
            zabbix::convert(&document, &mut draft)?;
        }
        SourceFormat::SnmpExporterGenerator => snmp_exporter::generator(&document, &mut draft)?,
        SourceFormat::SnmpExporterSnmp => snmp_exporter::generated(&document, &mut draft)?,
        SourceFormat::Librenms => librenms::convert(&[document], &mut draft)?,
    }
    Ok(draft.finish(format))
}

/// Convertit plusieurs fichiers LibreNMS ensemble (par exemple l'OS et sa
/// découverte) en un seul paquet. Un seul fichier : comme [`convert`].
pub fn convert_many(texts: &[&str], options: &ImportOptions) -> Result<Conversion, ImportError> {
    if let [only] = texts {
        return convert(only, options);
    }
    if texts.is_empty() {
        return Err(ImportError("no file given".into()));
    }
    let total: usize = texts.iter().map(|text| text.len()).sum();
    if total > MAX_INPUT_BYTES {
        return Err(ImportError(format!(
            "the files total {} KiB, more than the {} KiB allowed",
            total / 1024,
            MAX_INPUT_BYTES / 1024
        )));
    }
    check_prefixes(options)?;
    let mut documents = Vec::new();
    for text in texts {
        let (format, document) = detect(text)?;
        if format != SourceFormat::Librenms {
            return Err(ImportError(
                "several files are accepted only for LibreNMS definitions (OS and discovery)"
                    .into(),
            ));
        }
        documents.push(document);
    }
    let mut draft = Draft::new(options);
    librenms::convert(&documents, &mut draft)?;
    Ok(draft.finish(SourceFormat::Librenms))
}

/// Une table de valeurs lue dans un export Zabbix : son nom, ses codes exacts
/// et leur sens, et le nombre de correspondances qu'on n'a pas su reprendre
/// (intervalles, motifs, valeur par défaut).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportedValueMap {
    pub name: String,
    pub mappings: Vec<(f64, String)>,
    pub skipped: usize,
}

/// Les tables de valeurs d'un export Zabbix (YAML ou XML), sans rien convertir
/// d'autre : elles deviennent des tables réutilisables de l'instance.
pub fn zabbix_value_maps(text: &str) -> Result<Vec<ImportedValueMap>, ImportError> {
    if text.len() > MAX_INPUT_BYTES {
        return Err(ImportError(format!(
            "the file is {} KiB, more than the {} KiB allowed",
            text.len() / 1024,
            MAX_INPUT_BYTES / 1024
        )));
    }
    let (format, document) = detect(text)?;
    if !matches!(format, SourceFormat::ZabbixYaml | SourceFormat::ZabbixXml) {
        return Err(ImportError("this file is not a Zabbix export".into()));
    }
    zabbix::value_maps(&document)
}

fn check_prefixes(options: &ImportOptions) -> Result<(), ImportError> {
    for prefix in &options.sysobjectid {
        if out::numeric_oid(prefix).is_none() {
            return Err(ImportError(format!("\"{prefix}\" is not a numeric sysObjectID prefix")));
        }
    }
    Ok(())
}

/// Le format du fichier, et son contenu lu en arbre JSON.
fn detect(text: &str) -> Result<(SourceFormat, Value), ImportError> {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('<') {
        let document = zabbix::xml_to_value(trimmed)?;
        return Ok((SourceFormat::ZabbixXml, document));
    }
    let document: Value = dumbmonit_collectors::yaml::from_str(trimmed)
        .map_err(|error| ImportError(format!("the file is neither YAML nor XML: {error}")))?;
    let Some(root) = document.as_object() else {
        return Err(unknown());
    };
    if root.contains_key("zabbix_export") {
        return Ok((SourceFormat::ZabbixYaml, document));
    }
    if librenms::is_os_definition(root) || librenms::is_discovery(root) {
        return Ok((SourceFormat::Librenms, document));
    }
    // snmp_exporter récent : `auths` + `modules` ; ancien : les modules à la racine.
    let modules = match root.get("modules").and_then(Value::as_object) {
        Some(modules) => modules,
        None => root,
    };
    let looks_generated = modules.values().any(|module| module.get("metrics").is_some());
    let looks_generator = modules
        .values()
        .any(|module| module.get("walk").is_some() && module.get("metrics").is_none());
    if looks_generated {
        Ok((SourceFormat::SnmpExporterSnmp, document))
    } else if looks_generator {
        Ok((SourceFormat::SnmpExporterGenerator, document))
    } else {
        Err(unknown())
    }
}

fn unknown() -> ImportError {
    ImportError(
        "unrecognised file: expected a Zabbix template export (YAML or XML), or a \
         snmp_exporter generator.yml or snmp.yml, or a LibreNMS OS or discovery definition"
            .into(),
    )
}
