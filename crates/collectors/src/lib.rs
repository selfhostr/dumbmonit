//! Collecteurs DumbMonit, partagés entre le serveur et l'agent relais.
//!
//! Ajouter une intégration se résume à implémenter [`Collector`] et à l'enregistrer
//! dans un [`Registry`] : le planificateur, l'API et l'agent n'ont pas connaissance
//! des types concrets. Les collecteurs qui vivent ici sont ceux qui interrogent un
//! équipement *par le réseau* et peuvent donc tourner aussi bien sur le serveur que
//! sur un agent relais posé dans un autre site. Le collecteur « agent » (fraîcheur
//! des mesures poussées) reste côté serveur : il lit la base.

pub mod activedirectory;
pub mod adguard;
pub mod apache;
pub mod api_options;
pub mod arubacentral;
pub mod aws;
pub mod azure;
pub mod blacklist;
pub mod caddy;
pub mod catalog;
pub mod ceph;
pub mod client_devices;
pub mod cloud;
pub mod cloudflare;
pub mod crowdsec;
pub mod domain;
pub mod dummy;
pub mod duplicati;
pub mod elasticsearch;
pub mod entra;
pub mod fortigate;
pub mod gcp;
pub mod hetzner;
pub mod homeassistant;
pub mod http;
pub mod ifaddr;
pub mod influxdb;
pub mod infomaniak;
pub mod ipmi;
pub mod kafka;
pub mod kopia;
pub mod kubernetes;
pub mod log_gate;
pub mod m365;
pub mod mdaemon;
pub mod mikrotik;
pub mod minio;
pub mod mongodb;
pub mod mssql;
pub mod netconfig;
pub mod netscan;
pub mod nginx;
pub mod npm;
pub mod nut;
pub mod nutanix;
pub mod observability;
pub mod omada;
pub mod openvpn;
pub mod opnsense;
pub mod oracle;
pub mod outbound;
pub mod ovh;
pub mod page_text;
pub mod pbs;
pub mod pdm;
pub mod pfsense;
pub mod pihole;
pub mod pmg;
pub mod prometheus;
pub mod proxmox;
pub mod qnap;
pub mod rabbitmq;
pub mod redfish;
pub mod redis;
pub mod rest;
pub mod selfhosted;
pub mod snmp;
pub(crate) mod socket;
pub mod sophos;
pub mod switch_ports;
pub mod synology;
pub mod tailscale;
pub mod traefik;
pub mod truenas;
pub mod unifi;
pub mod unraid;
pub mod uptime;
pub mod veeam;
pub mod vsphere;
pub mod winrm;
pub mod xcpng;
pub mod yaml;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use dumbmonit_proto::{
    Collector, Measures, MetricKind, ProbeError, Sample, Target, apply_identity,
};

/// Marge laissée à une sonde pour écrire son verdict après son propre délai.
const PROBE_TIMEOUT_MARGIN: Duration = Duration::from_secs(2);

/// Type du scénario de navigateur, collecteur du serveur (`crates/server/src/browser`)
/// dont le délai dépasse celui des sondes (voir [`Registry::deadline_for`]).
const BROWSER_KIND: &str = "browser";

/// Types autrefois compilés, devenus des paquets communautaires du même nom
/// (`packs/<id>` du dépôt) : leurs cibles prennent le type `pack.<id>`.
pub const MOVED_TO_PACKS: &[&str] = &["meraki", "paloalto", "sonicwall", "unifiprotect"];

/// Ce qu'il faut dire d'une cible dont le type n'a pas de collecteur parce qu'il
/// vient d'un paquet communautaire absent : lequel installer. `None` pour tout
/// autre type inconnu.
///
/// `pack.` est le préfixe des types de paquets (`dumbmonit_pack::KIND_PREFIX`,
/// crate qui dépend de celle-ci).
pub fn pack_to_install(kind: &str) -> Option<String> {
    if let Some(id) = kind.strip_prefix("pack.") {
        return Some(format!(
            "Install the community pack \"{id}\" (Settings → Integration packs; the file is \
             packs/{id}/pack.yaml in the DumbMonit repository): this device is probed again \
             as soon as it is installed."
        ));
    }
    MOVED_TO_PACKS.contains(&kind).then(|| {
        format!(
            "The \"{kind}\" type now ships as the community pack \"{kind}\": install it \
             (Settings → Integration packs; the file is packs/{kind}/pack.yaml in the DumbMonit \
             repository), then add this device again with that type."
        )
    })
}

pub use activedirectory::ActiveDirectoryCollector;
pub use adguard::AdguardCollector;
pub use apache::ApacheCollector;
pub use arubacentral::ArubaCentralCollector;
pub use aws::AwsCollector;
pub use azure::AzureCollector;
pub use blacklist::{IpBlacklistCollector, MailBlacklistCollector};
pub use caddy::CaddyCollector;
pub use ceph::CephCollector;
pub use cloudflare::CloudflareCollector;
pub use crowdsec::CrowdsecCollector;
pub use domain::DomainCollector;
pub use dummy::DummyCollector;
pub use duplicati::DuplicatiCollector;
pub use elasticsearch::ElasticsearchCollector;
pub use entra::EntraCollector;
pub use fortigate::FortigateCollector;
pub use gcp::GcpCollector;
pub use hetzner::HetznerCollector;
pub use homeassistant::HomeAssistantCollector;
pub use influxdb::InfluxdbCollector;
pub use infomaniak::InfomaniakCollector;
pub use ipmi::IpmiCollector;
pub use kafka::KafkaCollector;
pub use kopia::KopiaCollector;
pub use kubernetes::KubernetesCollector;
pub use m365::M365Collector;
pub use mdaemon::{MdaemonCollector, SecurityGatewayCollector};
pub use mikrotik::MikrotikCollector;
pub use minio::MinioCollector;
pub use mongodb::MongodbCollector;
pub use mssql::MssqlCollector;
pub use nginx::NginxCollector;
pub use npm::NpmCollector;
pub use nut::NutCollector;
pub use nutanix::NutanixCollector;
pub use observability::{GraylogCollector, LokiCollector, VictoriaCollector};
pub use omada::OmadaCollector;
pub use openvpn::OpenvpnCollector;
pub use opnsense::OpnsenseCollector;
pub use oracle::OracleCollector;
pub use ovh::OvhCollector;
pub use pbs::PbsCollector;
pub use pdm::PdmCollector;
pub use pfsense::PfsenseCollector;
pub use pihole::PiholeCollector;
pub use pmg::PmgCollector;
pub use prometheus::PrometheusCollector;
pub use proxmox::ProxmoxCollector;
pub use qnap::QnapCollector;
pub use rabbitmq::RabbitmqCollector;
pub use redfish::RedfishCollector;
pub use redis::RedisCollector;
pub use selfhosted::{
    ArrCollector, AuthentikCollector, ForgejoCollector, FrigateCollector, GitlabCollector,
    ImmichCollector, JellyfinCollector, KeycloakCollector, MailcowCollector, NextcloudCollector,
    PaperlessCollector, PapraCollector, PlexCollector, QbittorrentCollector, VaultwardenCollector,
};
pub use snmp::SnmpCollector;
pub use socket::DEFAULT_TIMEOUT as SOCKET_DEFAULT_TIMEOUT;
pub use sophos::SophosCollector;
pub use synology::SynologyCollector;
pub use tailscale::TailscaleCollector;
pub use traefik::TraefikCollector;
pub use truenas::TruenasCollector;
pub use unifi::UnifiCollector;
pub use unraid::UnraidCollector;
pub use uptime::{
    DnsCollector, GameServerCollector, GrpcCollector, HttpCollector, HttpStepsCollector,
    ImapCollector, MqttCollector, MysqlCollector, NtpCollector, PingCollector, Pop3Collector,
    PostgresCollector, ProviderCollector, RadiusCollector, SmtpCollector, SnmpOidCollector,
    SshCollector, TcpCollector, TlsCollector, UdpCollector, WebsocketCollector,
};
pub use veeam::VeeamCollector;
pub use vsphere::VsphereCollector;
pub use winrm::WinrmCollector;
pub use winrm::hyperv::HypervCollector;
pub use xcpng::XcpngCollector;

/// Les collecteurs connus, par type de cible.
///
/// Deux étages : les collecteurs compilés, enregistrés au démarrage et figés
/// ensuite, et ceux qui naissent à l'exécution (paquets d'intégration), qu'une
/// installation ajoute et qu'une désinstallation retire sans redémarrage. Le
/// second étage est partagé entre les clones du registre : l'état du serveur en
/// garde un, l'API d'installation agit sur le même.
#[derive(Clone, Default)]
pub struct Registry {
    /// Clé possédée : un type peut naître à l'exécution (paquet d'intégration).
    collectors: HashMap<Arc<str>, Arc<dyn Collector>>,
    runtime: Arc<RwLock<Table>>,
    /// Les options de chaque type compilé : les clés de `Target::tags` que son
    /// collecteur lit comme des réglages, et qui ne sont donc pas recopiées en
    /// étiquettes. Un type né à l'exécution déclare les siennes lui-même
    /// (`Collector::description`).
    options: HashMap<Arc<str>, Arc<[String]>>,
}

/// Type de cible → collecteur.
type Table = HashMap<Arc<str>, Arc<dyn Collector>>;

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registre des collecteurs réseau, tel qu'un agent relais l'utilise : tout ce
    /// qui interroge un équipement à distance, sans le collecteur de démonstration
    /// ni celui des agents (qui lisent la base du serveur).
    pub fn remote(request_timeout: Duration) -> Self {
        let mut registry = Self::new();
        registry.register(Arc::new(SnmpCollector::new().with_probe_budget(request_timeout)));
        registry.register(Arc::new(ProxmoxCollector::new()));
        registry.register(Arc::new(PbsCollector::new()));
        registry.register(Arc::new(PmgCollector::new()));
        registry.register(Arc::new(PdmCollector::new()));
        registry.register(Arc::new(SynologyCollector::new()));
        registry.register(Arc::new(OpnsenseCollector::new()));
        registry.register(Arc::new(TruenasCollector::new()));
        registry.register(Arc::new(RedfishCollector::new()));
        registry.register(Arc::new(VictoriaCollector::metrics()));
        registry.register(Arc::new(VictoriaCollector::logs()));
        registry.register(Arc::new(LokiCollector::new()));
        registry.register(Arc::new(GraylogCollector::new()));
        registry.register(Arc::new(MdaemonCollector::new()));
        registry.register(Arc::new(SecurityGatewayCollector::new()));
        registry.register(Arc::new(NextcloudCollector::new()));
        registry.register(Arc::new(ImmichCollector::new()));
        registry.register(Arc::new(PaperlessCollector::new()));
        registry.register(Arc::new(PapraCollector::new()));
        registry.register(Arc::new(JellyfinCollector::new()));
        registry.register(Arc::new(PlexCollector::new()));
        registry.register(Arc::new(GitlabCollector::new()));
        registry.register(Arc::new(ForgejoCollector::new()));
        registry.register(Arc::new(ArrCollector::sonarr()));
        registry.register(Arc::new(ArrCollector::radarr()));
        registry.register(Arc::new(ArrCollector::lidarr()));
        registry.register(Arc::new(ArrCollector::prowlarr()));
        registry.register(Arc::new(QbittorrentCollector::new()));
        registry.register(Arc::new(FrigateCollector::new()));
        registry.register(Arc::new(KeycloakCollector::new()));
        registry.register(Arc::new(AuthentikCollector::new()));
        registry.register(Arc::new(VaultwardenCollector::new()));
        registry.register(Arc::new(MailcowCollector::new()));
        registry.register(Arc::new(PiholeCollector::new()));
        registry.register(Arc::new(AdguardCollector::new()));
        registry.register(Arc::new(NutCollector::new()));
        registry.register(Arc::new(MikrotikCollector::new()));
        registry.register(Arc::new(VsphereCollector::new()));
        registry.register(Arc::new(XcpngCollector::new()));
        registry.register(Arc::new(NutanixCollector::new()));
        registry.register(Arc::new(HomeAssistantCollector::new()));
        registry.register(Arc::new(UnifiCollector::new()));
        registry.register(Arc::new(RedisCollector::new()));
        registry.register(Arc::new(MongodbCollector::new()));
        registry.register(Arc::new(RabbitmqCollector::new()));
        registry.register(Arc::new(MssqlCollector::new()));
        registry.register(Arc::new(OracleCollector::new()));
        registry.register(Arc::new(ElasticsearchCollector::new()));
        registry.register(Arc::new(InfluxdbCollector::new()));
        registry.register(Arc::new(KafkaCollector::new()));
        registry.register(Arc::new(CrowdsecCollector::new()));
        registry.register(Arc::new(TraefikCollector::new()));
        registry.register(Arc::new(CaddyCollector::new()));
        registry.register(Arc::new(PrometheusCollector::new()));
        registry.register(Arc::new(NpmCollector::new()));
        registry.register(Arc::new(DomainCollector::new()));
        registry.register(Arc::new(MailBlacklistCollector::new()));
        registry.register(Arc::new(IpBlacklistCollector::new()));
        registry.register(Arc::new(KubernetesCollector::new()));
        registry.register(Arc::new(ActiveDirectoryCollector::new()));
        registry.register(Arc::new(PfsenseCollector::new()));
        registry.register(Arc::new(UnraidCollector::new()));
        registry.register(Arc::new(VeeamCollector::new()));
        registry.register(Arc::new(M365Collector::new()));
        registry.register(Arc::new(EntraCollector::new()));
        registry.register(Arc::new(AzureCollector::new()));
        registry.register(Arc::new(AwsCollector::new()));
        registry.register(Arc::new(GcpCollector::new()));
        registry.register(Arc::new(IpmiCollector::new()));
        registry.register(Arc::new(CloudflareCollector::new()));
        registry.register(Arc::new(HetznerCollector::new()));
        registry.register(Arc::new(OvhCollector::new()));
        registry.register(Arc::new(InfomaniakCollector::new()));
        registry.register(Arc::new(WinrmCollector::new()));
        registry.register(Arc::new(HypervCollector::new()));
        registry.register(Arc::new(KopiaCollector::new()));
        registry.register(Arc::new(DuplicatiCollector::new()));
        registry.register(Arc::new(TailscaleCollector::new()));
        registry.register(Arc::new(ArubaCentralCollector::new()));
        registry.register(Arc::new(FortigateCollector::new()));
        registry.register(Arc::new(SophosCollector::new()));
        registry.register(Arc::new(OmadaCollector::new()));
        registry.register(Arc::new(QnapCollector::new()));
        registry.register(Arc::new(CephCollector::new()));
        registry.register(Arc::new(MinioCollector::new()));
        registry.register(Arc::new(HttpCollector::new()));
        registry.register(Arc::new(HttpStepsCollector::new()));
        registry.register(Arc::new(TcpCollector::new()));
        registry.register(Arc::new(DnsCollector::new()));
        registry.register(Arc::new(PingCollector::new()));
        registry.register(Arc::new(TlsCollector::new()));
        registry.register(Arc::new(ProviderCollector::new()));
        registry.register(Arc::new(SmtpCollector::new()));
        registry.register(Arc::new(PostgresCollector::new()));
        registry.register(Arc::new(MysqlCollector::new()));
        registry.register(Arc::new(MqttCollector::new()));
        registry.register(Arc::new(WebsocketCollector::new()));
        registry.register(Arc::new(NtpCollector::new()));
        registry.register(Arc::new(UdpCollector::new()));
        registry.register(Arc::new(SshCollector::new()));
        registry.register(Arc::new(ImapCollector::new()));
        registry.register(Arc::new(Pop3Collector::new()));
        registry.register(Arc::new(NginxCollector::new()));
        registry.register(Arc::new(OpenvpnCollector::new()));
        registry.register(Arc::new(ApacheCollector::new()));
        registry.register(Arc::new(SnmpOidCollector::new()));
        registry.register(Arc::new(RadiusCollector::new()));
        registry.register(Arc::new(GrpcCollector::new()));
        registry.register(Arc::new(GameServerCollector::new()));
        registry
    }

    /// Déclare les options d'un type compilé (voir [`Registry::base_labels`]).
    pub fn set_options(&mut self, kind: &str, keys: impl IntoIterator<Item = String>) {
        self.options.insert(Arc::from(kind), keys.into_iter().collect());
    }

    /// Les étiquettes d'identité d'une cible, sans les options de son type : un
    /// port, `insecure_tls` ou un certificat d'autorité sont des réglages, pas
    /// des étiquettes, et ne doivent pas se répéter sur chaque série.
    pub fn base_labels(&self, target: &Target) -> BTreeMap<String, String> {
        if let Some(keys) = self.options.get(target.kind.as_str()) {
            return target.base_labels_except(|key| keys.iter().any(|k| k.as_str() == key));
        }
        let declared = self.runtime_read().get(target.kind.as_str()).and_then(|c| c.description());
        let Some(description) = declared else {
            return target.base_labels();
        };
        target.base_labels_except(|key| description.options.iter().any(|o| &*o.key == key))
    }

    pub fn register(&mut self, collector: Arc<dyn Collector>) -> &mut Self {
        self.collectors.insert(Arc::from(collector.kind()), collector);
        self
    }

    /// Ajoute ou remplace un collecteur défini à l'exécution.
    ///
    /// Un type compilé n'est jamais remplacé : un paquet ne peut pas changer en
    /// silence ce que collecte un type livré.
    pub fn register_runtime(&self, collector: Arc<dyn Collector>) -> Result<(), String> {
        let kind: Arc<str> = Arc::from(collector.kind());
        if self.collectors.contains_key(&kind) {
            return Err(format!("\"{kind}\" is a built-in monitor type"));
        }
        self.runtime_write().insert(kind, collector);
        Ok(())
    }

    /// Retire un collecteur défini à l'exécution ; vrai s'il était enregistré.
    pub fn unregister_runtime(&self, kind: &str) -> bool {
        self.runtime_write().remove(kind).is_some()
    }

    /// Les types définis à l'exécution, triés.
    pub fn runtime_kinds(&self) -> Vec<Arc<str>> {
        let mut kinds: Vec<_> = self.runtime_read().keys().cloned().collect();
        kinds.sort_unstable();
        kinds
    }

    pub fn get(&self, kind: &str) -> Option<Arc<dyn Collector>> {
        match self.collectors.get(kind) {
            Some(collector) => Some(collector.clone()),
            None => self.runtime_read().get(kind).cloned(),
        }
    }

    /// Familles de mesures et vues du type `kind` : celles que son collecteur
    /// déclare lui-même (les profils SNMP chargés), sinon celles du catalogue
    /// embarqué (`catalog/`). `None` : l'interface garde son rendu générique.
    pub fn measures(&self, kind: &str) -> Option<Measures> {
        self.get(kind)
            .and_then(|collector| collector.measures(kind))
            .or_else(|| embedded_measures(kind))
    }

    pub fn kinds(&self) -> Vec<Arc<str>> {
        let mut kinds: Vec<_> = self.collectors.keys().cloned().collect();
        kinds.extend(self.runtime_read().keys().cloned());
        kinds.sort_unstable();
        kinds
    }

    /// Les empreintes de découverte de tous les collecteurs enregistrés, plus
    /// les empreintes génériques (SSH, HTTP, SNMP, ports typiques). C'est ce que
    /// le moteur [`netscan`] évalue : aucun produit n'est connu ailleurs.
    pub fn fingerprints(&self) -> Vec<dumbmonit_proto::Fingerprint> {
        let mut all = netscan::all_fingerprints();
        for collector in self.collectors.values() {
            all.extend(collector.fingerprints());
        }
        for collector in self.runtime_read().values() {
            all.extend(collector.fingerprints());
        }
        all
    }

    // Un verrou empoisonné ne protège qu'une table de pointeurs, toujours
    // cohérente entre deux instructions : on la reprend telle quelle.
    fn runtime_read(&self) -> std::sync::RwLockReadGuard<'_, Table> {
        self.runtime.read().unwrap_or_else(|poison| poison.into_inner())
    }

    fn runtime_write(&self) -> std::sync::RwLockWriteGuard<'_, Table> {
        self.runtime.write().unwrap_or_else(|poison| poison.into_inner())
    }

    /// Fiche d'inventaire d'une cible (voir [`Collector::inventory`]), avec le
    /// même délai maximal que [`Registry::probe`].
    pub async fn inventory(
        &self,
        target: &Target,
        timeout: Duration,
    ) -> Result<Vec<dumbmonit_proto::InventoryFact>, ProbeError> {
        let collector = self.get(&target.kind).ok_or_else(|| {
            ProbeError::Config(format!("no collector for type \"{}\"", target.kind))
        })?;
        let timeout = Self::deadline_for(target, timeout);
        tokio::time::timeout(timeout, collector.inventory(target))
            .await
            .map_err(|_| ProbeError::Timeout(timeout))?
    }

    /// Vrai si le type `kind` sait lire une fiche d'inventaire
    /// ([`Collector::has_inventory`]).
    pub fn has_inventory(&self, kind: &str) -> bool {
        self.get(kind).is_some_and(|collector| collector.has_inventory())
    }

    /// Identifie une cible et propose le profil de collecte adapté.
    ///
    /// Même contrat que [`Registry::probe`] : le délai maximal est appliqué ici, pas
    /// dans les collecteurs.
    pub async fn discover(
        &self,
        target: &Target,
        timeout: Duration,
    ) -> Result<Option<String>, ProbeError> {
        let collector = self.get(&target.kind).ok_or_else(|| {
            ProbeError::Config(format!("no collector for type \"{}\"", target.kind))
        })?;

        tokio::time::timeout(timeout, collector.discover(target))
            .await
            .map_err(|_| ProbeError::Timeout(timeout))?
    }

    /// Délai réellement appliqué à une cible : le délai global, relevé si la cible
    /// déclare son propre `timeout_seconds` plus long (plus une marge).
    ///
    /// Sans cela, une sonde de disponibilité réglée à 30 s serait coupée par le
    /// registre à 10 s : `Timeout`, aucun `probe_success = 0`, et l'équipement passe
    /// pour « injoignable » au lieu d'être signalé en panne de service. Une valeur
    /// absente, illisible ou hors de 1..=60 est ignorée (le collecteur la refusera).
    ///
    /// Le scénario de navigateur (`browser`, collecteur du serveur) fait
    /// exception : 60 s par défaut, 120 s au plus, le temps d'un vrai parcours.
    pub fn deadline_for(target: &Target, timeout: Duration) -> Duration {
        let (max, default) = if target.kind == BROWSER_KIND { (120, Some(60)) } else { (60, None) };
        let own = target
            .tags
            .get("timeout_seconds")
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|seconds| (1..=max).contains(seconds))
            .or(default)
            .map(|seconds| Duration::from_secs(seconds) + PROBE_TIMEOUT_MARGIN);
        own.map_or(timeout, |own| own.max(timeout))
    }

    /// Interroge une cible avec le collecteur correspondant à son type, en
    /// appliquant le délai maximal et les étiquettes d'identité de la cible.
    ///
    /// C'est le seul chemin d'interrogation : les collecteurs ne peuvent donc ni
    /// oublier les étiquettes de base, ni s'affranchir du délai maximal.
    pub async fn probe(
        &self,
        target: &Target,
        timeout: Duration,
    ) -> Result<Vec<Sample>, ProbeError> {
        let collector = self.get(&target.kind).ok_or_else(|| {
            ProbeError::Config(pack_to_install(&target.kind).unwrap_or_else(|| {
                format!(
                    "no collector for type \"{}\" (available: {})",
                    target.kind,
                    self.kinds().join(", ")
                )
            }))
        })?;

        let timeout = Self::deadline_for(target, timeout);
        // Tunnel SSH (`uptime::tunnel`) : la sonde voit une copie de la cible qui
        // vise l'écouteur local, ouvert le temps de la mesure. Le délai couvre
        // l'ouverture du tunnel et la sonde ensemble.
        let started = std::time::Instant::now();
        let routed = match uptime::tunnel::spec(target)? {
            None => None,
            Some(spec) => Some(
                tokio::time::timeout(timeout, uptime::tunnel::route(target, &spec, timeout))
                    .await
                    .map_err(|_| ProbeError::Timeout(timeout))??,
            ),
        };
        let probed = routed.as_ref().map_or(target, |(routed, _, _)| routed);
        let remaining = timeout.saturating_sub(started.elapsed());
        let mut samples = tokio::time::timeout(remaining, collector.probe(probed))
            .await
            .map_err(|_| ProbeError::Timeout(timeout))??;
        if let Some((_, _, relabel)) = &routed {
            relabel.apply(&mut samples);
        }
        drop(routed);

        // Témoin de disponibilité, posé ici et non dans les collecteurs : c'est la
        // seule façon qu'il existe pour *toutes* les cibles, quel que soit le type,
        // et donc que l'alerte « équipement injoignable » fonctionne partout.
        //
        // Rien n'est écrit en cas d'échec : la série s'interrompt, et c'est cette
        // interruption que la règle détecte. Émettre `up 0` demanderait de pouvoir
        // écrire depuis un chemin d'erreur qui, lui, ne produit aucun échantillon.
        samples.push(Sample::new(
            "up",
            1.0,
            MetricKind::Gauge,
            chrono::Utc::now().timestamp_millis(),
        ));

        // Les étiquettes d'identité priment sur celles du collecteur ; une
        // étiquette homonyme est gardée sous `exported_<nom>` (`apply_identity`).
        let base_labels = self.base_labels(target);
        for sample in &mut samples {
            apply_identity(&base_labels, &mut sample.labels);
        }
        Ok(samples)
    }
}

/// Le catalogue embarqué (`catalog/`), quand le paquet est construit avec.
#[cfg(feature = "catalog")]
fn embedded_measures(kind: &str) -> Option<Measures> {
    catalog::embedded(kind)
}

/// Sans la fonctionnalité `catalog` (l'agent relais) : aucune vue déclarée.
#[cfg(not(feature = "catalog"))]
fn embedded_measures(_kind: &str) -> Option<Measures> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un collecteur qui dort plus longtemps que le délai global.
    struct Lent;

    #[async_trait::async_trait]
    impl Collector for Lent {
        fn kind(&self) -> &str {
            "lent"
        }

        async fn probe(&self, _target: &Target) -> Result<Vec<Sample>, ProbeError> {
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok(Vec::new())
        }
    }

    fn cible_lente() -> Target {
        Target {
            id: 1,
            name: "lent".into(),
            address: "x".into(),
            kind: "lent".into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: Default::default(),
            credential: dumbmonit_proto::Credential::None,
            group_name: String::new(),
            position: 0,
        }
    }

    // Horloge de tokio arrêtée : la sonde (300 ms) et les délais (100 ms, 1 s)
    // se départagent sur le temps simulé, pas sur la charge de la machine.
    #[tokio::test(start_paused = true)]
    async fn le_delai_propre_a_la_cible_releve_celui_du_registre() {
        let mut registry = Registry::new();
        registry.register(Arc::new(Lent));
        let mut cible = cible_lente();
        // Sans réglage : le délai global (100 ms) coupe la sonde.
        let error = registry.probe(&cible, Duration::from_millis(100)).await.unwrap_err();
        assert!(matches!(error, ProbeError::Timeout(_)));
        // Avec `timeout_seconds` : la sonde va au bout.
        cible.tags.insert("timeout_seconds".into(), "1".into());
        registry.probe(&cible, Duration::from_millis(100)).await.expect("sonde terminée");
    }

    #[tokio::test]
    async fn un_paquet_absent_dit_lequel_installer() {
        let registry = Registry::new();
        let mut cible = cible_lente();
        cible.kind = "pack.meraki".into();
        let error = registry.probe(&cible, Duration::from_secs(1)).await.unwrap_err();
        assert!(matches!(error, ProbeError::Config(_)), "{error:?}");
        assert!(error.to_string().contains("Install the community pack \"meraki\""), "{error}");
        // Un ancien type compilé devenu paquet le dit aussi.
        cible.kind = "paloalto".into();
        let error = registry.probe(&cible, Duration::from_secs(1)).await.unwrap_err();
        assert!(error.to_string().contains("community pack \"paloalto\""), "{error}");
        // Un type simplement inconnu garde le message d'origine.
        cible.kind = "nope".into();
        let error = registry.probe(&cible, Duration::from_secs(1)).await.unwrap_err();
        assert!(error.to_string().contains("no collector for type \"nope\""), "{error}");
    }

    #[test]
    fn le_delai_de_cible_hors_bornes_est_ignore() {
        let mut cible = cible_lente();
        let base = Duration::from_secs(10);
        assert_eq!(Registry::deadline_for(&cible, base), base);
        for raw in ["600", "0", "abc", "5"] {
            cible.tags.insert("timeout_seconds".into(), raw.into());
            assert_eq!(Registry::deadline_for(&cible, base), base, "{raw}");
        }
        cible.tags.insert("timeout_seconds".into(), "30".into());
        assert_eq!(Registry::deadline_for(&cible, base), Duration::from_secs(32));
        // Le scénario de navigateur : 60 s sans réglage, jusqu'à 120 s.
        cible.kind = BROWSER_KIND.into();
        cible.tags.remove("timeout_seconds");
        assert_eq!(Registry::deadline_for(&cible, base), Duration::from_secs(62));
        cible.tags.insert("timeout_seconds".into(), "120".into());
        assert_eq!(Registry::deadline_for(&cible, base), Duration::from_secs(122));
    }

    /// Un collecteur dont le type est choisi à l'exécution.
    struct Runtime(String);

    #[async_trait::async_trait]
    impl Collector for Runtime {
        fn kind(&self) -> &str {
            &self.0
        }

        async fn probe(&self, _target: &Target) -> Result<Vec<Sample>, ProbeError> {
            Ok(Vec::new())
        }
    }

    /// Un collecteur qui pose sa propre étiquette `host`, comme NPM ou vSphere.
    struct ParHote;

    #[async_trait::async_trait]
    impl Collector for ParHote {
        fn kind(&self) -> &str {
            "parhote"
        }

        async fn probe(&self, _target: &Target) -> Result<Vec<Sample>, ProbeError> {
            Ok(vec![
                Sample::new("x", 1.0, MetricKind::Gauge, 0).with_label("host", "a.lab"),
                Sample::new("x", 0.0, MetricKind::Gauge, 0).with_label("host", "b.lab"),
            ])
        }
    }

    /// Rapports npm, vcsim, unifi, k3s : les séries par hôte ne se confondent
    /// plus, et les options du type ne deviennent pas des étiquettes.
    #[tokio::test]
    async fn les_etiquettes_du_collecteur_survivent_et_les_options_restent_des_reglages() {
        let mut registry = Registry::new();
        registry.register(Arc::new(ParHote));
        registry.set_options("parhote", ["port".to_string(), "insecure_tls".to_string()]);
        let target = Target {
            id: 52,
            name: "lab-npm".into(),
            address: "npm.lan:81".into(),
            kind: "parhote".into(),
            profile_id: None,
            parent_id: None,
            interval: Duration::from_secs(60),
            enabled: true,
            tags: [("port", "81"), ("insecure_tls", "true"), ("site", "cave")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            credential: dumbmonit_proto::Credential::None,
            group_name: String::new(),
            position: 0,
        };

        let samples = registry.probe(&target, Duration::from_secs(5)).await.unwrap();
        let hosts: Vec<_> = samples
            .iter()
            .filter(|s| s.metric == "x")
            .map(|s| s.labels["exported_host"].as_str())
            .collect();
        assert_eq!(hosts, ["a.lab", "b.lab"]);
        for sample in &samples {
            assert_eq!(sample.labels["host"], "lab-npm");
            assert_eq!(sample.labels["target"], "52");
            assert_eq!(sample.labels["tag_site"], "cave");
            assert!(!sample.labels.contains_key("tag_port"));
            assert!(!sample.labels.contains_key("tag_insecure_tls"));
        }
    }

    #[test]
    fn un_type_ne_a_lexecution_sajoute_et_se_retire_sans_toucher_aux_types_compiles() {
        let mut registry = Registry::new();
        registry.register(Arc::new(DummyCollector));
        let shared = registry.clone();

        shared.register_runtime(Arc::new(Runtime("pack.demo".into()))).unwrap();
        assert!(registry.get("pack.demo").is_some(), "l'étage d'exécution est partagé");
        assert_eq!(registry.kinds().len(), 2);
        assert_eq!(registry.runtime_kinds(), [Arc::from("pack.demo")]);

        let builtin = DummyCollector.kind().to_string();
        assert!(shared.register_runtime(Arc::new(Runtime(builtin.clone()))).is_err());
        assert!(registry.get(&builtin).is_some());

        assert!(shared.unregister_runtime("pack.demo"));
        assert!(!shared.unregister_runtime("pack.demo"));
        assert!(registry.get("pack.demo").is_none());
    }
}
