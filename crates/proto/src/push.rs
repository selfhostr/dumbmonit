//! Contrat de poussée entre l'agent système et le serveur.
//!
//! L'agent se connecte au serveur, et jamais l'inverse : ce sens traverse les NAT
//! et les pare-feux domestiques, et n'impose d'ouvrir aucun port sur la machine
//! surveillée. Tout ce qui transite est défini ici, et une seule fois, pour que
//! l'agent et le serveur ne puissent pas diverger sans que le compilateur le voie.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::logs::LogsSetting;
use crate::selfupdate::{AgentUpdateOffer, SelfUpdateInfo};
use crate::sentinel::SentinelSetting;
use crate::{EventLogReport, EventLogRule, Sample};

/// Version du dialogue de poussée.
///
/// Envoyée dans chaque lot : un serveur récent doit pouvoir refuser proprement un
/// agent trop ancien plutôt que d'interpréter de travers ses mesures.
pub const PUSH_PROTOCOL_VERSION: u32 = 1;

/// Chemin de la route de réception, partagé pour que l'agent n'ait pas à le
/// recopier — une URL en dur des deux côtés finit toujours par se désynchroniser.
pub const INGEST_PATH: &str = "/api/ingest";

/// Nombre maximal d'échantillons par lot.
///
/// Sert de garde-fou des deux côtés : l'agent découpe ses envois, le serveur refuse
/// ce qui dépasse. Une machine ordinaire produit de l'ordre de 150 échantillons par
/// cycle, cette borne laisse donc largement la place au rattrapage après coupure.
pub const MAX_BATCH_SAMPLES: usize = 10_000;

/// Préfixe des jetons d'enregistrement, à des fins de lisibilité dans l'interface
/// et de détection accidentelle dans un dépôt de code.
///
/// Purement cosmétique : le serveur retrouve un jeton par son empreinte, jamais
/// par son préfixe.
pub const TOKEN_PREFIX: &str = "dmon_";

/// Préfixe du secret de liaison propre à une machine.
///
/// Distinct de [`TOKEN_PREFIX`] à dessein : les deux secrets voyagent dans la
/// même requête, et une trace de journal doit dire du premier coup d'œil lequel
/// a fuité.
pub const AGENT_SECRET_PREFIX: &str = "dmab_";

/// En-tête portant le secret de liaison de la machine.
///
/// Pas l'en-tête `Authorization` : celui-ci porte le jeton d'enregistrement,
/// partagé par tout un parc. Le secret de liaison, lui, ne vaut que pour une
/// machine — les confondre reviendrait à reperdre la distinction qu'ils
/// existent pour établir.
pub const AGENT_SECRET_HEADER: &str = "x-dumbmonit-agent-secret";

/// En-tête portant la clé d'identité de la machine sur les canaux de commandes
/// et de relais.
///
/// Elle voyageait dans l'URL (`?key=…`) : les messages d'erreur du client HTTP
/// et les journaux d'accès des mandataires la recopiaient en clair. Le serveur
/// accepte encore `?key=` d'un agent antérieur, sans jamais le journaliser.
pub const AGENT_KEY_HEADER: &str = "x-dumbmonit-agent-key";

/// Refus opposé par le serveur à un agent dont il ne reconnaît pas le secret
/// de liaison (réponse 403, corps `{"error": …}`).
///
/// Partagé avec l'agent : c'est le seul refus après lequel il doit oublier son
/// secret. Un 403 venu d'ailleurs — mandataire inverse, pare-feu applicatif —
/// ne dit rien de la liaison, et effacer le secret sur sa seule foi obligerait
/// à réenrôler à la main chaque machine du parc.
///
/// Écrit pour la personne qui lira les journaux de la machine, pas pour la
/// machine : il faut qu'elle sache quoi faire sans ouvrir la documentation.
///
/// Le texte fait partie du protocole : les agents déjà déployés le comparent
/// octet par octet. Le modifier ferait d'un vrai refus un « 403 étranger » pour
/// eux, et ils garderaient un secret mort au lieu de se relier.
pub const BINDING_MISMATCH: &str = "This machine is already enrolled and bound to another agent installation. \
     If you reinstalled it, open its device page in DumbMonit and click \
     'Allow re-enrolment', then restart the agent.";

/// Ce que le serveur répond à une machine dont l'enrôlement attend la
/// validation d'un administrateur.
///
/// Fait partie du protocole, comme [`BINDING_MISMATCH`] : l'agent le reconnaît
/// pour écrire « waiting for approval » dans son journal au lieu d'un refus, et
/// réessaie avec sa temporisation habituelle.
pub const ENROLMENT_PENDING: &str = "This machine is waiting for approval: an administrator must \
     accept it in DumbMonit (Settings > Agents > Waiting for approval). The agent retries on its \
     own; nothing is recorded until then.";

/// Ce que le serveur répond à une machine dont l'enrôlement a été refusé.
pub const ENROLMENT_REJECTED: &str = "An administrator rejected the enrolment of this machine. It \
     can ask again in 24 hours, or right away with another enrolment token.";

/// Ce que la machine surveillée déclare d'elle-même.
///
/// C'est cette identité qui permet l'enregistrement automatique : un agent qui
/// présente un jeton valide et un nom d'hôte inconnu devient une cible, sans que
/// personne n'ait rien saisi dans l'interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentIdentity {
    /// Nom d'hôte tel que la machine se voit elle-même.
    pub hostname: String,
    /// Famille de système : `linux`, `windows`, `macos`.
    pub os: String,
    /// Version lisible du système : « Debian GNU/Linux 12 », « Windows 11 Pro ».
    #[serde(default)]
    pub os_version: Option<String>,
    #[serde(default)]
    pub kernel_version: Option<String>,
    /// Architecture : `x86_64`, `aarch64`.
    #[serde(default)]
    pub arch: Option<String>,
    /// Version du binaire agent, pour repérer un parc à mettre à jour.
    pub agent_version: String,
    /// Vrai si l'agent vient chercher les commandes du serveur (`commands: true`
    /// dans sa configuration). Absent chez un agent antérieur au canal de
    /// commandes : le serveur en déduit qu'il ne les exécutera pas.
    #[serde(default)]
    pub commands_enabled: Option<bool>,
    /// Vrai si l'agent accepte de relayer des interrogations (`relay: true`) :
    /// le serveur peut alors lui déléguer les sondes des équipements de son site.
    #[serde(default)]
    pub relay: bool,
    /// Site où l'agent est posé (« agence de Lyon »), déclaré dans sa
    /// configuration ; sert à regrouper les équipements relayés dans l'interface.
    #[serde(default)]
    pub site: Option<String>,
    /// Vrai si ce binaire sait recevoir du serveur le réglage du mode relais
    /// ([`PushAck::relay`]) et l'appliquer à chaud. Absent chez un agent
    /// antérieur : l'interface dit alors qu'il faut le mettre à jour, ou poser
    /// `relay: true` dans son agent.yaml.
    #[serde(default)]
    pub relay_control: bool,
    /// Vrai si `relay: true` est posé dans la configuration locale de l'agent
    /// (fichier ou environnement). Ce réglage-là prime : le serveur ne peut pas
    /// éteindre un relais allumé sur la machine.
    #[serde(default)]
    pub relay_local: bool,
    /// Identifiant stable de la machine, indépendant du nom d'hôte.
    ///
    /// Renommer une machine ne doit pas créer une seconde cible et couper ses
    /// graphes en deux ; quand cet identifiant existe, il prime sur le nom d'hôte.
    #[serde(default)]
    pub machine_id: Option<String>,
    /// Étiquettes libres déclarées dans la configuration de l'agent.
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// Vrai si ce binaire sait recevoir et représenter un secret de liaison.
    ///
    /// Absent chez un agent antérieur à la liaison : le serveur s'interdit alors
    /// de lui en attribuer un, car il l'ignorerait et se verrait refuser son lot
    /// suivant. C'est ce drapeau, et lui seul, qui rend la mise à niveau
    /// progressive possible dans les deux sens.
    #[serde(default)]
    pub binding_supported: bool,
    /// Mise à jour automatique de l'agent : empreinte du binaire, plateforme,
    /// capacité à se remplacer, issue de la dernière tentative. Absent chez un
    /// agent antérieur : l'interface dit alors de le mettre à jour à la main.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_update: Option<SelfUpdateInfo>,
    /// Actions de remédiation que l'agent accepte : activées ou non, services
    /// autorisés, scripts de son dossier local. Absent chez un agent antérieur :
    /// le serveur n'y demande alors ni service ni script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation: Option<crate::RemediationInfo>,
    /// Port sur lequel la passerelle du relais accepte les agents de son site,
    /// quand elle écoute. Absent : pas de passerelle (agent ordinaire, relais
    /// sans passerelle, ou binaire antérieur).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_gateway: Option<u16>,
    /// Dernier essai de la passerelle par le relais lui-même, à l'adresse que
    /// les machines du site composent. Absent : pas d'essai (pas de
    /// passerelle, ou binaire antérieur).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_gateway_check: Option<GatewayCheck>,
    /// Passerelle telle que le relais l'a vraiment ouverte : adresse liée, ou
    /// pourquoi l'ouverture a échoué. Absent : pas de passerelle demandée, ou
    /// binaire antérieur (qui ne dit que `relay_gateway`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_gateway_state: Option<GatewayState>,
    /// Adresse du serveur en service, quand l'agent en connaît plusieurs
    /// (`server_urls`) : primaire ou secours, et depuis quand. Absent : une
    /// seule adresse configurée, ou binaire antérieur.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_link: Option<ServerLink>,
}

/// Adresse du serveur que l'agent emploie, parmi celles de sa configuration
/// (`server_url`, puis `server_urls`, dans l'ordre). L'agent passe à la
/// suivante quand la sienne ne répond plus, et revient à la première dès
/// qu'elle répond de nouveau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLink {
    /// Rang de l'adresse en service : 0 pour la primaire.
    pub active: u32,
    /// Nombre d'adresses configurées, primaire comprise.
    pub servers: u32,
    /// Adresse en service (`https://hôte:port`, sans chemin).
    pub url: String,
    /// Moment du passage sur une adresse de secours, en millisecondes depuis
    /// l'époque Unix. Absent sur la primaire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<i64>,
    /// Dernière erreur de la primaire, en anglais, telle que l'interface
    /// l'affiche. Absent sur la primaire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_error: Option<String>,
}

/// Longueur maximale d'une adresse ou d'un message d'erreur de [`ServerLink`].
pub const MAX_SERVER_LINK_TEXT: usize = 300;

/// Essai de sa propre passerelle par un relais : il s'y connecte comme une
/// machine du site, à l'adresse réglée dans l'interface (à défaut, sur la
/// boucle locale), et mène la poignée de main TLS jusqu'au serveur à travers
/// son propre tunnel. Réussi, il prouve l'écoute, la publication du port (un
/// relais en conteneur) et le tunnel ; il ne dit rien d'un pare-feu entre les
/// machines du site et le relais, que la machine ne traverse pas pour se
/// joindre elle-même.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayCheck {
    /// Adresse essayée, `hôte:port`.
    pub address: String,
    /// Vrai si le serveur a répondu à travers la passerelle.
    pub ok: bool,
    /// Ce qui a échoué, en anglais, tel que l'interface l'affiche.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Instant de l'essai, en millisecondes depuis l'époque Unix.
    pub checked_at_ms: i64,
}

/// Longueur maximale du message d'échec d'un essai de passerelle.
pub const MAX_GATEWAY_CHECK_ERROR: usize = 300;

/// Ce que le relais a vraiment ouvert pour les machines de son site, et pas
/// seulement ce qu'on lui a demandé : une passerelle qui ne peut pas écouter
/// (port déjà pris, droits) ou qui n'écoute que sur la boucle locale ne doit
/// pas faire attendre l'écran d'ajout en silence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayState {
    /// Adresse demandée, `hôte:port` : `gateway_listen` de l'agent.yaml, sinon
    /// toutes les interfaces sur le port réglé dans l'interface.
    pub wanted: String,
    /// Adresse réellement liée, `hôte:port`. Absente : l'ouverture a échoué.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// Pourquoi l'ouverture a échoué, en anglais, tel que l'interface l'affiche.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Vrai si l'adresse vient de la configuration locale (`gateway_listen`,
    /// `DUMBMONIT_AGENT_GATEWAY_LISTEN`), qui prime sur l'interface.
    #[serde(default)]
    pub local: bool,
    /// Vrai si le relais parle au serveur sur le canal chiffré : sans lui, pas
    /// de tunnel, et la passerelle ne mène nulle part.
    #[serde(default)]
    pub encrypted: bool,
}

impl AgentIdentity {
    /// Clé d'identité utilisée pour retrouver la cible d'un envoi à l'autre.
    ///
    /// L'identifiant machine est préféré au nom d'hôte précisément parce qu'il
    /// survit à un renommage.
    pub fn key(&self) -> String {
        match self.machine_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => id.to_string(),
            None => self.hostname.trim().to_lowercase(),
        }
    }
}

/// Un envoi de l'agent vers le serveur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PushBatch {
    /// Toujours [`PUSH_PROTOCOL_VERSION`] au moment de l'émission.
    pub protocol: u32,
    pub identity: AgentIdentity,
    /// Horodatage d'émission, en millisecondes depuis l'époque Unix.
    ///
    /// Distinct de l'horodatage des échantillons : un lot rattrapé après une
    /// coupure porte des mesures anciennes mais une émission récente, et c'est
    /// l'écart entre les deux qui révèle le retard.
    pub sent_at_ms: i64,
    pub samples: Vec<Sample>,
    /// Inventaire logiciel de la machine, joint à un lot environ une fois par
    /// jour (voir [`SoftwareInventory`]). Absent le reste du temps, et chez un
    /// agent antérieur : un serveur antérieur, lui, ignore le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<SoftwareInventory>,
    /// Événements du journal Windows qui ont répondu aux règles reçues
    /// ([`PushAck::event_rules`]). Absent quand il n'y a rien à dire, et chez
    /// un agent antérieur ; un serveur antérieur ignore le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_log: Option<EventLogReport>,
    /// Moniteurs que les étiquettes `dumbmonit.*` des conteneurs Docker de la
    /// machine déclarent (voir [`DeclaredMonitor`]). `Some` : liste complète de
    /// ce cycle, vide comprise — le serveur archive ce qui n'y figure plus.
    /// `None` : Docker n'a pas pu être lu, le serveur ne touche à rien.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_monitors: Option<Vec<DeclaredMonitor>>,
    /// Résultats des contrôles personnalisés ([`PushAck::script_checks`])
    /// exécutés depuis le lot précédent, le dernier de chacun. Absent quand il
    /// n'y en a pas, et chez un agent antérieur ; un serveur antérieur ignore
    /// le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_results: Option<Vec<crate::ScriptResult>>,
}

impl PushBatch {
    pub fn new(identity: AgentIdentity, samples: Vec<Sample>, sent_at_ms: i64) -> Self {
        Self {
            protocol: PUSH_PROTOCOL_VERSION,
            identity,
            sent_at_ms,
            samples,
            inventory: None,
            event_log: None,
            declared_monitors: None,
            script_results: None,
        }
    }
}

/// Nombre maximal de moniteurs déclarés par lot ; au-delà, l'agent tronque.
pub const MAX_DECLARED_MONITORS: usize = 200;

/// Un moniteur déclaré par les étiquettes d'un conteneur Docker.
///
/// L'agent ne fait que lire et normaliser les étiquettes : c'est le serveur qui
/// valide (type, adresse, période) comme pour une création à la main, et qui
/// crée, met à jour ou archive le moniteur correspondant.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeclaredMonitor {
    /// Clé stable d'un moniteur pour une machine : `projet/service/http` pour un
    /// service Compose, sinon `conteneur/http`. Survit à la recréation du
    /// conteneur, ce que son identifiant ne ferait pas.
    pub key: String,
    /// `http`, `tcp` ou `ping`.
    pub kind: String,
    /// Adresse du moniteur ; `{host}` y désigne l'adresse de la machine de l'agent.
    pub address: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Étiquettes DumbMonit (`dumbmonit.tags`) et options du type (`keyword`…).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_secs: Option<u64>,
    /// Reprendre un moniteur existant de même type et adresse plutôt que de
    /// refuser le doublon (`dumbmonit.adopt=true`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adopt: bool,
}

/// Nombre maximal de paquets d'un inventaire. Une installation ordinaire en
/// compte de 300 à 3 000 ; au-delà, l'agent tronque plutôt que de faire
/// refuser son lot.
pub const MAX_INVENTORY_PACKAGES: usize = 20_000;

/// Ce qui est installé sur la machine, pour la recherche de failles (CVE).
///
/// Relevé une fois par jour par l'agent, à partir du gestionnaire de paquets
/// (`dpkg-query`, `rpm -qa`, `apk`) ou, sous Windows, de la liste des
/// programmes installés et du numéro de build du système. Le serveur n'en
/// garde que le dernier : rien n'est historisé.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SoftwareInventory {
    /// Horodatage du relevé, en millisecondes depuis l'époque Unix.
    pub collected_at_ms: i64,
    /// Provenance de la liste : `dpkg`, `rpm`, `apk` ou `windows`.
    pub source: String,
    /// `ID` d'`/etc/os-release` (`debian`, `ubuntu`, `almalinux`…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro_id: Option<String>,
    /// `VERSION_ID` d'`/etc/os-release` (`12`, `24.04`, `3.20.3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro_version: Option<String>,
    /// `VERSION_CODENAME` d'`/etc/os-release` (`bookworm`, `noble`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro_codename: Option<String>,
    /// Windows : `ProductName` (« Windows Server 2022 Standard »).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_product: Option<String>,
    /// Windows : `DisplayVersion` (`23H2`, `24H2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_release: Option<String>,
    /// Windows : build complet, révision comprise (`10.0.22631.4317`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_build: Option<String>,
    /// Windows : correctifs installés (`KB5044285`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hotfixes: Vec<String>,
    #[serde(default)]
    pub packages: Vec<InstalledPackage>,
    /// Linux : carte mère, BIOS et disques lus dans `/sys` le même jour.
    /// Absent chez un agent antérieur ; un serveur antérieur ignore le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<crate::inventory::HardwareInventory>,
}

/// Un paquet (ou programme) installé.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InstalledPackage {
    /// Nom du paquet binaire, ou `DisplayName` d'un programme Windows.
    pub name: String,
    /// Version telle que le gestionnaire de paquets l'écrit (époque comprise
    /// chez Debian et RPM : `1:2.39-1`).
    pub version: String,
    /// Paquet source (Debian : `${source:Package}`, Alpine : `origin`), qui
    /// est la clé des avis de sécurité des distributions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    /// Version du paquet source quand elle diffère (rebuilds binNMU).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version: Option<String>,
    /// Windows : éditeur (`Publisher`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
}

/// Réponse du serveur à un lot accepté.
///
/// Le serveur en profite pour piloter l'agent : c'est ce qui permet de changer la
/// période d'échantillonnage d'une machine depuis l'interface, sans se connecter
/// dessus ni redémarrer quoi que ce soit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushAck {
    /// Identifiant de la cible sous laquelle les mesures ont été rangées.
    pub target_id: i64,
    /// Nombre d'échantillons retenus.
    pub accepted: usize,
    /// Période d'échantillonnage souhaitée, en secondes.
    pub interval_secs: u64,
    /// Vrai si ce lot vient de créer la cible.
    #[serde(default)]
    pub registered: bool,
    /// Secret de liaison attribué à cette machine, la seule et unique fois.
    ///
    /// Présent uniquement au moment de la liaison ; le serveur n'en garde que
    /// l'empreinte. L'agent l'écrit sur son disque en `0600` et le présente dans
    /// [`AGENT_SECRET_HEADER`] à chaque requête suivante.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_secret: Option<String>,
    /// Vrai quand le serveur considère cette machine comme liée.
    ///
    /// Faux pour un agent antérieur à la liaison : c'est ce que l'interface
    /// affiche sous « not bound yet ».
    #[serde(default)]
    pub bound: bool,
    /// Modules que l'utilisateur a décochés pour cette machine (`docker`,
    /// `zfs`…) : l'agent peut cesser de les collecter. Le serveur écarte de
    /// toute façon leurs mesures — un agent antérieur qui ignore ce champ ne
    /// change donc rien au résultat, il travaille seulement pour rien.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_modules: Vec<String>,
    /// Mode relais voulu depuis l'interface pour cette machine. `None` chez un
    /// serveur antérieur : l'agent garde alors sa configuration locale. Un agent
    /// antérieur ignore ce champ et ne relaie que si son agent.yaml le dit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelaySetting>,
    /// Règles du journal d'événements de cette machine. `None` chez un serveur
    /// antérieur, et pour une machine qui n'est pas sous Windows : l'agent garde
    /// alors ce qu'il avait. `Some(vec![])` : plus aucune règle. Un agent
    /// antérieur ignore le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_rules: Option<Vec<EventLogRule>>,
    /// Binaire de l'agent à installer, quand le serveur en propose un à cette
    /// machine (mise à jour automatique). Ignoré par un agent antérieur.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_update: Option<AgentUpdateOffer>,
    /// Collecte de journaux voulue depuis l'interface pour cette machine.
    /// `None` chez un serveur antérieur : l'agent ne collecte alors rien.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logs: Option<LogsSetting>,
    /// Mode sentinelle de cette machine, avec son canal de notification. Posé
    /// seulement sur le canal chiffré, et seulement pour la machine désignée.
    /// `None` chez un serveur antérieur : l'agent ne surveille alors rien.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentinel: Option<SentinelSetting>,
    /// Contrôles personnalisés confiés à cette machine (`agent_script`).
    /// `None` chez un serveur antérieur : l'agent garde ce qu'il avait.
    /// `Some(vec![])` : plus aucun. L'agent n'en exécute aucun tant que
    /// `scripts: true` n'est pas dans son agent.yaml ; un agent antérieur
    /// ignore le champ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_checks: Option<Vec<crate::ScriptCheck>>,
}

/// Mode relais tel que l'interface le règle pour une machine.
///
/// L'agent l'applique à chaud, sans redémarrer ; `relay: true` dans sa
/// configuration locale prime toujours (un relais allumé sur la machine ne
/// s'éteint pas depuis le serveur), de même que son `site:` s'il en a un.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RelaySetting {
    /// Vrai : l'agent vient chercher les sondes des équipements de son site.
    pub enabled: bool,
    /// Site où l'agent est posé (« Agence de Lyon »), à défaut de celui de sa
    /// configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// Passerelle des agents du site : port local sur lequel le relais accepte
    /// les agents qui ne joignent pas le serveur, et qu'il fait passer, chiffrés
    /// de bout en bout, jusqu'au port des agents du serveur. Absent : pas de
    /// passerelle. `gateway_listen` dans l'agent.yaml du relais prime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_port: Option<u16>,
    /// Adresse par laquelle les machines du site joignent le relais (IP ou nom
    /// local), telle que réglée dans l'interface : le relais y essaie sa
    /// passerelle. Absente : il l'essaie sur la boucle locale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_host: Option<String>,
}

#[cfg(test)]
mod tests {
    use crate::MetricKind;

    use super::*;

    fn identity() -> AgentIdentity {
        AgentIdentity {
            hostname: "nas-salon".into(),
            os: "linux".into(),
            os_version: Some("Debian GNU/Linux 12".into()),
            kernel_version: Some("6.1.0".into()),
            arch: Some("x86_64".into()),
            agent_version: "0.1.0".into(),
            commands_enabled: Some(true),
            relay: false,
            site: None,
            relay_control: true,
            relay_local: false,
            machine_id: Some("9f4c…".into()),
            tags: BTreeMap::from([("salle".to_string(), "cave".to_string())]),
            binding_supported: true,
            self_update: None,
            relay_gateway: None,
            relay_gateway_check: None,
            relay_gateway_state: None,
            remediation: None,
            server_link: None,
        }
    }

    #[test]
    fn a_batch_survives_a_round_trip_through_json() {
        let batch = PushBatch::new(
            identity(),
            vec![Sample::new("cpu_usage_percent", 12.5, MetricKind::Gauge, 1_700_000_000_000)],
            1_700_000_000_123,
        );
        let json = serde_json::to_string(&batch).expect("sérialisation");
        let decoded: PushBatch = serde_json::from_str(&json).expect("désérialisation");
        assert_eq!(decoded, batch);
        assert_eq!(decoded.protocol, PUSH_PROTOCOL_VERSION);
    }

    #[test]
    fn an_inventory_rides_along_only_when_present() {
        let mut batch = PushBatch::new(identity(), Vec::new(), 1);
        assert!(!serde_json::to_string(&batch).unwrap().contains("inventory"));
        batch.inventory = Some(SoftwareInventory {
            collected_at_ms: 1,
            source: "dpkg".into(),
            distro_id: Some("debian".into()),
            distro_codename: Some("bookworm".into()),
            packages: vec![InstalledPackage {
                name: "libssl3".into(),
                version: "3.0.15-1~deb12u1".into(),
                source_name: Some("openssl".into()),
                ..InstalledPackage::default()
            }],
            ..SoftwareInventory::default()
        });
        let json = serde_json::to_string(&batch).unwrap();
        assert!(!json.contains("hotfixes"), "les champs vides restent hors du lot");
        assert_eq!(serde_json::from_str::<PushBatch>(&json).unwrap(), batch);
    }

    #[test]
    fn optional_identity_fields_may_be_omitted() {
        // Un agent minimal — ou plus ancien — n'envoie que l'indispensable ; le
        // serveur doit l'accepter sans renvoyer une erreur de désérialisation.
        let json = r#"{
            "protocol": 1,
            "identity": { "hostname": "pi", "os": "linux", "agent_version": "0.1.0" },
            "sent_at_ms": 0,
            "samples": []
        }"#;
        let batch: PushBatch = serde_json::from_str(json).expect("désérialisation");
        assert_eq!(batch.identity.hostname, "pi");
        assert!(batch.identity.machine_id.is_none());
        assert!(batch.identity.tags.is_empty());
        // Ni d'avant l'inventaire logiciel.
        assert!(batch.inventory.is_none());
        // Ni d'avant le journal d'événements.
        assert!(batch.event_log.is_none());
        // Un agent d'avant le canal de commandes ne dit rien de ses capacités.
        assert_eq!(batch.identity.commands_enabled, None);
        // Ni d'avant le pilotage du relais : l'interface le dira trop ancien.
        assert!(!batch.identity.relay_control);
        assert!(!batch.identity.relay_local);
        // Ni d'avant la liaison : le serveur ne doit surtout pas lui attribuer un
        // secret qu'il jetterait, ce qui le verrouillerait au lot suivant.
        assert!(!batch.identity.binding_supported);
        // Ni d'avant la mise à jour automatique : à mettre à jour à la main.
        assert!(batch.identity.self_update.is_none());
    }

    #[test]
    fn an_older_agent_reads_an_ack_that_carries_a_binding() {
        // Le champ est ajouté : un agent antérieur doit continuer à lire l'accusé
        // de réception sans erreur, et un serveur antérieur à en produire un que
        // l'agent récent accepte.
        let ack: PushAck =
            serde_json::from_str(r#"{"target_id":7,"accepted":3,"interval_secs":30}"#)
                .expect("désérialisation");
        assert!(ack.agent_secret.is_none());
        assert!(!ack.bound);
        assert!(ack.disabled_modules.is_empty(), "rien de décoché chez un serveur ancien");
        assert_eq!(ack.relay, None, "un serveur ancien ne dit rien du relais");
        assert_eq!(ack.event_rules, None, "ni du journal d'événements");
        assert_eq!(ack.agent_update, None, "ni de mise à jour de l'agent");
        assert_eq!(ack.script_checks, None, "ni de contrôles personnalisés");

        let issued = PushAck {
            target_id: 7,
            accepted: 3,
            interval_secs: 30,
            registered: true,
            agent_secret: Some(format!("{AGENT_SECRET_PREFIX}abcdef")),
            bound: true,
            disabled_modules: Vec::new(),
            relay: None,
            event_rules: None,
            agent_update: None,
            logs: None,
            sentinel: None,
            script_checks: None,
        };
        let json = serde_json::to_string(&issued).expect("sérialisation");
        assert!(json.contains(AGENT_SECRET_PREFIX));
        // Le secret n'occupe la réponse qu'au moment où il est attribué.
        let plain = PushAck { agent_secret: None, ..issued.clone() };
        assert!(!serde_json::to_string(&plain).unwrap().contains("agent_secret"));
        assert_eq!(serde_json::from_str::<PushAck>(&json).unwrap(), issued);
    }

    #[test]
    fn the_two_secrets_of_the_agent_channel_never_look_alike() {
        // Un secret de liaison égaré dans un journal doit se distinguer d'un
        // jeton d'enregistrement au premier coup d'œil.
        assert_ne!(TOKEN_PREFIX, AGENT_SECRET_PREFIX);
        assert!(AGENT_SECRET_HEADER.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
    }

    #[test]
    fn the_machine_id_takes_precedence_over_the_hostname() {
        let identity = identity();
        assert_eq!(identity.key(), "9f4c…");
    }

    #[test]
    fn without_a_machine_id_the_key_falls_back_to_a_normalised_hostname() {
        let mut identity = identity();
        identity.machine_id = None;
        identity.hostname = "  NAS-Salon ".into();
        assert_eq!(identity.key(), "nas-salon");

        // Une chaîne vide ne doit pas passer pour un identifiant machine valide,
        // sans quoi toutes les machines mal configurées se partageraient une cible.
        identity.machine_id = Some("   ".into());
        assert_eq!(identity.key(), "nas-salon");
    }

    #[test]
    fn a_gateway_check_travels_with_the_identity_and_older_agents_omit_it() {
        let mut id = identity();
        let json = serde_json::to_value(&id).unwrap();
        assert!(json.get("relay_gateway_check").is_none(), "absent : rien n'est écrit");
        id.relay_gateway = Some(8443);
        id.relay_gateway_check = Some(GatewayCheck {
            address: "192.168.10.5:8443".into(),
            ok: false,
            error: Some("connection refused".into()),
            checked_at_ms: 1_700_000_000_000,
        });
        let json = serde_json::to_value(&id).unwrap();
        let back: AgentIdentity = serde_json::from_value(json).unwrap();
        assert_eq!(back, id);
        let older: RelaySetting = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(older.gateway_host, None);
    }

    #[test]
    fn the_gateway_state_says_what_was_bound_or_why_not() {
        let mut id = identity();
        assert!(serde_json::to_value(&id).unwrap().get("relay_gateway_state").is_none());
        id.relay_gateway_state = Some(GatewayState {
            wanted: "0.0.0.0:8443".into(),
            listen: None,
            error: Some("address already in use".into()),
            local: false,
            encrypted: true,
        });
        let json = serde_json::to_value(&id).unwrap();
        assert!(json["relay_gateway_state"].get("listen").is_none());
        let back: AgentIdentity = serde_json::from_value(json).unwrap();
        assert_eq!(back, id);
        // Un champ ajouté plus tard, ou retiré, ne casse pas la lecture.
        let minimal: GatewayState = serde_json::from_str(r#"{"wanted":"0.0.0.0:8443"}"#).unwrap();
        assert!(!minimal.local && !minimal.encrypted && minimal.listen.is_none());
    }

    #[test]
    fn an_acknowledgement_survives_a_round_trip() {
        let ack = PushAck {
            target_id: 7,
            accepted: 42,
            interval_secs: 30,
            registered: true,
            agent_secret: None,
            bound: true,
            disabled_modules: vec!["docker".into()],
            relay: Some(RelaySetting {
                enabled: true,
                site: Some("Lyon".into()),
                gateway_port: Some(8443),
                gateway_host: Some("192.168.10.5".into()),
            }),
            event_rules: Some(vec![EventLogRule {
                id: 4,
                channel: "Security".into(),
                provider: None,
                event_ids: vec![crate::EventIdRange { from: 4625, to: 4625 }],
                levels: Vec::new(),
                pattern: None,
                regex: false,
            }]),
            agent_update: None,
            logs: Some(LogsSetting { enabled: true, ..LogsSetting::default() }),
            sentinel: None,
            script_checks: Some(Vec::new()),
        };
        let decoded: PushAck =
            serde_json::from_str(&serde_json::to_string(&ack).unwrap()).expect("désérialisation");
        assert_eq!(decoded, ack);
    }
}
