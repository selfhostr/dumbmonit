use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::auth::ldap::LdapEnv;
use crate::auth::oidc::OidcEnv;

/// Configuration du serveur, entièrement pilotée par variables d'environnement —
/// c'est ce qui rend le déploiement Docker trivial : pas de fichier à monter.
#[derive(Debug, Clone)]
pub struct Config {
    /// Adresse d'écoute de l'API et de l'interface web.
    pub bind: SocketAddr,
    /// Répertoire persistant : base SQLite et clé de chiffrement.
    pub data_dir: PathBuf,
    /// URL de base d'une instance VictoriaMetrics externe (`DUMBMONIT_VM_URL`).
    ///
    /// `None` : le serveur lance lui-même le binaire VictoriaMetrics embarqué dans
    /// l'image et le pilote comme un processus enfant (voir [`crate::tsdb::embedded`]).
    pub victoria_url: Option<String>,
    /// Chemin du binaire VictoriaMetrics utilisé en mode embarqué.
    pub vm_binary: PathBuf,
    /// Adresse d'écoute HTTP du VictoriaMetrics embarqué. Sur la boucle locale par
    /// défaut : rien d'autre que ce serveur n'a à lui parler. L'overlay de
    /// développement l'ouvre sur `0.0.0.0` pour interroger MetricsQL à la main.
    pub vm_listen: String,
    /// Durée de rétention des séries du VictoriaMetrics embarqué, dans la syntaxe
    /// de son option `-retentionPeriod` (`12` = douze mois, `30d`, `2y`).
    pub vm_retention: String,
    /// Budget mémoire des caches du VictoriaMetrics embarqué (`-memory.allowedBytes`) :
    /// `auto` (défaut) tant que le démarrage ne l'a pas déduit de la taille du parc.
    pub vm_memory: String,
    /// `GOMEMLIMIT` du VictoriaMetrics principal (voir `tsdb::sizing`) ; fixé au
    /// démarrage une fois le parc compté.
    pub vm_go_limit: Option<u64>,
    /// Idem pour le long terme.
    pub vm_long_go_limit: Option<u64>,
    /// Vrai si `DUMBMONIT_VM_RETENTION` est donnée : l'interface dit alors d'où
    /// vient la valeur tant qu'aucun réglage ne la remplace.
    pub vm_retention_from_env: bool,
    /// Idem pour `DUMBMONIT_VM_LONG_RETENTION`.
    pub vm_long_retention_from_env: bool,
    /// URL d'un VictoriaMetrics externe pour l'historique long terme
    /// (`DUMBMONIT_VM_LONG_URL`). `None` : un second processus embarqué, sous
    /// `/data/vm-long`, quand le premier l'est aussi.
    pub vm_long_url: Option<String>,
    /// Adresse d'écoute du VictoriaMetrics long terme embarqué.
    pub vm_long_listen: String,
    /// Rétention par défaut de l'historique long terme, avant tout réglage fait
    /// dans l'interface (même syntaxe que `vm_retention`).
    pub vm_long_retention: String,
    /// Budget mémoire du VictoriaMetrics long terme : il ne reçoit qu'un point
    /// toutes les cinq minutes par série, de petits caches suffisent.
    pub vm_long_memory: String,
    /// Binaire VictoriaLogs embarqué (`DUMBMONIT_VLOGS_BINARY`).
    pub vlogs_binary: PathBuf,
    /// Adresse d'écoute du VictoriaLogs embarqué.
    pub vlogs_listen: String,
    /// Budget mémoire du VictoriaLogs embarqué.
    pub vlogs_memory: String,
    /// Secret d'instance, fourni par l'environnement ou lu depuis `data_dir`.
    /// `None` ici signifie « à charger ou générer au démarrage ».
    pub secret: Option<String>,
    /// Nombre maximal d'interrogations simultanées, tous collecteurs confondus.
    pub max_concurrent_probes: usize,
    /// Délai au-delà duquel une interrogation est abandonnée.
    pub probe_timeout: Duration,
    /// Période de vidage du tampon d'écriture vers VictoriaMetrics.
    pub write_flush_interval: Duration,
    /// Taille de lot qui déclenche un envoi immédiat vers VictoriaMetrics, sans
    /// attendre l'échéance.
    pub write_flush_size: usize,
    /// Threads de travail du runtime Tokio.
    ///
    /// Tokio en crée un par cœur par défaut : sur un NAS à seize cœurs, ce sont
    /// seize piles et seize files locales pour un serveur qui passe l'essentiel de
    /// son temps à attendre le réseau. Quatre suffisent largement à un homelab ;
    /// la valeur reste réglable pour une instance qui interroge des centaines de
    /// cibles.
    pub workers: usize,
    /// Nombre maximal de connexions à la base ouvertes en parallèle.
    ///
    /// Sur SQLite, chaque connexion coûte un thread `sqlx` et son cache de pages :
    /// quatre suffisent à l'interface et au planificateur d'un homelab, la base ne
    /// servant qu'à la configuration et aux états d'alerte. Sur PostgreSQL, dix
    /// par défaut : chaque requête y coûte un aller-retour réseau.
    pub db_pool_size: u32,
    /// Base PostgreSQL (`DUMBMONIT_DATABASE_URL`, `postgres://…`). `None` : le
    /// fichier SQLite de `data_dir`, comme toujours. Contient parfois un mot de
    /// passe : jamais affichée telle quelle.
    pub database_url: Option<String>,
    /// Répertoire des binaires de l'agent servis sous `/download/`.
    ///
    /// Rempli à la construction de l'image ; s'il est vide ou absent, la commande
    /// d'installation échoue proprement avec un 404, sans empêcher le serveur de
    /// tourner.
    pub agent_dir: PathBuf,
    /// Réinitialisation des comptes demandée par l'environnement.
    ///
    /// Le seul moyen de reprendre la main sur une instance dont plus personne n'a
    /// le mot de passe : il n'y a pas de courriel de récupération. Le serveur
    /// efface tous les comptes et toutes les sessions au démarrage (les réglages
    /// SSO restent), puis l'interface repropose l'écran de première configuration.
    pub reset_password: bool,
    /// Code de première configuration imposé (`DUMBMONIT_SETUP_CODE`), pour un
    /// déploiement automatisé. Absent : le serveur en tire un à chaque
    /// démarrage et l'affiche dans son journal (voir [`crate::auth::setup_code`]).
    pub setup_code: Option<String>,
    /// Mode démonstration publique (`DUMBMONIT_DEMO`) : base recréée à chaque
    /// démarrage avec un parc fictif, toute écriture refusée, aucune
    /// notification envoyée. Voir [`crate::demo`].
    pub demo: bool,
    /// Mandataires inverses dont `X-Forwarded-For` est cru
    /// (`DUMBMONIT_TRUSTED_PROXIES`, adresses ou CIDR séparés par des virgules).
    ///
    /// Vide par défaut : l'adresse de la connexion TCP fait foi pour les
    /// compteurs de tentatives et le journal d'audit. Derrière un mandataire,
    /// tout le monde partagerait sinon le même seau — le sien.
    pub trusted_proxies: Vec<ipnet::IpNet>,
    /// Réseaux proposés d'office au balayage (`DUMBMONIT_SCAN_SUBNETS`, CIDR IPv4
    /// séparés par des virgules). Derrière le pont Docker, le serveur ne voit pas le
    /// réseau local : c'est le seul moyen de l'annoncer sans le deviner.
    pub scan_subnets: Vec<ipnet::Ipv4Net>,
    /// Accepte un fournisseur OIDC en `http://` (`DUMBMONIT_OIDC_ALLOW_HTTP`).
    ///
    /// Un émetteur en clair livre le code d'autorisation et le secret client à
    /// quiconque écoute le réseau ; ce n'est acceptable que pour un fournisseur
    /// de test sur la boucle locale.
    pub oidc_allow_http: bool,
    /// Ouvre `GET /metrics` et `GET /federate` sans jeton
    /// (`DUMBMONIT_METRICS_PUBLIC`).
    ///
    /// Faux par défaut : ces routes disent l'état de l'instance et rendent
    /// toutes les mesures des équipements, ce qui n'a pas à être lisible par
    /// quiconque joint le port. Ne l'ouvrir que sur un réseau où l'accès au
    /// port est déjà filtré.
    pub metrics_public: bool,
    /// Sauvegardes locales planifiées de la base (`DUMBMONIT_BACKUP_ENABLED`).
    ///
    /// Actives par défaut : une copie quotidienne de quelques mégaoctets est le
    /// prix le plus bas qu'on puisse payer pour oser une mise à jour, et
    /// personne n'active une option qu'il ne connaît pas encore.
    pub backup_enabled: bool,
    /// Répertoire des sauvegardes locales (`DUMBMONIT_BACKUP_DIR`). Vide :
    /// `<data_dir>/backups`, pour qu'un seul volume porte toute la persistance.
    pub backup_dir: Option<PathBuf>,
    /// Période entre deux sauvegardes locales (`DUMBMONIT_BACKUP_INTERVAL_HOURS`).
    pub backup_interval: Duration,
    /// Nombre de sauvegardes locales conservées (`DUMBMONIT_BACKUP_KEEP`).
    pub backup_keep: usize,
    /// Dossier de configuration en fichiers YAML (`DUMBMONIT_CONFIG_DIR`),
    /// appliqué au démarrage et à chaque changement (voir [`crate::gitops`]).
    pub config_dir: Option<PathBuf>,
    /// Connexion OpenID Connect décrite par l'environnement (`DUMBMONIT_OIDC_*`,
    /// `DUMBMONIT_PUBLIC_URL`). Un réglage enregistré depuis l'interface l'emporte.
    pub oidc: OidcEnv,
    /// Annuaire LDAP / Active Directory décrit par l'environnement
    /// (`DUMBMONIT_LDAP_*`). Un réglage enregistré depuis l'interface l'emporte.
    pub ldap: LdapEnv,
    /// Horloge et identifiant de requête figés pour les tests de la connexion
    /// SAML. Jamais lus dans l'environnement : seul le code qui monte le
    /// serveur peut les poser (voir [`crate::auth::saml::TestHooks`]).
    #[doc(hidden)]
    pub saml_hooks: crate::auth::saml::TestHooks,
    /// Accepte un annuaire en `ldap://` sans StartTLS (`DUMBMONIT_LDAP_ALLOW_PLAIN`).
    ///
    /// Les mots de passe des utilisateurs passeraient en clair sur le réseau ;
    /// ce n'est acceptable que pour un annuaire de test.
    pub ldap_allow_plain: bool,
    /// Bornes des sondes de santé des sites (`website`), pour qu'une liste de
    /// centaines de sites ne parte jamais d'un bloc. Voir
    /// [`crate::website::throttle`].
    pub website: WebsiteLimits,
    /// Conteneur du navigateur des scénarios `browser` (`DUMBMONIT_BROWSER_URL`,
    /// `DUMBMONIT_BROWSER_TOKEN` ou `…_TOKEN_FILE`, `DUMBMONIT_BROWSER_CONCURRENCY`).
    /// Voir [`crate::browser::client`].
    pub browser: crate::browser::Settings,
    /// Écoute du canal chiffré des agents (`DUMBMONIT_AGENT_LISTEN`,
    /// `0.0.0.0:8443` par défaut ; `off` le coupe). TLS 1.3 et certificats
    /// clients : c'est le seul port à ouvrir vers l'extérieur pour des agents
    /// distants.
    pub agent_listen: Option<SocketAddr>,
    /// Port que les agents composent pour joindre ce canal
    /// (`DUMBMONIT_AGENT_PUBLIC_PORT`), quand une redirection de port ou un
    /// mandataire TCP le publie sous un autre numéro. Par défaut, celui de
    /// l'écoute.
    pub agent_public_port: Option<u16>,
    /// Adresse dédiée aux agents (`DUMBMONIT_AGENT_PUBLIC_URL`, par exemple
    /// `https://agents.example.com:443`), normalisée en `https://hôte:port` :
    /// un nom à part, souvent derrière un mandataire TCP qui aiguille sur le
    /// SNI sans terminer TLS. Prime sur l'hôte vu par le navigateur et sur
    /// `DUMBMONIT_AGENT_PUBLIC_PORT`, dans les commandes d'installation comme
    /// dans l'annonce du canal faite aux agents.
    pub agent_public_url: Option<String>,
    /// Nombre de jours pendant lesquels l'ancien canal en clair reste accepté
    /// après la mise à jour d'une instance existante
    /// (`DUMBMONIT_AGENT_LEGACY_DAYS`). `None` : jusqu'à ce qu'un administrateur
    /// exige mTLS dans l'interface.
    pub agent_legacy_days: Option<u32>,
    /// Écoute publique (`DUMBMONIT_PUBLIC_LISTEN`, `0.0.0.0:8444` par défaut,
    /// `off` la ferme) : mêmes certificat et TLS que l'interface, mais elle ne
    /// sert que les pages d'état publiques, l'API de l'application mobile
    /// (clé d'appareil `dmd_`) et la fin de l'appairage. `None` : fermée.
    pub public_listen: Option<SocketAddr>,
    /// Adresse par laquelle on joint l'écoute publique (`DUMBMONIT_PUBLIC_LISTEN_URL`,
    /// distincte de `DUMBMONIT_PUBLIC_URL`, qui est l'adresse de l'interface),
    /// `https://hôte[:port]`, mandataire ou redirection de port) : celle que
    /// le QR d'appairage de l'application mobile contient.
    pub public_listen_url: Option<String>,
    /// Tunnels simultanés au plus par agent relais
    /// (`DUMBMONIT_RELAY_MAX_TUNNELS`, 1024 par défaut, de 1 à 4096) : une
    /// connexion d'agent du site, qu'elle passe par son propre tunnel ou par un
    /// flux de la connexion multiplexée du relais.
    pub relay_max_tunnels: usize,
    /// Canal des agents par WebSocket à l'adresse de l'interface
    /// (`DUMBMONIT_AGENT_WEBSOCKET`, ouvert par défaut ; `off` le ferme) :
    /// `GET /api/agent/ws`, pour les agents derrière Cloudflare Tunnel, un
    /// mandataire inverse qui termine TLS ou un mandataire d'entreprise. Il
    /// suppose le port des agents ouvert : c'est sa session TLS (certificat
    /// client compris) qui passe à l'intérieur.
    pub agent_websocket: bool,
    /// Connexions WebSocket d'agents simultanées au plus par adresse
    /// (`DUMBMONIT_AGENT_WS_MAX_PER_IP`, 256 par défaut, de 1 à 65536). Derrière
    /// un mandataire non déclaré dans `DUMBMONIT_TRUSTED_PROXIES`, l'adresse
    /// est la sienne : tout le parc compte alors pour une.
    pub agent_ws_max_per_ip: usize,
    /// Débit entrant de chaque connexion WebSocket d'agent, en Kio/s
    /// (`DUMBMONIT_AGENT_WS_RATE_KIB`, 16384 par défaut, au moins 64). La
    /// connexion multiplexée d'un relais porte tout son site : de la marge.
    pub agent_ws_rate_kib: u32,
    /// Certificat fourni (`DUMBMONIT_TLS_CERT`, chaîne PEM) et sa clé
    /// (`DUMBMONIT_TLS_KEY`). Absents : un certificat autosigné est créé au
    /// premier démarrage et gardé, clé chiffrée, dans la base.
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    /// Noms et adresses ajoutés au certificat autosigné (`DUMBMONIT_TLS_NAMES`,
    /// séparés par des virgules), en plus de `localhost`, de la boucle locale,
    /// du nom d'hôte et de l'hôte de `DUMBMONIT_PUBLIC_URL`.
    pub tls_names: Vec<String>,
    /// Serveur de secours (`DUMBMONIT_HA_*`, voir [`crate::ha`]). `None` : un
    /// serveur seul, comme toujours.
    pub ha: Option<crate::ha::HaConfig>,
}

/// Une valeur de la configuration effective, telle que l'interface et
/// `--check-config` la montrent. Jamais un secret.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct EffectiveSetting {
    /// Identifiant stable, anglais : l'interface en tire le libellé.
    pub key: &'static str,
    pub value: String,
    /// Variable d'environnement qui la règle, quand il y en a une.
    pub env: Option<&'static str>,
}

/// `scheme://hôte:port` d'une URL, sans identifiants, chemin ni requête : ce qu'on
/// peut montrer d'une adresse qui a pu en contenir.
pub fn redact_url(raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(url) => match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{}://{host}:{port}", url.scheme()),
            (Some(host), None) => format!("{}://{host}", url.scheme()),
            _ => "(unreadable URL)".to_string(),
        },
        Err(_) => "(unreadable URL)".to_string(),
    }
}

impl Config {
    /// Les réglages effectifs hors secrets : de quoi vérifier une installation
    /// sans lire le fichier Compose. Le secret d'instance, les mots de passe, les
    /// jetons et les identifiants d'URL n'y figurent jamais.
    pub fn effective(&self) -> Vec<EffectiveSetting> {
        let set = |key, value: String, env| EffectiveSetting { key, value, env };
        let toggle = |on: bool| if on { "on" } else { "off" }.to_string();
        let log = env_var("DUMBMONIT_LOG").unwrap_or_else(|| "info,sqlx=warn,hyper=warn".into());
        vec![
            set("version", env!("CARGO_PKG_VERSION").to_string(), None),
            set("data_dir", self.data_dir.display().to_string(), Some("DUMBMONIT_DATA_DIR")),
            set("bind", self.bind.to_string(), Some("DUMBMONIT_BIND")),
            set(
                "agent_listen",
                self.agent_listen.map_or_else(|| "off".to_string(), |a| a.to_string()),
                Some("DUMBMONIT_AGENT_LISTEN"),
            ),
            set(
                "public_listen",
                self.public_listen.map_or_else(|| "off".to_string(), |a| a.to_string()),
                Some("DUMBMONIT_PUBLIC_LISTEN"),
            ),
            set(
                "victoria_metrics",
                match &self.victoria_url {
                    Some(url) => format!("external ({})", redact_url(url)),
                    None => format!("embedded ({})", self.vm_listen),
                },
                Some("DUMBMONIT_VM_URL"),
            ),
            set("vm_retention", self.vm_retention.clone(), Some("DUMBMONIT_VM_RETENTION")),
            set("log_filter", log, Some("DUMBMONIT_LOG")),
            set("workers", self.workers.to_string(), Some("DUMBMONIT_WORKERS")),
            set("db_pool_size", self.db_pool_size.to_string(), Some("DUMBMONIT_DB_POOL")),
            set(
                "max_concurrent_probes",
                self.max_concurrent_probes.to_string(),
                Some("DUMBMONIT_MAX_CONCURRENT_PROBES"),
            ),
            set("probe_timeout", format!("{} s", self.probe_timeout.as_secs()), None),
            set("trusted_proxies", self.trusted_proxies.len().to_string(), None),
            set(
                "secret_source",
                if self.secret.is_some() { "environment" } else { "file" }.to_string(),
                Some("DUMBMONIT_SECRET"),
            ),
            set(
                "tls_certificate",
                if self.tls_cert.is_some() { "provided" } else { "self-signed" }.to_string(),
                Some("DUMBMONIT_TLS_CERT"),
            ),
            set("metrics_public", toggle(self.metrics_public), Some("DUMBMONIT_METRICS_PUBLIC")),
            set("backup_enabled", toggle(self.backup_enabled), Some("DUMBMONIT_BACKUP_ENABLED")),
            set(
                "backup_interval",
                format!("{} h", self.backup_interval.as_secs() / 3600),
                Some("DUMBMONIT_BACKUP_INTERVAL_HOURS"),
            ),
            set("backup_keep", self.backup_keep.to_string(), Some("DUMBMONIT_BACKUP_KEEP")),
            set(
                "backup_dir",
                self.backup_path().display().to_string(),
                Some("DUMBMONIT_BACKUP_DIR"),
            ),
            set("audit_keep", crate::auth::audit::keep().to_string(), Some("DUMBMONIT_AUDIT_KEEP")),
            set(
                "config_dir",
                self.config_dir.as_ref().map_or_else(|| "-".into(), |d| d.display().to_string()),
                Some("DUMBMONIT_CONFIG_DIR"),
            ),
            set("high_availability", toggle(self.ha.is_some()), None),
            set("demo", toggle(self.demo), Some("DUMBMONIT_DEMO")),
        ]
    }

    /// Les problèmes que `from_env` ne rejette pas mais qu'un opérateur veut
    /// connaître : une variable en désaccord avec ce qui sera réellement utilisé.
    pub fn warnings(&self) -> Vec<String> {
        use crate::auth::audit::{MAX_KEEP, MIN_KEEP, parse_keep};
        let mut found = Vec::new();
        let raw = env_var("DUMBMONIT_AUDIT_KEEP");
        let asked = raw.as_deref().and_then(|raw| raw.trim().parse::<i64>().ok());
        match (parse_keep(raw.as_deref()), asked) {
            (Err(problem), _) => found.push(problem),
            (Ok(_), Some(asked)) if !(MIN_KEEP..=MAX_KEEP).contains(&asked) => {
                found.push(format!(
                    "DUMBMONIT_AUDIT_KEEP: {asked} is outside {MIN_KEEP} to {MAX_KEEP}, \
                     the nearest bound is used"
                ));
            }
            _ => {}
        }
        if !self.data_dir.is_dir() {
            found.push(format!(
                "{} does not exist yet (it is created at startup)",
                self.data_dir.display()
            ));
        }
        if let (Some(cert), None) = (&self.tls_cert, &self.tls_key) {
            found.push(format!(
                "DUMBMONIT_TLS_CERT is set ({}) without DUMBMONIT_TLS_KEY",
                cert.display()
            ));
        }
        found
    }
}

/// Réglages d'instance du collecteur `website`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebsiteLimits {
    /// Sondes de sites en vol au plus, tous sites confondus
    /// (`DUMBMONIT_WEBSITE_MAX_CONCURRENT`).
    pub max_concurrent: usize,
    /// Sondes en vol au plus vers un même domaine
    /// (`DUMBMONIT_WEBSITE_MAX_PER_HOST`).
    pub max_per_host: usize,
    /// Écart minimal entre deux requêtes vers un même domaine
    /// (`DUMBMONIT_WEBSITE_HOST_SPACING_SECS`) ; l'option `host_spacing_seconds`
    /// d'un site le remplace pour ce site.
    pub host_spacing: Duration,
    /// Période par défaut de la comparaison des métadonnées
    /// (`DUMBMONIT_WEBSITE_CHANGE_CHECK_MINUTES`) ; l'option
    /// `change_check_minutes` d'un site la remplace pour ce site.
    pub change_check: Duration,
}

impl WebsiteLimits {
    /// Défauts : dix sites en vol, un seul par domaine, deux secondes entre
    /// deux requêtes vers un même domaine, métadonnées comparées toutes les six
    /// heures.
    fn from_env() -> Result<Self> {
        use crate::website::options as o;
        let spacing = env_parsed::<u64>(
            "DUMBMONIT_WEBSITE_HOST_SPACING_SECS",
            &o::DEFAULT_HOST_SPACING_SECS.to_string(),
        )?
        .min(u64::from(o::MAX_HOST_SPACING_SECS));
        let minutes = env_parsed::<u64>(
            "DUMBMONIT_WEBSITE_CHANGE_CHECK_MINUTES",
            &o::DEFAULT_CHANGE_CHECK_MINUTES.to_string(),
        )?
        .min(u64::from(o::MAX_CHANGE_CHECK_MINUTES));
        Ok(Self {
            max_concurrent: env_parsed::<usize>("DUMBMONIT_WEBSITE_MAX_CONCURRENT", "10")?
                .clamp(1, 256),
            max_per_host: env_parsed::<usize>("DUMBMONIT_WEBSITE_MAX_PER_HOST", "1")?.clamp(1, 16),
            host_spacing: Duration::from_secs(spacing),
            change_check: Duration::from_secs(minutes * 60),
        })
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        check_https_only()?;
        let agent_listen = parse_agent_listen(env_var("DUMBMONIT_AGENT_LISTEN").as_deref())?;
        let agent_public_url = parse_agent_public_url(
            env_var("DUMBMONIT_AGENT_PUBLIC_URL").as_deref(),
            agent_listen.is_some(),
        )?;
        let public_listen = parse_public_listen(env_var("DUMBMONIT_PUBLIC_LISTEN").as_deref())?;
        if let Some(public) = public_listen {
            let bind = env_parsed("DUMBMONIT_BIND", "0.0.0.0:8080")?;
            check_public_listen(public, agent_listen, bind)?;
        }
        let public_listen_url =
            parse_public_url(env_var("DUMBMONIT_PUBLIC_LISTEN_URL").as_deref())?;
        let database_url = env_var("DUMBMONIT_DATABASE_URL")
            .map(|url| url.trim().to_string())
            .filter(|url| !url.is_empty());
        let default_pool = if database_url.is_some() {
            crate::db::DEFAULT_PG_POOL_SIZE
        } else {
            crate::db::DEFAULT_POOL_SIZE
        };
        Ok(Self {
            bind: env_parsed("DUMBMONIT_BIND", "0.0.0.0:8080")?,
            data_dir: PathBuf::from(env_or("DUMBMONIT_DATA_DIR", "/data")),
            victoria_url: env_var("DUMBMONIT_VM_URL")
                .map(|url| url.trim_end_matches('/').to_string()),
            vm_binary: PathBuf::from(env_or("DUMBMONIT_VM_BINARY", "/victoria-metrics-prod")),
            vm_listen: env_or("DUMBMONIT_VM_LISTEN", "127.0.0.1:8428"),
            vm_retention: env_or("DUMBMONIT_VM_RETENTION", "12"),
            vm_memory: env_or("DUMBMONIT_VM_MEMORY", "auto"),
            vm_go_limit: None,
            vm_long_go_limit: None,
            vm_retention_from_env: env_var("DUMBMONIT_VM_RETENTION").is_some(),
            vm_long_retention_from_env: env_var("DUMBMONIT_VM_LONG_RETENTION").is_some(),
            vm_long_url: env_var("DUMBMONIT_VM_LONG_URL")
                .map(|url| url.trim_end_matches('/').to_string())
                .filter(|url| !url.is_empty()),
            vm_long_listen: env_or("DUMBMONIT_VM_LONG_LISTEN", "127.0.0.1:8429"),
            vm_long_retention: env_or("DUMBMONIT_VM_LONG_RETENTION", "730d"),
            vm_long_memory: env_or("DUMBMONIT_VM_LONG_MEMORY", "auto"),
            vlogs_binary: PathBuf::from(env_or("DUMBMONIT_VLOGS_BINARY", "/victoria-logs-prod")),
            vlogs_listen: env_or("DUMBMONIT_VLOGS_LISTEN", "127.0.0.1:9428"),
            vlogs_memory: env_or("DUMBMONIT_VLOGS_MEMORY", "64MB"),
            secret: env_var("DUMBMONIT_SECRET"),
            max_concurrent_probes: env_parsed("DUMBMONIT_MAX_CONCURRENT_PROBES", "64")?,
            probe_timeout: Duration::from_secs(env_parsed("DUMBMONIT_PROBE_TIMEOUT_SECS", "10")?),
            write_flush_interval: Duration::from_secs(env_parsed(
                "DUMBMONIT_FLUSH_INTERVAL_SECS",
                "5",
            )?),
            write_flush_size: env_parsed("DUMBMONIT_FLUSH_BATCH", "5000")?,
            workers: env_parsed::<usize>("DUMBMONIT_WORKERS", &default_workers().to_string())?
                .clamp(1, 256),
            db_pool_size: env_parsed::<u32>("DUMBMONIT_DB_POOL", &default_pool.to_string())?
                .clamp(1, 64),
            database_url,
            agent_dir: PathBuf::from(env_or("DUMBMONIT_AGENT_DIR", "/agents")),
            reset_password: env_flag("DUMBMONIT_RESET_PASSWORD"),
            setup_code: env_var("DUMBMONIT_SETUP_CODE")
                .filter(|code| !crate::auth::setup_code::normalize(code).is_empty()),
            demo: env_flag("DUMBMONIT_DEMO"),
            trusted_proxies: crate::auth::client_ip::parse_trusted_proxies(&env_or(
                "DUMBMONIT_TRUSTED_PROXIES",
                "",
            )),
            scan_subnets: parse_scan_subnets(&env_or("DUMBMONIT_SCAN_SUBNETS", "")),
            oidc_allow_http: env_flag("DUMBMONIT_OIDC_ALLOW_HTTP"),
            metrics_public: env_flag("DUMBMONIT_METRICS_PUBLIC"),
            backup_enabled: env_flag_or("DUMBMONIT_BACKUP_ENABLED", true),
            backup_dir: env_var("DUMBMONIT_BACKUP_DIR")
                .map(|dir| dir.trim().to_string())
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            // Bornée à une heure : au-delà, la sauvegarde coûterait plus que ce
            // qu'elle protège. Bornée à un an en haut pour rester un nombre.
            backup_interval: Duration::from_secs(
                env_parsed::<u64>("DUMBMONIT_BACKUP_INTERVAL_HOURS", "24")?.clamp(1, 8760) * 3600,
            ),
            backup_keep: env_parsed::<usize>("DUMBMONIT_BACKUP_KEEP", "7")?.clamp(1, 365),
            config_dir: env_var("DUMBMONIT_CONFIG_DIR")
                .filter(|d| !d.trim().is_empty())
                .map(PathBuf::from),
            oidc: OidcEnv::from_env(),
            ldap: LdapEnv::from_env(),
            saml_hooks: Default::default(),
            ldap_allow_plain: env_flag("DUMBMONIT_LDAP_ALLOW_PLAIN"),
            website: WebsiteLimits::from_env()?,
            browser: crate::browser::Settings::from_env()?,
            agent_listen,
            agent_public_url,
            agent_public_port: env_var("DUMBMONIT_AGENT_PUBLIC_PORT")
                .map(|raw| {
                    raw.trim().parse::<u16>().ok().filter(|port| *port != 0).with_context(|| {
                        format!("DUMBMONIT_AGENT_PUBLIC_PORT: invalid port '{raw}'")
                    })
                })
                .transpose()?,
            public_listen,
            public_listen_url,
            relay_max_tunnels: env_parsed::<usize>("DUMBMONIT_RELAY_MAX_TUNNELS", "1024")?
                .clamp(1, MAX_RELAY_TUNNELS),
            agent_websocket: env_flag_or("DUMBMONIT_AGENT_WEBSOCKET", true),
            agent_ws_max_per_ip: env_parsed::<usize>("DUMBMONIT_AGENT_WS_MAX_PER_IP", "256")?
                .clamp(1, 65_536),
            agent_ws_rate_kib: env_parsed::<u32>("DUMBMONIT_AGENT_WS_RATE_KIB", "16384")?.max(64),
            agent_legacy_days: env_var("DUMBMONIT_AGENT_LEGACY_DAYS")
                .map(|raw| {
                    raw.trim().parse::<u32>().with_context(|| {
                        format!("DUMBMONIT_AGENT_LEGACY_DAYS: invalid value '{raw}'")
                    })
                })
                .transpose()?,
            tls_cert: env_path("DUMBMONIT_TLS_CERT"),
            tls_key: env_path("DUMBMONIT_TLS_KEY"),
            tls_names: parse_tls_names(&env_or("DUMBMONIT_TLS_NAMES", "")),
            ha: crate::ha::HaConfig::from_env()?,
        })
    }

    /// Port que les agents composent pour le canal chiffré, s'il est ouvert.
    pub fn agent_port(&self) -> Option<u16> {
        let listen = self.agent_listen?;
        Some(self.agent_public_port.unwrap_or(listen.port()))
    }

    /// Port que les agents composent réellement : celui de
    /// `DUMBMONIT_AGENT_PUBLIC_URL` s'il y en a une, sinon [`Config::agent_port`].
    pub fn agent_dial_port(&self) -> Option<u16> {
        self.agent_listen?;
        self.agent_public_url
            .as_deref()
            .and_then(|url| url.rsplit_once(':'))
            .and_then(|(_, port)| port.parse::<u16>().ok())
            .or_else(|| self.agent_port())
    }

    /// Vrai quand la base est PostgreSQL (`DUMBMONIT_DATABASE_URL`).
    pub fn uses_postgres(&self) -> bool {
        self.database_url.is_some()
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join(crate::db::DATABASE_FILE)
    }

    pub fn secret_path(&self) -> PathBuf {
        self.data_dir.join("secret.key")
    }

    /// Répertoire de stockage du VictoriaMetrics embarqué : sous `data_dir`, pour
    /// qu'un seul volume porte toute la persistance.
    pub fn vm_data_path(&self) -> PathBuf {
        self.data_dir.join("vm")
    }

    /// Répertoire du VictoriaMetrics long terme embarqué (agrégats 5 min).
    pub fn vm_long_data_path(&self) -> PathBuf {
        self.data_dir.join("vm-long")
    }

    /// Répertoire du VictoriaLogs embarqué.
    pub fn vlogs_data_path(&self) -> PathBuf {
        self.data_dir.join("vlogs")
    }

    /// URL effective du stockage long terme : l'externe s'il est désigné, sinon
    /// le processus embarqué — qui n'existe que si VictoriaMetrics l'est aussi.
    pub fn effective_long_url(&self) -> Option<String> {
        match &self.vm_long_url {
            Some(url) => Some(url.clone()),
            None if self.vm_embedded() => {
                Some(format!("http://{}", loopback_address(&self.vm_long_listen)))
            }
            None => None,
        }
    }

    /// Le stockage long terme est-il un processus lancé par ce serveur ?
    pub fn vm_long_embedded(&self) -> bool {
        self.vm_long_url.is_none() && self.vm_embedded()
    }

    /// URL du VictoriaLogs embarqué.
    pub fn vlogs_url(&self) -> String {
        format!("http://{}", loopback_address(&self.vlogs_listen))
    }

    /// Répertoire des sauvegardes locales.
    pub fn backup_path(&self) -> PathBuf {
        self.backup_dir.clone().unwrap_or_else(|| self.data_dir.join("backups"))
    }

    /// VictoriaMetrics est-il lancé par ce serveur plutôt que fourni de l'extérieur ?
    pub fn vm_embedded(&self) -> bool {
        self.victoria_url.is_none()
    }

    /// URL effective de VictoriaMetrics : celle de l'environnement, ou celle du
    /// processus embarqué.
    pub fn effective_victoria_url(&self) -> String {
        match &self.victoria_url {
            Some(url) => url.clone(),
            None => format!("http://{}", loopback_address(&self.vm_listen)),
        }
    }
}

/// Lit `DUMBMONIT_AGENT_LISTEN` : absente, l'écoute par défaut ; `off`
/// (ou `none`, `0`, vide), pas de canal des agents.
fn parse_agent_listen(raw: Option<&str>) -> Result<Option<SocketAddr>> {
    let Some(raw) = raw.map(str::trim) else {
        return Ok(Some(SocketAddr::from(([0, 0, 0, 0], dumbmonit_proto::DEFAULT_AGENT_TLS_PORT))));
    };
    if matches!(raw.to_ascii_lowercase().as_str(), "" | "off" | "none" | "0" | "false" | "no") {
        return Ok(None);
    }
    raw.parse::<SocketAddr>().map(Some).with_context(|| {
        format!("DUMBMONIT_AGENT_LISTEN: invalid address '{raw}' (e.g. 0.0.0.0:8443)")
    })
}

/// Plafond de `DUMBMONIT_RELAY_MAX_TUNNELS` : au-delà, la connexion
/// multiplexée d'un relais (yamux) réserverait plus d'un gibioctet de fenêtres
/// de réception.
pub const MAX_RELAY_TUNNELS: usize = 4096;

/// Lit `DUMBMONIT_PUBLIC_LISTEN` : absente, `0.0.0.0:8444` ; `off` (ou `none`,
/// `0`, `false`, `no`, vide) la ferme ; sinon une adresse complète.
fn parse_public_listen(raw: Option<&str>) -> Result<Option<SocketAddr>> {
    let default = SocketAddr::from(([0, 0, 0, 0], 8444));
    let Some(raw) = raw.map(str::trim) else { return Ok(Some(default)) };
    if matches!(raw.to_ascii_lowercase().as_str(), "" | "off" | "none" | "0" | "false" | "no") {
        return Ok(None);
    }
    raw.parse::<SocketAddr>().map(Some).with_context(|| {
        format!("DUMBMONIT_PUBLIC_LISTEN: invalid address '{raw}' (e.g. 0.0.0.0:8444, or off)")
    })
}

/// L'écoute publique a son propre port : ni celui de l'interface, ni celui des
/// agents.
fn check_public_listen(
    public: SocketAddr,
    agent_listen: Option<SocketAddr>,
    bind: SocketAddr,
) -> Result<()> {
    let taken = [("DUMBMONIT_BIND", Some(bind)), ("DUMBMONIT_AGENT_LISTEN", agent_listen)];
    for (name, taken) in taken {
        if taken.is_some_and(|taken| taken.port() == public.port()) {
            anyhow::bail!(
                "DUMBMONIT_PUBLIC_LISTEN uses port {}, already taken by {name}: choose another \
                 port (8444 is the usual one) or turn it off",
                public.port()
            );
        }
    }
    Ok(())
}

/// Lit `DUMBMONIT_PUBLIC_LISTEN_URL` : `https://hôte[:port]` sans chemin, barre finale
/// et casse effacées. Vide ou absente : pas d'adresse publique déclarée.
fn parse_public_url(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else { return Ok(None) };
    let invalid = || {
        anyhow::anyhow!(
            "DUMBMONIT_PUBLIC_LISTEN_URL: invalid address '{raw}' (e.g. https://status.example.com)"
        )
    };
    let url = reqwest::Url::parse(raw).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(Some(url.as_str().trim_end_matches('/').to_string()))
}

/// Adresse par laquelle joindre un processus local qui écoute sur `listen` :
/// `0.0.0.0:8428` ou `:8428` s'interrogent sur `127.0.0.1:8428`.
fn loopback_address(listen: &str) -> String {
    let (host, port) = listen.rsplit_once(':').unwrap_or((listen, "8428"));
    let host = match host.trim_matches(|c| c == '[' || c == ']') {
        "" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1",
        other => other,
    };
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Threads de travail par défaut : au plus quatre, et jamais plus que de cœurs.
fn default_workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).min(4)
}

/// DumbMonit ne sert plus que HTTPS : les variables qui demandaient du clair
/// arrêtent le démarrage avec une explication, plutôt que d'être ignorées en
/// silence, et l'URL publique doit être en `https://`.
fn check_https_only() -> Result<()> {
    if env_var("DUMBMONIT_TLS").is_some() && !env_flag_or("DUMBMONIT_TLS", true) {
        anyhow::bail!(
            "DUMBMONIT_TLS=off is no longer supported: DumbMonit only serves HTTPS on the web \
             port. Remove the variable; a reverse proxy in front talks HTTPS to the container."
        );
    }
    if env_var("DUMBMONIT_HTTPS_REDIRECT").is_some()
        && !env_flag_or("DUMBMONIT_HTTPS_REDIRECT", true)
    {
        anyhow::bail!(
            "DUMBMONIT_HTTPS_REDIRECT=off is no longer supported: plain HTTP is never served, \
             it is always redirected to HTTPS. Remove the variable."
        );
    }
    if let Some(url) = env_var("DUMBMONIT_PUBLIC_URL")
        && !url.trim().is_empty()
        && !is_https_url(&url)
    {
        anyhow::bail!(
            "DUMBMONIT_PUBLIC_URL must start with https:// (got '{}'): DumbMonit only serves \
             HTTPS.",
            url.trim()
        );
    }
    Ok(())
}

/// Lit `DUMBMONIT_AGENT_PUBLIC_URL` : `https://hôte[:port]`, rien d'autre (ni
/// chemin, ni identifiants, ni paramètres), rendue sous la forme
/// `https://hôte:port` (443 par défaut). Elle finit dans des commandes que
/// l'on colle dans un terminal : l'hôte normalisé par l'analyseur d'URL ne
/// porte que des caractères sûrs. Refusée si le canal des agents est fermé
/// (`DUMBMONIT_AGENT_LISTEN=off`) : elle ne mènerait nulle part.
fn parse_agent_public_url(raw: Option<&str>, channel_open: bool) -> Result<Option<String>> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    let invalid = |why: &str| {
        anyhow::anyhow!(
            "DUMBMONIT_AGENT_PUBLIC_URL must be https://host[:port], for example \
             https://agents.example.com:443 ({why}; got '{raw}')"
        )
    };
    if !is_https_url(raw) {
        return Err(invalid("https:// only: the agent channel is TLS"));
    }
    let url = reqwest::Url::parse(raw).map_err(|error| invalid(error.to_string().as_str()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("no user name or password"));
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("no path, query or fragment: agents use fixed routes"));
    }
    let host = url.host_str().filter(|host| !host.is_empty()).ok_or_else(|| invalid("no host"))?;
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b);
    if !host.bytes().all(safe) {
        return Err(invalid("unexpected characters in the host"));
    }
    let port = url.port_or_known_default().ok_or_else(|| invalid("no port"))?;
    if !channel_open {
        anyhow::bail!(
            "DUMBMONIT_AGENT_PUBLIC_URL is set but the agent channel is closed \
             (DUMBMONIT_AGENT_LISTEN=off): remove one of them"
        );
    }
    Ok(Some(format!("https://{host}:{port}")))
}

/// Vrai pour une URL absolue `https://hôte…`.
pub fn is_https_url(url: &str) -> bool {
    let url = url.trim();
    url.len() > 8 && url.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

/// Lecture d'une variable `DUMBMONIT_*` (voir [`dumbmonit_proto::env`]).
pub fn env_var(key: &str) -> Option<String> {
    dumbmonit_proto::env::var(key)
}

/// Lit `DUMBMONIT_SCAN_SUBNETS` : CIDR IPv4 séparés par des virgules, ramenés à
/// l'adresse du réseau. Une entrée illisible est ignorée (avec un avertissement)
/// plutôt que de bloquer le démarrage.
pub fn parse_scan_subnets(raw: &str) -> Vec<ipnet::Ipv4Net> {
    let mut found: Vec<ipnet::Ipv4Net> = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|entry| !entry.is_empty()) {
        match entry.parse::<ipnet::Ipv4Net>() {
            Ok(net) if !found.contains(&net.trunc()) => found.push(net.trunc()),
            Ok(_) => {}
            Err(_) => tracing::warn!(entry, "DUMBMONIT_SCAN_SUBNETS: entrée ignorée"),
        }
    }
    found
}

/// Chemin de fichier lu dans l'environnement ; vide vaut absent.
fn env_path(key: &str) -> Option<PathBuf> {
    env_var(key).map(|raw| raw.trim().to_string()).filter(|raw| !raw.is_empty()).map(PathBuf::from)
}

/// Lit `DUMBMONIT_TLS_NAMES` : noms DNS ou adresses IP séparés par des
/// virgules, en minuscules, sans doublon. Une entrée qui n'est ni l'un ni
/// l'autre est ignorée avec un avertissement.
pub fn parse_tls_names(raw: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for entry in raw.split(',').map(|entry| entry.trim().to_ascii_lowercase()) {
        if entry.is_empty() || names.contains(&entry) {
            continue;
        }
        if crate::web_tls::cert::is_valid_name(&entry) {
            names.push(entry);
        } else {
            tracing::warn!(entry, "DUMBMONIT_TLS_NAMES: entry ignored (not a host name or IP)");
        }
    }
    names
}

fn env_or(key: &str, default: &str) -> String {
    env_var(key).unwrap_or_else(|| default.to_string())
}

/// Drapeau booléen dont le défaut n'est pas « faux ».
///
/// Une valeur incomprise retombe sur le défaut plutôt que sur `false` : couper
/// les sauvegardes parce que quelqu'un a écrit `DUMBMONIT_BACKUP_ENABLED=oui`
/// serait la pire façon de traiter une faute de frappe.
pub fn env_flag_or(key: &str, default: bool) -> bool {
    match env_var(key).map(|v| v.trim().to_ascii_lowercase()) {
        None => default,
        Some(value) => match value.as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            other => {
                tracing::warn!(
                    key,
                    value = other,
                    default,
                    "unrecognised boolean value, keeping the default"
                );
                default
            }
        },
    }
}

/// Drapeau booléen : `1`, `true`, `yes` ou `on`, sans distinction de casse.
pub fn env_flag(key: &str) -> bool {
    env_var(key)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

fn env_parsed<T>(key: &str, default: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let raw = env_or(key, default);
    raw.parse::<T>()
        .map_err(|e| anyhow::anyhow!("{e}"))
        .with_context(|| format!("{key}: invalid value \"{raw}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_url_loses_its_credentials_and_path() {
        assert_eq!(
            redact_url("https://user:pass@vm.lan:8428/prometheus?x=1"),
            "https://vm.lan:8428"
        );
        assert_eq!(redact_url("http://vm"), "http://vm");
        assert_eq!(redact_url("pas une url"), "(unreadable URL)");
    }

    #[test]
    fn the_effective_settings_never_hold_a_secret() {
        let config = Config::from_env().expect("default environment");
        let settings = config.effective();
        assert!(settings.iter().any(|s| s.key == "data_dir"));
        let keys: Vec<&str> = settings.iter().map(|s| s.key).collect();
        let mut unique = keys.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(keys.len(), unique.len(), "a key appears twice");
        for key in keys {
            assert!(!["secret", "password", "token"].contains(&key), "{key} must not be listed");
        }
    }

    #[test]
    fn the_agent_channel_listens_on_8443_unless_told_otherwise() {
        assert_eq!(parse_agent_listen(None).unwrap(), Some("0.0.0.0:8443".parse().unwrap()));
        assert_eq!(
            parse_agent_listen(Some(" 127.0.0.1:9443 ")).unwrap(),
            Some("127.0.0.1:9443".parse().unwrap())
        );
        assert_eq!(parse_agent_listen(Some("off")).unwrap(), None);
        assert_eq!(parse_agent_listen(Some("")).unwrap(), None);
        assert!(parse_agent_listen(Some("8443")).is_err(), "une adresse complète est attendue");
    }

    #[test]
    fn the_public_listener_is_on_8444_unless_turned_off() {
        assert_eq!(parse_public_listen(None).unwrap(), Some("0.0.0.0:8444".parse().unwrap()));
        assert_eq!(parse_public_listen(Some("off")).unwrap(), None);
        assert_eq!(parse_public_listen(Some(" ")).unwrap(), None);
        assert_eq!(
            parse_public_listen(Some("[::]:9444")).unwrap(),
            Some("[::]:9444".parse().unwrap())
        );
        assert!(parse_public_listen(Some("8444")).is_err(), "une adresse complète est attendue");
    }

    #[test]
    fn the_public_listener_needs_a_port_of_its_own() {
        let public: SocketAddr = "0.0.0.0:8444".parse().unwrap();
        let bind: SocketAddr = "0.0.0.0:8080".parse().unwrap();
        let agent: SocketAddr = "0.0.0.0:8443".parse().unwrap();
        assert!(check_public_listen(public, Some(agent), bind).is_ok());
        assert!(check_public_listen(public, None, bind).is_ok());
        assert!(check_public_listen("0.0.0.0:8080".parse().unwrap(), Some(agent), bind).is_err());
        assert!(check_public_listen("[::]:8443".parse().unwrap(), Some(agent), bind).is_err());
    }

    #[test]
    fn the_public_address_is_a_bare_origin() {
        assert_eq!(parse_public_url(None).unwrap(), None);
        assert_eq!(parse_public_url(Some(" ")).unwrap(), None);
        assert_eq!(
            parse_public_url(Some(" HTTPS://Status.Example.com/ ")).unwrap().as_deref(),
            Some("https://status.example.com")
        );
        assert_eq!(
            parse_public_url(Some("https://203.0.113.4:8444")).unwrap().as_deref(),
            Some("https://203.0.113.4:8444")
        );
        for refused in ["status.example.com", "https://x/path", "https://u:p@x", "http://x"] {
            assert!(parse_public_url(Some(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn the_dedicated_agent_address_is_https_host_and_port_only() {
        let parse = |raw: &str| parse_agent_public_url(Some(raw), true);
        assert_eq!(parse("").unwrap(), None);
        assert_eq!(parse_agent_public_url(None, true).unwrap(), None);
        assert_eq!(
            parse("https://agents.example.com:443").unwrap().as_deref(),
            Some("https://agents.example.com:443")
        );
        // Port par défaut écrit en toutes lettres, barre finale et casse effacées.
        assert_eq!(
            parse(" HTTPS://Agents.Example.com/ ").unwrap().as_deref(),
            Some("https://agents.example.com:443")
        );
        assert_eq!(
            parse("https://[fd00::5]:9443").unwrap().as_deref(),
            Some("https://[fd00::5]:9443")
        );
        assert_eq!(
            parse("https://203.0.113.10:18443").unwrap().as_deref(),
            Some("https://203.0.113.10:18443")
        );
        for refused in [
            "http://agents.example.com",
            "agents.example.com:443",
            "https://agents.example.com/dumbmonit",
            "https://user:pass@agents.example.com",
            "https://agents.example.com?x=1",
            "https://agents.example.com:99999",
            "https://",
        ] {
            assert!(parse(refused).is_err(), "{refused}");
        }
        // Une adresse vers un canal fermé ne mènerait nulle part.
        assert!(parse_agent_public_url(Some("https://agents.example.com"), false).is_err());
    }

    #[test]
    fn extra_certificate_names_are_cleaned() {
        assert_eq!(
            parse_tls_names(" NAS.lan, 192.168.1.10,,nas.lan, pas un nom!, ::1 "),
            vec!["nas.lan".to_string(), "192.168.1.10".into(), "::1".into()]
        );
        assert!(parse_tls_names("").is_empty());
    }

    #[test]
    fn only_an_https_url_is_a_public_url() {
        assert!(is_https_url("https://monit.example.org"));
        assert!(is_https_url(" HTTPS://monit.lan:8080/ "));
        assert!(!is_https_url("http://monit.lan:8080"));
        assert!(!is_https_url("https://"));
        assert!(!is_https_url("monit.lan"));
        assert!(!is_https_url("é"));
    }

    #[test]
    fn the_embedded_instance_is_reached_on_the_loopback() {
        assert_eq!(loopback_address("127.0.0.1:8428"), "127.0.0.1:8428");
        assert_eq!(loopback_address("0.0.0.0:8428"), "127.0.0.1:8428");
        assert_eq!(loopback_address(":8428"), "127.0.0.1:8428");
        assert_eq!(loopback_address("[::]:8428"), "127.0.0.1:8428");
        assert_eq!(loopback_address("10.0.0.5:9000"), "10.0.0.5:9000");
    }
}
