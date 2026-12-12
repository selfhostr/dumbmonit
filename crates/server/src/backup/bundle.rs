//! Format du lot de sauvegarde exportable.
//!
//! Un lot est un fichier JSON en deux parties :
//!
//! * une **enveloppe en clair** : le format, sa version, la date, la version du
//!   serveur qui l'a écrit, un décompte par section et les paramètres de
//!   dérivation de clé. Elle permet de savoir ce qu'on tient avant de connaître
//!   la phrase de passe, et de refuser tout de suite un lot venu d'une version
//!   plus récente ;
//! * une **charge utile chiffrée** : tout le reste, adresses comprises. Le lot
//!   contient les identifiants de chaque équipement : il n'y a rien dedans qu'on
//!   accepterait de laisser lisible.
//!
//! La clé vient de la phrase de passe par Argon2id, avec un sel tiré au hasard
//! pour chaque lot et des paramètres inscrits dans l'enveloppe. Le chiffrement
//! lui-même est l'AES-256-GCM de [`crate::crypto`] : une phrase de passe fausse
//! ou un octet modifié font échouer la vérification d'authenticité, jamais un
//! déchiffrement silencieusement faux.
//!
//! L'enveloppe n'est pas couverte par le tag GCM. Pour qu'on ne puisse pas la
//! réécrire (annoncer une autre version, d'autres paramètres), la charge utile
//! répète la version et la date : elles sont comparées après déchiffrement.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backup::auto_children::BundleAutoChildren;
use crate::crypto::Cipher;

/// Marqueur de format, vérifié avant toute autre chose.
pub const FORMAT: &str = "dumbmonit-backup";

/// Version du format écrite par ce serveur. Un lot d'une version supérieure est
/// refusé : il contiendrait des sections que nous ne saurions pas restaurer, et
/// les restaurer à moitié serait pire que de ne rien faire.
pub const VERSION: u32 = 1;

/// Longueur minimale de la phrase de passe.
///
/// Le lot contient tous les identifiants du parc et voyage hors de l'instance :
/// c'est la seule chose qui le protège. Seize caractères, c'est trois mots.
pub const MIN_PASSPHRASE_LEN: usize = 16;

/// Mémoire d'Argon2id, en kibioctets (32 Mio). Plus haut que le défaut de la
/// bibliothèque : cette dérivation est payée une fois par export et par
/// restauration, jamais dans le chemin d'une requête.
const KDF_M_COST: u32 = 32 * 1024;
const KDF_T_COST: u32 = 3;
const KDF_P_COST: u32 = 1;

/// Bornes acceptées à la lecture d'un lot : un fichier hostile pourrait sinon
/// annoncer des paramètres qui feraient réserver des centaines de mégaoctets,
/// voire faire tuer le conteneur. Le double de ce que DumbMonit écrit : assez
/// pour relire un lot si ces réglages montent un jour, pas davantage.
const MAX_M_COST: u32 = 2 * KDF_M_COST;
const MAX_T_COST: u32 = 2 * KDF_T_COST;
const MAX_P_COST: u32 = 4;

/// Paramètres de dérivation, recopiés dans l'enveloppe pour qu'un lot reste
/// lisible même si ce serveur change les siens plus tard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kdf {
    pub algorithm: String,
    /// Sel, encodé en base64.
    pub salt: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Kdf {
    fn new(salt: &[u8]) -> Self {
        Self {
            algorithm: "argon2id".to_string(),
            salt: BASE64.encode(salt),
            m_cost: KDF_M_COST,
            t_cost: KDF_T_COST,
            p_cost: KDF_P_COST,
        }
    }
}

/// L'enveloppe en clair : ce que l'on peut lire d'un lot sans sa phrase de passe.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub format: String,
    pub version: u32,
    pub created_at: String,
    /// Version de DumbMonit qui a écrit le lot, pour le diagnostic.
    pub source_version: String,
    /// Décompte par section (`targets`, `channels`, …). Des nombres seulement :
    /// de quoi dire « ce fichier contient douze équipements » avant de demander
    /// la phrase de passe, sans rien révéler de ce qu'ils sont.
    #[serde(default)]
    pub summary: BTreeMap<String, usize>,
    pub kdf: Kdf,
    pub cipher: String,
    /// Nonce et texte chiffré, encodés en base64.
    pub payload: String,
}

/// Ce que contient réellement un lot, une fois déchiffré.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Bundle {
    /// Répétée ici pour être vérifiée contre l'enveloppe après déchiffrement.
    pub version: u32,
    pub created_at: String,
    #[serde(default)]
    pub source_version: String,
    #[serde(default)]
    pub targets: Vec<BundleTarget>,
    #[serde(default)]
    pub rules: Vec<BundleRule>,
    #[serde(default)]
    pub rule_overrides: Vec<BundleOverride>,
    #[serde(default)]
    pub channels: Vec<BundleChannel>,
    /// Politique de notification globale (clé `notify_policy` de `settings`).
    #[serde(default)]
    pub notify_policy: Option<Value>,
    #[serde(default)]
    pub silences: Vec<BundleSilence>,
    #[serde(default)]
    pub status_pages: Vec<BundleStatusPage>,
    /// Rapports périodiques par courriel.
    #[serde(default)]
    pub report_schedules: Vec<BundleReportSchedule>,
    #[serde(default)]
    pub incidents: Vec<BundleIncident>,
    #[serde(default)]
    pub users: Vec<BundleUser>,
    #[serde(default)]
    pub agent_tokens: Vec<BundleAgentToken>,
    #[serde(default)]
    pub api_tokens: Vec<BundleApiToken>,
    #[serde(default)]
    pub push_monitors: Vec<BundlePushMonitor>,
    /// Mode sentinelle des agents (migration 0230), canal de notification
    /// compris : sans lui, la sentinelle restaurée n'aurait plus personne à prévenir.
    #[serde(default)]
    pub agent_sentinels: Vec<BundleSentinel>,
    /// Paquets d'intégration, avec leur YAML : un équipement de type `pack.x`
    /// restauré sans son paquet ne serait plus interrogé.
    #[serde(default)]
    pub packs: Vec<BundlePack>,
    /// Emplacements de la carte du monde (migration 0059).
    #[serde(default)]
    pub locations: Vec<BundleLocation>,
    /// Équipes, leurs membres et leurs droits par dossier (migration 0105).
    #[serde(default)]
    pub teams: Vec<BundleTeam>,
    /// Réglages des équipes (clé `teams.access` de `settings`).
    #[serde(default)]
    pub teams_settings: Option<Value>,
    /// Astreintes : plannings, remplacements, politiques, contacts et
    /// préférences (migrations 0100 à 0102).
    #[serde(default)]
    pub oncall: crate::backup::oncall::BundleOncall,
    /// Corrections de la carte de topologie (migration 0072).
    #[serde(default)]
    pub topology_corrections: Vec<BundleTopologyCorrection>,
    /// Règles de la carte, acceptées ou refusées (migration 0072).
    #[serde(default)]
    pub topology_rules: Vec<BundleTopologyRule>,
    /// Cartes réseau dessinées, avec leurs nœuds posés et leur fond (migration 0520).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network_maps: Vec<crate::web::network_maps::NetworkMapDoc>,
    /// Procédures et leurs rattachements (migration 0150).
    #[serde(default)]
    pub runbooks: Vec<BundleRunbook>,
    /// Actions de remédiation, secrets compris (migration 0151).
    #[serde(default)]
    pub remediation_actions: Vec<BundleRemediationAction>,
    /// Politiques automatiques. Toujours restaurées **désarmées** : armer une
    /// action sur une machine se confirme en personne, pas en relisant un
    /// fichier. Le journal des exécutions, lui, ne voyage pas.
    #[serde(default)]
    pub remediation_policies: Vec<BundleRemediationPolicy>,
    /// Clés d'hôte SSH mémorisées des sauvegardes de configuration réseau
    /// (migration 0175) : restaurer sans elles referait confiance à la
    /// première clé venue.
    #[serde(default)]
    pub netconfig_host_keys: Vec<BundleNetconfigHostKey>,
    /// Versions des configurations réseau, en clair dans le lot (lui-même
    /// chiffré par la phrase de passe). Seulement sur demande à l'export.
    #[serde(default)]
    pub netconfig_versions: Vec<BundleNetconfigVersion>,
    /// Réglages d'instance : mode produit, nom, langue, fuseau (migration 0180).
    #[serde(default)]
    pub instance: Option<crate::instance::InstanceSettings>,
    /// Modules facultatifs activés (mode mural, rapports SLA, pages de statut, SLO,
    /// carte des menaces). Absent d'un lot ancien : l'instance garde les siens.
    #[serde(default)]
    pub features: Option<crate::features::Features>,
    /// Mode MSP : clients, leurs membres et leur marque (migration 0185).
    #[serde(default)]
    pub clients: Vec<BundleClient>,
    /// Réglage du mode MSP (clé `msp` de `settings`).
    #[serde(default)]
    pub msp_settings: Option<Value>,
    /// Adresse du registre de paquets (clé `packs.registry` de `settings`).
    #[serde(default)]
    pub pack_registry: Option<Value>,
    /// Rattachement des objets aux clients, par clé naturelle : un objet
    /// absent de la liste reste au client par défaut (équipements, pages,
    /// jetons d'agent) ou à l'instance (le reste).
    #[serde(default, deserialize_with = "lenient_assignments")]
    pub client_assignments: Vec<BundleAssignment>,
    /// Scans de découverte planifiés et appareils connus ou ignorés de leur
    /// inventaire (migrations 0082 et 0211). Les appareils encore « nouveaux »
    /// n'y sont pas : sans décision, ils se signalent de nouveau.
    #[serde(default)]
    pub netscan_schedules: Vec<BundleNetscanSchedule>,
    /// Liens manuels entre un LUN d'un NAS et l'équipement qui l'utilise.
    #[serde(default)]
    pub lun_links: Vec<BundleLunLink>,
    /// Changements de configuration que l'administrateur a fermés après une
    /// mise à jour (migration 0220) : une note fermée ne doit pas revenir sur
    /// l'instance restaurée.
    #[serde(default)]
    pub upgrade_notes_closed: Vec<BundleUpgradeNote>,
    /// Garde de l'enrôlement des agents : validation des nouvelles machines,
    /// débit par jeton, mise en veille des jetons inactifs (clé
    /// `agent.enrolment` de `settings`, migration 0233).
    #[serde(default)]
    pub agent_enrolment: Option<Value>,
    /// Planification des sauvegardes locales modifiée depuis l'interface (clé
    /// `backup.schedule` de `settings`). Absente tant qu'elle n'a pas été changée ;
    /// l'environnement (`DUMBMONIT_BACKUP_*`) l'emporte toujours à l'exécution.
    #[serde(default)]
    pub backup_schedule: Option<Value>,
    /// Météo du mur : lieu et unité (clé `wall.weather` de `settings`).
    /// Absente tant qu'aucun lieu n'a été choisi.
    #[serde(default)]
    pub wall_weather: Option<Value>,
    /// Déploiement par vagues des mises à jour automatiques des agents : vagues,
    /// délai, seuil d'arrêt et pause (clé `agent.update_rollout` de `settings`).
    #[serde(default)]
    pub agent_update_rollout: Option<Value>,
    /// Serveur de courriel de l'instance (clé `mail.server` de `settings`), son
    /// mot de passe en clair dans le lot, lui-même chiffré par la phrase de
    /// passe. Absent tant qu'aucun serveur n'est enregistré ; un serveur décrit
    /// par `DUMBMONIT_SMTP_*` n'y est jamais.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_server: Option<BundleMailServer>,
    /// Logo téléversé pour les rapports SLA (migration 0247). Absent : pas de
    /// logo propre aux rapports, et l'instance restaurée garde le sien.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_logo: Option<BundleReportLogo>,
    /// Objectifs de niveau de service (migration 0260), leur périmètre
    /// désigné par référence comme celui des rapports SLA.
    #[serde(default)]
    pub slos: Vec<BundleSlo>,
    /// Repères de changement (migration 0288), moniteurs désignés par référence.
    #[serde(default)]
    pub annotations: Vec<crate::backup::annotations::BundleAnnotation>,
    /// Métriques calculées (migration 0540), retrouvées par leur nom.
    #[serde(default)]
    pub calculated_metrics: Vec<crate::backup::calculated::BundleCalculated>,
    /// Réception Telegraf : jetons (empreintes) et correspondance des hôtes
    /// (migration 0340, clé `telegraf` de `settings`).
    #[serde(default)]
    pub telegraf: crate::backup::telegraf::BundleTelegraf,
    /// Services métier (migration 0460) : règle d'agrégation et composants,
    /// désignés par référence ; la cible du service est dans `targets`.
    #[serde(default)]
    pub business_services: Vec<crate::backup::business::BundleBusinessService>,
    /// Politique d'authentification : second facteur exigé des administrateurs
    /// et des opérateurs (clé `auth.policy` de `settings`). Absente tant
    /// qu'elle n'a jamais été réglée.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_policy: Option<Value>,
    /// Modèles de moniteur (migration 0283), leurs canaux par nom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitor_templates: Vec<crate::backup::monitor_templates::BundleMonitorTemplate>,
    /// Canaux propres aux moniteurs (migration 0282), par référence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_channels: Vec<crate::backup::monitor_templates::BundleTargetChannels>,
    /// Destinations hors site des sauvegardes locales (migration 0286), leurs
    /// secrets en clair dans le lot, lui-même chiffré par la phrase de passe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup_destinations: Vec<crate::backup::offsite::bundle::BundleBackupDestination>,
    /// Réglages des liens de compte, invitations ouvertes, notifications
    /// personnelles et rôles personnalisés (migrations 0294, 0295 et 0297).
    #[serde(default, skip_serializing_if = "crate::backup::accounts::BundleAccounts::is_empty")]
    pub accounts: crate::backup::accounts::BundleAccounts,
    /// Récepteur de flux réseau : activation et ports (clé `flows.settings`
    /// de `settings`). Absent tant qu'il n'a jamais été réglé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flows: Option<Value>,
    /// Règles de corrélation d'événements (migration 0420).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alert_correlations: Vec<crate::backup::correlations::BundleCorrelation>,
    /// Tableaux de bord personnalisés (migration 0400), désignés par leur
    /// propriétaire et leur nom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dashboards: Vec<crate::backup::dashboards::BundleDashboard>,
    /// Pages d'accueil (migration 0620) : celle de l'instance et le choix des
    /// comptes, leurs tableaux désignés par propriétaire et nom.
    #[serde(default, skip_serializing_if = "crate::backup::dashboards::BundleHomes::is_empty")]
    pub dashboard_homes: crate::backup::dashboards::BundleHomes,
    /// Groupes de relais, leurs relais et leurs moniteurs par référence
    /// (migration 0480).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relay_groups: Vec<crate::backup::relay_groups::BundleRelayGroup>,
    /// Moniteurs enfants automatiques : réglage de chaque parent et enfants
    /// connus avec leur clé d'origine (migration 0440).
    #[serde(default, skip_serializing_if = "BundleAutoChildren::is_empty")]
    pub auto_children: BundleAutoChildren,
    /// Variables globales, leur valeur en clair dans le lot (lui-même chiffré
    /// par la phrase de passe), et tables de valeurs (migration 0382).
    #[serde(default, skip_serializing_if = "crate::backup::variables::BundleVariables::is_empty")]
    pub variables: crate::backup::variables::BundleVariables,
    /// Utilisateurs SNMPv3 du récepteur de traps (migration 0384), leurs mots
    /// de passe en clair dans le lot, lui-même chiffré par la phrase de passe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snmp_trap_users: Vec<crate::backup::trap_users::BundleTrapUser>,
    /// Identifiant stable de l'instance ([`crate::server_id`]) : restauré, il
    /// garde l'instance reconnaissable par les applications mobiles qui la
    /// suivent. Absent tant qu'aucun ne l'a demandé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
}

/// Serveur de courriel enregistré et son mot de passe.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleMailServer {
    #[serde(flatten)]
    pub server: crate::notify::mail_server::MailServer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl Bundle {
    /// Décompte par section, tel qu'il apparaît en clair dans l'enveloppe.
    pub fn summary(&self) -> BTreeMap<String, usize> {
        BTreeMap::from([
            ("targets".to_string(), self.targets.len()),
            ("rules".to_string(), self.rules.len()),
            ("rule_overrides".to_string(), self.rule_overrides.len()),
            ("channels".to_string(), self.channels.len()),
            ("silences".to_string(), self.silences.len()),
            ("status_pages".to_string(), self.status_pages.len()),
            ("report_schedules".to_string(), self.report_schedules.len()),
            ("incidents".to_string(), self.incidents.len()),
            ("users".to_string(), self.users.len()),
            ("agent_tokens".to_string(), self.agent_tokens.len()),
            ("api_tokens".to_string(), self.api_tokens.len()),
            ("push_monitors".to_string(), self.push_monitors.len()),
            ("agent_sentinels".to_string(), self.agent_sentinels.len()),
            ("packs".to_string(), self.packs.len()),
            ("locations".to_string(), self.locations.len()),
            ("teams".to_string(), self.teams.len()),
            ("oncall".to_string(), self.oncall.count()),
            ("topology_corrections".to_string(), self.topology_corrections.len()),
            ("topology_rules".to_string(), self.topology_rules.len()),
            ("network_maps".to_string(), self.network_maps.len()),
            ("runbooks".to_string(), self.runbooks.len()),
            ("remediation_actions".to_string(), self.remediation_actions.len()),
            ("remediation_policies".to_string(), self.remediation_policies.len()),
            ("netconfig_host_keys".to_string(), self.netconfig_host_keys.len()),
            ("netconfig_versions".to_string(), self.netconfig_versions.len()),
            ("clients".to_string(), self.clients.len()),
            ("netscan_schedules".to_string(), self.netscan_schedules.len()),
            ("lun_links".to_string(), self.lun_links.len()),
            ("upgrade_notes_closed".to_string(), self.upgrade_notes_closed.len()),
            ("slos".to_string(), self.slos.len()),
            ("monitor_templates".to_string(), self.monitor_templates.len()),
            ("target_channels".to_string(), self.target_channels.len()),
            ("annotations".to_string(), self.annotations.len()),
            ("calculated_metrics".to_string(), self.calculated_metrics.len()),
            ("telegraf".to_string(), self.telegraf.count()),
            ("business_services".to_string(), self.business_services.len()),
            ("backup_destinations".to_string(), self.backup_destinations.len()),
            ("invitations".to_string(), self.accounts.invitations.len()),
            ("notification_prefs".to_string(), self.accounts.notification_prefs.len()),
            ("custom_roles".to_string(), self.accounts.roles.len()),
            ("alert_correlations".to_string(), self.alert_correlations.len()),
            ("dashboards".to_string(), self.dashboards.len()),
            ("relay_groups".to_string(), self.relay_groups.len()),
            ("auto_children".to_string(), self.auto_children.count()),
            ("variables".to_string(), self.variables.variables.len()),
            ("value_maps".to_string(), self.variables.value_maps.len()),
            ("snmp_trap_users".to_string(), self.snmp_trap_users.len()),
        ])
    }
}

/// Désignation d'un équipement à l'intérieur du lot.
///
/// Les identifiants numériques d'une instance ne veulent rien dire dans une
/// autre : tout ce qui pointe vers un équipement — parent, agent relais,
/// silence, page de statut — le désigne par son couple type + adresse, qui est
/// déjà la clé unique de la table.
pub fn target_ref(kind: &str, address: &str) -> String {
    format!("{kind}|{address}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTarget {
    pub kind: String,
    pub address: String,
    pub name: String,
    #[serde(default)]
    pub profile_id: Option<String>,
    /// Référence de l'équipement parent (voir [`target_ref`]).
    #[serde(default)]
    pub parent: Option<String>,
    /// Référence de l'agent relais qui interroge cet équipement.
    #[serde(default)]
    pub via_agent: Option<String>,
    /// Nom du groupe de relais auquel l'équipement est confié (même client).
    /// Informatif dans une sauvegarde, où la section `relay_groups` fait foi ;
    /// appliqué par un fichier de configuration (GitOps), où il remplace
    /// `via_agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_group: Option<String>,
    pub interval_secs: i64,
    pub enabled: bool,
    /// Contrôle des failles connues (CVE) de l'équipement (migration 0235).
    /// Actif dans un lot écrit par un serveur qui ne le connaissait pas.
    #[serde(default = "default_cve_scan", skip_serializing_if = "is_true")]
    pub cve_scan: bool,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// `Credential` en clair : c'est le lot entier qui est chiffré.
    #[serde(default)]
    pub credential: Option<Value>,
    /// Dossier plat et libre, affiché sur `/targets` (migration 0038). Vide
    /// dans un lot écrit par un serveur plus ancien, qui ne le connaissait pas
    /// encore : c'est aussi ce que vaut « sans dossier ».
    #[serde(default)]
    pub group_name: String,
    /// Note libre de l'équipement (migration 0263). Vide dans un lot plus ancien.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Rang manuel dans `/targets` (migration 0038). Zéro par défaut pour un
    /// lot plus ancien : les cibles restaurées arrivent alors toutes à la même
    /// hauteur plutôt que dans un ordre inventé.
    #[serde(default)]
    pub position: i64,
    /// Nom de l'emplacement affecté (migration 0059) ; `None` : aucun.
    #[serde(default)]
    pub location: Option<String>,
    /// Sondes depuis plusieurs emplacements (migration 0095) ; `None` : le
    /// mode est coupé, ou le lot vient d'un serveur qui ne le connaissait pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multisite: Option<BundleMultisite>,
    /// Politiques automatiques des conteneurs de cette machine (migration
    /// 0009) : redémarrage, mise à jour, réserve aux fenêtres de maintenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub container_policies: Vec<BundleContainerPolicy>,
}

fn default_cve_scan() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// Politique automatique d'un conteneur, par son nom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleContainerPolicy {
    pub container: String,
    pub auto_restart: bool,
    pub auto_update: bool,
    pub prune_old_image: bool,
    pub only_in_maintenance: bool,
}

/// Réglage multi-emplacements d'un moniteur, ses agents désignés par référence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleMultisite {
    /// Le serveur sonde aussi, en direct.
    pub server: bool,
    /// Références des agents relais (voir [`target_ref`]).
    #[serde(default)]
    pub agents: Vec<String>,
    /// Emplacements en échec qu'il faut pour la panne ; `None` : la majorité.
    #[serde(default)]
    pub quorum: Option<u32>,
}

/// Un nœud de la carte de topologie, hors de son instance : l'équipement (ou
/// l'hyperviseur, voir [`target_ref`]) et, pour un invité ou un nœud de
/// cluster, `g:<nom>` ou `n:<nœud>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleNode {
    pub target: String,
    #[serde(default)]
    pub child: Option<String>,
}

/// Un lien « ce LUN est l'entité `entity` de la famille `family` sur
/// l'équipement `consumer` » (table `lun_links`). Les deux équipements sont
/// désignés par [`target_ref`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleLunLink {
    pub target: String,
    pub lun: String,
    pub consumer: String,
    pub family: String,
    pub entity: String,
    #[serde(default)]
    pub author: String,
}

/// Un changement de configuration fermé (table `upgrade_notes_closed`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleUpgradeNote {
    /// Version du catalogue qui l'introduit.
    pub version: String,
    pub note_id: String,
    /// UTC sans suffixe.
    #[serde(default)]
    pub closed_at: String,
    #[serde(default)]
    pub closed_by: String,
}

/// Une correction de la carte de topologie.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTopologyCorrection {
    pub kind: String,
    #[serde(default)]
    pub from: Option<BundleNode>,
    pub to: BundleNode,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub use_for_alerts: bool,
    /// Parent d'alerte d'avant la correction (voir [`target_ref`]).
    #[serde(default)]
    pub previous_parent: Option<String>,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub created_at: String,
}

/// Une règle de la carte de topologie, acceptée ou refusée.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTopologyRule {
    pub kind: String,
    pub status: String,
    #[serde(default)]
    pub subnet: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub target_kind: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub parent: Option<BundleNode>,
    #[serde(default)]
    pub evidence: i64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub created_at: String,
}

/// Une équipe, désignée par son nom (unique sans casse). Les membres sont
/// désignés par leur identifiant de compte, les droits par nom de dossier.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTeam {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub idp_groups: Vec<String>,
    #[serde(default)]
    pub members: Vec<BundleTeamMember>,
    #[serde(default)]
    pub grants: Vec<crate::auth::teams::Grant>,
    /// Rattachement au provisionnement SCIM, pour que le fournisseur retrouve
    /// l'équipe après une restauration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_external_id: Option<String>,
    /// Créée par SCIM (et non rattachée).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scim_created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleTeamMember {
    pub username: String,
    /// `manual`, `idp` ou `scim`.
    #[serde(default = "manual_source")]
    pub source: String,
}

fn manual_source() -> String {
    "manual".to_string()
}

/// Un client (mode MSP), désigné par son nom (unique sans casse).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleClient {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub contacts: Vec<String>,
    #[serde(default)]
    pub monitor_quota: Option<i64>,
    #[serde(default)]
    pub idp_groups: Vec<String>,
    #[serde(default)]
    pub members: Vec<BundleTeamMember>,
    /// Logo en base64, avec son type MIME.
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub logo_type: Option<String>,
    #[serde(default)]
    pub sla_report: bool,
    #[serde(default)]
    pub sla_objective: Option<f64>,
    #[serde(default = "utc")]
    pub report_timezone: String,
}

fn utc() -> String {
    "UTC".to_string()
}

/// Relit les rattachements en ignorant ceux d'une sorte d'objet disparue : les
/// sauvegardes d'avant le retrait des tableaux de bord personnalisés portent
/// des rattachements `dashboard` (la table `dashboards` est conservée, mais plus
/// lue ni restaurée), et ils ne doivent pas faire échouer toute la restauration.
fn lenient_assignments<'de, D>(deserializer: D) -> Result<Vec<BundleAssignment>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Vec::<Value>::deserialize(deserializer)?;
    Ok(raw.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect())
}

/// Un objet rattaché à un client. `key` : `kind|address` pour un équipement
/// (comme [`target_ref`]), le `slug` d'une page, l'empreinte d'un jeton d'agent,
/// le nom d'un canal ou d'un rapport, l'`uid` d'une règle, et pour un silence
/// son nom puis, après un saut de ligne, la référence de son équipement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleAssignment {
    pub kind: crate::auth::clients::Kind,
    pub key: String,
    pub client: String,
}

/// Un emplacement de la carte du monde, désigné par son nom (unique sans casse).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleLocation {
    pub name: String,
    #[serde(default)]
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub site: String,
    /// Code de la pastille (deux caractères) ; absent d'un ancien lot : celui du nom.
    #[serde(default)]
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRule {
    pub uid: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub kind: String,
    pub query: String,
    pub operator: String,
    pub threshold: f64,
    #[serde(default)]
    pub clear_threshold: Option<f64>,
    #[serde(default)]
    pub for_secs: i64,
    pub severity: String,
    /// Sélecteur de la règle, avec les équipements désignés par référence.
    #[serde(default)]
    pub selector: Value,
    /// Canaux imposés, par **nom** : les identifiants diffèrent d'une instance
    /// à l'autre. Vide signifie « tous les canaux actifs ».
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub repeat_secs: Option<i64>,
    #[serde(default)]
    pub escalate_after_secs: Option<i64>,
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleOverride {
    pub rule_uid: String,
    pub target: String,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub clear_threshold: Option<f64>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleChannel {
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    #[serde(default)]
    pub settings: Value,
    /// Secrets en clair dans la charge utile chiffrée : jeton de webhook, mot de
    /// passe SMTP. C'est ce qui permet au canal de fonctionner tout de suite
    /// après une restauration.
    #[serde(default)]
    pub secrets: Option<Value>,
    #[serde(default)]
    pub policy: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleSilence {
    pub name: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub matchers: Value,
    pub schedule: Value,
    pub enabled: bool,
}

/// Logo des rapports : son type MIME et ses octets en base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleReportLogo {
    pub logo_type: String,
    pub data: String,
}

/// Rapport périodique : le canal SMTP est référencé par son nom, comme pour les
/// règles ; le dernier envoi n'est pas emporté (un rapport restauré repart de zéro).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleReportSchedule {
    pub name: String,
    pub enabled: bool,
    pub frequency: String,
    #[serde(default)]
    pub weekday: u32,
    #[serde(default = "one")]
    pub day_of_month: u32,
    #[serde(default = "eight")]
    pub hour: u32,
    #[serde(default = "utc")]
    pub timezone: String,
    #[serde(default)]
    pub recipients: Vec<String>,
    #[serde(default)]
    pub channel: Option<String>,
    /// `digest` ou `sla` ; absent (lot ancien) : `digest`.
    #[serde(default = "digest")]
    pub kind: String,
    #[serde(default = "yes")]
    pub attach_pdf: bool,
    #[serde(default = "yes")]
    pub attach_csv: bool,
    /// Page de statut qui habille le rapport SLA, par son adresse (`slug`).
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub objective: Option<f64>,
    /// Mise en page du PDF SLA ; absente : le rapport détaillé en A4.
    #[serde(default)]
    pub layout: crate::reports::layout::Layout,
    /// Moniteurs du périmètre, par référence (`kind|address`), comme ailleurs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope_targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope_groups: Vec<String>,
}

fn digest() -> String {
    "digest".to_string()
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

fn eight() -> u32 {
    8
}

/// Canaux par lesquels les visiteurs d'une page peuvent s'abonner. Les canaux
/// de notification (courriel, SMS) sont désignés par leur nom.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BundleSubscriptions {
    /// Abonnement par courriel ouvert (migration 0246). Absent d'une ancienne
    /// sauvegarde : ouvert si un canal courriel est nommé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<bool>,
    #[serde(default)]
    pub email_channel: Option<String>,
    #[serde(default)]
    pub sms_channel: Option<String>,
    #[serde(default)]
    pub webhook: bool,
    #[serde(default)]
    pub slack: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleStatusPage {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub published: bool,
    pub theme: String,
    pub show_uptime_days: i64,
    #[serde(default)]
    pub items: Vec<BundleStatusItem>,
    /// Habillage (depuis la migration 0032) ; le logo, fichier sous `/data`, et
    /// les abonnés, données personnelles, ne voyagent pas dans une sauvegarde.
    #[serde(default = "default_accent")]
    pub accent: String,
    /// Décor de la bannière (depuis la migration 0041) : absents d'une
    /// ancienne sauvegarde, d'où les défauts.
    #[serde(default)]
    pub scenes: Vec<String>,
    #[serde(default = "default_scene_rotation")]
    pub scene_rotation: String,
    /// Mode simple (depuis la migration 0047).
    #[serde(default)]
    pub simple: bool,
    #[serde(default)]
    pub footer_text: String,
    #[serde(default)]
    pub homepage_url: String,
    /// Domaine public (depuis la migration 0042) ; absent : aucun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Réglages de référencement (migration 0065). Absent d'une ancienne
    /// sauvegarde : ceux de la page restent tels quels (tout par défaut sur une
    /// page créée).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seo: Option<crate::status_seo::Seo>,
    /// Mode d'accès (migration 0085) : absent pour une page publique. Le lot est
    /// chiffré ; l'empreinte du mot de passe d'accès y voyage donc avec la page,
    /// pour qu'une page privée restaurée ne devienne pas publique.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_password_hash: Option<String>,
    /// Dossiers cochés en bloc (migration 0066), par nom, dans l'ordre. Absent
    /// d'une ancienne sauvegarde : aucun.
    #[serde(default)]
    pub groups: Vec<String>,
    /// Noms publics des membres de ces groupes (migration 0067).
    #[serde(default)]
    pub group_labels: Vec<BundleGroupLabel>,
    /// Canaux d'abonnement ouverts (migration 0140). Les abonnés eux-mêmes ne
    /// voyagent pas. Absent d'une ancienne sauvegarde : réglages inchangés.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscriptions: Option<BundleSubscriptions>,
    /// Marque blanche (migration 0243). Absent d'une ancienne sauvegarde : la
    /// page garde son réglage (`false` sur une page créée).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_branding: Option<bool>,
    /// Langue par défaut de l'interface publique (migration 0290). Absente : celle
    /// de la page reste telle quelle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_lang: Option<String>,
    /// Textes traduits par langue (migration 0290). Les langues présentes sont
    /// rétablies ; celles que le fichier ne cite pas restent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translations: Vec<crate::db::status_lang::Translation>,
    /// Présence dans l'annuaire public (migration 0303). Absente d'une ancienne
    /// sauvegarde : la page garde son réglage (`true` sur une page créée).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed: Option<bool>,
}

/// Nom public d'une surveillance arrivée par un groupe coché.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleGroupLabel {
    pub target: String,
    pub label: String,
}

fn default_accent() -> String {
    "default".to_string()
}

fn default_scene_rotation() -> String {
    "visit".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleStatusItem {
    pub target: String,
    pub label: String,
    #[serde(default)]
    pub group_name: String,
    #[serde(default)]
    pub position: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleIncident {
    /// Page concernée, par son `slug`. `None` : l'annonce vaut pour toutes.
    #[serde(default)]
    pub page: Option<String>,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub severity: String,
    pub starts_at: String,
    #[serde(default)]
    pub ends_at: Option<String>,
    #[serde(default)]
    pub updates: Vec<BundleIncidentUpdate>,
    /// Post-mortem de l'incident (migration 0261), brouillon ou publié.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postmortem: Option<BundlePostmortem>,
}

/// Post-mortem d'un incident, tel qu'enregistré.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BundlePostmortem {
    pub summary: String,
    pub impact: String,
    pub root_cause: String,
    pub timeline: Vec<crate::db::status_pages::TimelineEntry>,
    pub actions: Vec<crate::db::status_pages::ActionItem>,
    pub published: bool,
    pub published_at: Option<String>,
}

/// Un SLO : son périmètre désigne les moniteurs par référence (`kind|address`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BundleSlo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub objective: f64,
    pub window_days: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope_targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope_groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleIncidentUpdate {
    pub status: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleUser {
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    pub role: String,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub oidc_subject: Option<String>,
    #[serde(default)]
    pub oidc_issuer: Option<String>,
    /// Identité SAML (`NameID` persistant et IdP émetteur).
    #[serde(default)]
    pub saml_subject: Option<String>,
    #[serde(default)]
    pub saml_issuer: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    /// Empreinte Argon2 du mot de passe, présente seulement si l'opérateur a
    /// demandé les secrets de comptes à l'export.
    #[serde(default)]
    pub password_hash: Option<String>,
    /// Secret TOTP en clair, base64. Même condition que l'empreinte.
    #[serde(default)]
    pub totp_secret: Option<String>,
    #[serde(default)]
    pub totp_enabled: bool,
    /// Empreintes des codes de secours restants, base64.
    #[serde(default)]
    pub recovery_codes: Vec<String>,
    /// Rattachement au provisionnement SCIM : identifiant SCIM, identifiant
    /// chez le fournisseur, courriel annoncé. Le jeton SCIM, lui, ne fait jamais
    /// partie d'une sauvegarde.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_email: Option<String>,
    /// Désactivé par le fournisseur (SCIM), pas par un administrateur.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled_by_scim: bool,
    /// Adresse électronique facultative du compte (migration 0275).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleAgentToken {
    pub name: String,
    /// Empreinte SHA-256 hexadécimale : le jeton lui-même n'est stocké nulle
    /// part. La recopier suffit à ce que les agents déjà installés continuent
    /// d'être acceptés après une restauration.
    pub token_hash: String,
    pub prefix: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleApiToken {
    pub name: String,
    pub prefix: String,
    /// Empreinte SHA-256 en base64, pour la même raison.
    pub token_hash: String,
    pub scope: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
    /// Compte propriétaire, par nom d'utilisateur.
    #[serde(default)]
    pub user: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleNetconfigHostKey {
    pub target: String,
    /// Empreinte SHA-256 de la clé (`SHA256:…`).
    pub host_key: String,
}

/// Une version de configuration réseau.
///
/// `Debug` est écrit à la main : le texte contient les secrets de
/// l'équipement.
#[derive(Clone, Serialize, Deserialize)]
pub struct BundleNetconfigVersion {
    pub target: String,
    pub fetched_at: String,
    pub last_seen_at: String,
    pub profile: String,
    pub added: i64,
    pub removed: i64,
    pub content: String,
}

impl std::fmt::Debug for BundleNetconfigVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleNetconfigVersion")
            .field("target", &self.target)
            .field("fetched_at", &self.fetched_at)
            .field("bytes", &self.content.len())
            .finish()
    }
}

/// Réglage sentinelle d'un agent. Le canal part en clair dans la charge utile,
/// que la phrase de passe chiffre tout entière.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleSentinel {
    pub agent: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub pins: std::collections::BTreeMap<String, String>,
    pub interval_secs: u64,
    pub threshold: u32,
    #[serde(default)]
    pub channel: Option<dumbmonit_proto::SentinelChannel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundlePushMonitor {
    pub target: String,
    /// Jeton en clair : c'est l'URL qu'une crontab appelle déjà. Sans lui, la
    /// restauration donnerait une nouvelle URL et tous les travaux surveillés
    /// seraient déclarés en panne le lendemain.
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundlePack {
    pub id: String,
    pub version: String,
    /// Le paquet tel qu'il a été installé ; revérifié à la restauration.
    pub yaml: String,
    pub enabled: bool,
}

// --------------------------------------------------------------------------
// Chiffrement
// --------------------------------------------------------------------------

/// Vérifie une phrase de passe avant de s'en servir.
pub fn check_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        bail!(
            "The backup passphrase must be at least {MIN_PASSPHRASE_LEN} characters long. \
             It is the only thing protecting a file that holds every credential of this \
             instance — three words are enough."
        );
    }
    Ok(())
}

fn derive(passphrase: &str, kdf: &Kdf) -> Result<Cipher> {
    if kdf.algorithm != "argon2id" {
        bail!(
            "This backup uses an unknown key derivation ({}). It was not written by DumbMonit.",
            kdf.algorithm
        );
    }
    if kdf.m_cost > MAX_M_COST || kdf.t_cost > MAX_T_COST || kdf.p_cost > MAX_P_COST {
        bail!(
            "This backup asks for key derivation parameters far beyond anything DumbMonit \
             writes (memory {} KiB). Refusing to read it.",
            kdf.m_cost
        );
    }
    let salt = BASE64.decode(&kdf.salt).map_err(|_| {
        anyhow::anyhow!("The backup header is damaged: its salt is not valid base64.")
    })?;
    if salt.len() < 8 {
        bail!("The backup header is damaged: its salt is too short.");
    }

    let params = argon2::Params::new(kdf.m_cost, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|e| anyhow::anyhow!("invalid Argon2id parameters: {e}"))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(passphrase.as_bytes(), &salt, &mut key)
        .map_err(|e| anyhow::anyhow!("Argon2id key derivation failed: {e}"))?;
    Ok(Cipher::from_key(key))
}

/// Chiffre un lot avec la phrase de passe et rend l'enveloppe complète.
pub fn seal(bundle: &Bundle, passphrase: &str) -> Result<Envelope> {
    check_passphrase(passphrase)?;
    let salt = crate::crypto::generate_salt();
    let kdf = Kdf::new(&salt);
    let cipher = derive(passphrase, &kdf)?;
    let plain = serde_json::to_vec(bundle)?;
    let sealed = cipher.encrypt(&plain)?;

    Ok(Envelope {
        format: FORMAT.to_string(),
        version: bundle.version,
        created_at: bundle.created_at.clone(),
        source_version: bundle.source_version.clone(),
        summary: bundle.summary(),
        kdf,
        cipher: "aes-256-gcm".to_string(),
        payload: BASE64.encode(sealed),
    })
}

/// Vérifie l'enveloppe sans la déchiffrer : format, version, algorithme.
///
/// Séparé de [`open`] pour que l'interface puisse refuser un fichier qui n'est
/// pas un lot, ou qui vient d'une version plus récente, avant même de demander
/// la phrase de passe.
pub fn check_envelope(envelope: &Envelope) -> Result<()> {
    if envelope.format != FORMAT {
        bail!(
            "This file is not a DumbMonit backup (it declares the format \"{}\").",
            envelope.format
        );
    }
    if envelope.version > VERSION {
        bail!(
            "This backup was written in format version {} by a newer DumbMonit; this server \
             reads up to version {VERSION}. Upgrade DumbMonit, then restore it again.",
            envelope.version
        );
    }
    if envelope.version == 0 {
        bail!("This backup declares no format version: it is damaged.");
    }
    if envelope.cipher != "aes-256-gcm" {
        bail!(
            "This backup is encrypted with an algorithm this server does not know ({}).",
            envelope.cipher
        );
    }
    Ok(())
}

/// Déchiffre un lot. Échoue sur une phrase de passe fausse comme sur un fichier
/// modifié : l'AES-GCM ne distingue pas les deux, et le message le dit.
pub fn open(envelope: &Envelope, passphrase: &str) -> Result<Bundle> {
    check_envelope(envelope)?;
    let cipher = derive(passphrase, &envelope.kdf)?;
    let sealed = BASE64
        .decode(&envelope.payload)
        .map_err(|_| anyhow::anyhow!("The backup body is damaged: it is not valid base64."))?;

    let plain = cipher.decrypt(&sealed).map_err(|_| {
        anyhow::anyhow!(
            "Could not open this backup: the passphrase is wrong, or the file has been \
             modified since it was written."
        )
    })?;
    let bundle: Bundle = serde_json::from_slice(&plain).map_err(|error| {
        anyhow::anyhow!("The backup opened but its contents could not be read: {error}")
    })?;

    // L'enveloppe est en clair et n'est pas couverte par le tag GCM : on refuse
    // un fichier dont l'en-tête ne correspond pas à ce qu'il contient vraiment.
    if bundle.version != envelope.version || bundle.created_at != envelope.created_at {
        bail!("The header of this backup does not match its contents: it has been tampered with.");
    }
    Ok(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lot() -> Bundle {
        Bundle {
            version: VERSION,
            created_at: "2026-09-22 10:00:00".to_string(),
            source_version: "test".to_string(),
            targets: vec![BundleTarget {
                kind: "snmp".to_string(),
                address: "192.168.1.1".to_string(),
                name: "switch".to_string(),
                profile_id: None,
                parent: None,
                via_agent: None,
                relay_group: None,
                interval_secs: 60,
                enabled: true,
                cve_scan: true,
                tags: BTreeMap::new(),
                credential: Some(serde_json::json!({"type": "snmp_v2c", "community": "s3cret"})),
                group_name: "Rack A".to_string(),
                note: "Racked by Sam, ask before a reboot".to_string(),
                position: 3,
                location: None,
                multisite: None,
                container_policies: Vec::new(),
            }],
            ..Bundle::default()
        }
    }

    const PHRASE: &str = "trois mots suffisent";

    #[test]
    fn un_aller_retour_rend_le_meme_lot() {
        let envelope = seal(&lot(), PHRASE).unwrap();
        let reopened = open(&envelope, PHRASE).unwrap();
        assert_eq!(reopened.targets.len(), 1);
        assert_eq!(reopened.targets[0].address, "192.168.1.1");
        assert_eq!(reopened.targets[0].credential.as_ref().unwrap()["community"], "s3cret");
        assert_eq!(reopened.targets[0].group_name, "Rack A");
        assert_eq!(reopened.targets[0].note, "Racked by Sam, ask before a reboot");
        assert_eq!(reopened.targets[0].position, 3);
    }

    #[test]
    fn un_lot_sans_dossier_ni_rang_restaure_les_valeurs_par_defaut() {
        let json = serde_json::json!({
            "version": VERSION,
            "created_at": "2026-09-22 10:00:00",
            "targets": [{
                "kind": "snmp", "address": "192.168.1.1", "name": "switch",
                "interval_secs": 60, "enabled": true
            }]
        });
        let bundle: Bundle = serde_json::from_value(json).unwrap();
        assert_eq!(bundle.targets[0].group_name, "");
        assert_eq!(bundle.targets[0].note, "");
        assert_eq!(bundle.targets[0].position, 0);
    }

    #[test]
    fn le_secret_napparait_pas_en_clair_dans_le_fichier() {
        let envelope = seal(&lot(), PHRASE).unwrap();
        let written = serde_json::to_string(&envelope).unwrap();
        assert!(!written.contains("s3cret"), "le lot laisse fuir un identifiant");
        assert!(!written.contains("192.168.1.1"), "le lot laisse fuir une adresse");
        // L'enveloppe reste exploitable sans la phrase de passe : on sait ce
        // qu'on tient avant de la saisir.
        assert!(written.contains("\"targets\":1"));
    }

    #[test]
    fn une_phrase_de_passe_fausse_est_refusee() {
        let envelope = seal(&lot(), PHRASE).unwrap();
        let error = open(&envelope, "une autre phrase longue").unwrap_err().to_string();
        assert!(error.contains("passphrase is wrong"), "{error}");
    }

    #[test]
    fn une_phrase_de_passe_trop_courte_est_refusee() {
        let error = seal(&lot(), "court").unwrap_err().to_string();
        assert!(error.contains("at least"), "{error}");
    }

    #[test]
    fn un_lot_modifie_est_refuse() {
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        let mut bytes = BASE64.decode(&envelope.payload).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        envelope.payload = BASE64.encode(&bytes);
        assert!(open(&envelope, PHRASE).is_err());
    }

    #[test]
    fn une_enveloppe_reecrite_est_refusee() {
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.created_at = "1999-01-01 00:00:00".to_string();
        let error = open(&envelope, PHRASE).unwrap_err().to_string();
        assert!(error.contains("tampered"), "{error}");
    }

    #[test]
    fn un_lot_plus_recent_est_refuse_avec_une_phrase_claire() {
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.version = VERSION + 1;
        let error = open(&envelope, PHRASE).unwrap_err().to_string();
        assert!(error.contains("newer DumbMonit"), "{error}");
        assert!(error.contains("Upgrade DumbMonit"), "{error}");
    }

    #[test]
    fn un_fichier_qui_nest_pas_un_lot_est_refuse() {
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.format = "something-else".to_string();
        let error = open(&envelope, PHRASE).unwrap_err().to_string();
        assert!(error.contains("not a DumbMonit backup"), "{error}");
    }

    #[test]
    fn des_parametres_de_derivation_absurdes_sont_refuses() {
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.kdf.m_cost = MAX_M_COST + 1;
        assert!(open(&envelope, PHRASE).is_err());

        // Un gibioctet annoncé par un fichier hostile : refusé avant toute
        // allocation.
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.kdf.m_cost = 1024 * 1024;
        assert!(open(&envelope, PHRASE).is_err());
        let mut envelope = seal(&lot(), PHRASE).unwrap();
        envelope.kdf.t_cost = 16;
        assert!(open(&envelope, PHRASE).is_err());
    }
}

/// Une procédure : titre, texte Markdown et rattachements (règle par uid,
/// dossier, type d'équipement — rien qui dépende des identifiants locaux).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRunbook {
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub links: Vec<crate::remediation::runbooks::RunbookLink>,
}

/// Une action de remédiation. L'équipement fixé est désigné par
/// [`target_ref`] ; les secrets voyagent dans la charge chiffrée du lot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRemediationAction {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    #[serde(default)]
    pub target: Option<String>,
}

/// Une politique automatique, désignée par le nom de son action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleRemediationPolicy {
    pub action: String,
    pub rule_uid: String,
    #[serde(default)]
    pub target: Option<String>,
    pub after_minutes: i64,
    pub max_attempts: i64,
    pub window_minutes: i64,
}

/// Un scan de découverte planifié, avec les appareils que l'administrateur a
/// acceptés (connus) ou écartés (ignorés). Clé naturelle : sous-réseau + scanner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleNetscanSchedule {
    pub name: String,
    pub cidr: String,
    /// Référence de l'agent relais qui balaie (voir [`target_ref`]) ; vide : le serveur.
    #[serde(default)]
    pub agent: Option<String>,
    pub interval_secs: i64,
    pub depth: String,
    pub enabled: bool,
    #[serde(default)]
    pub devices: Vec<BundleNetscanDevice>,
}

/// Un appareil connu ou ignoré. Clé naturelle : son identité (`mac:…` ou `ip:…`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleNetscanDevice {
    pub ident: String,
    #[serde(default)]
    pub mac: Option<String>,
    pub ip: String,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub ignored: bool,
    pub first_seen: String,
    pub last_seen: String,
}
