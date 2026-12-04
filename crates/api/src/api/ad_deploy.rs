//! Déploiement de l'agent par stratégie de groupe Active Directory.
//!
//! `POST /api/agent/ad-kit` crée un jeton de flotte limité à un domaine et
//! rend `Deploy-DumbMonit.ps1`, un script à lancer une fois sur un contrôleur
//! de domaine : il pose une GPO dont la tâche planifiée installe l'agent sur
//! chaque serveur visé, qui s'inscrit alors sous son nom complet.
//!
//! La commande d'installation n'est pas recomposée ici : le jeton est créé par
//! le même chemin que depuis l'interface ([`ingest::create_token`]), et ce sont
//! les arguments de *sa* commande Windows que le kit transmet à l'installateur.
//! Tout ce que cette commande portera demain (empreintes, épinglage du
//! transport…) arrive donc dans le kit sans retoucher ce fichier.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::api::ingest::{self, CreatedToken, TokenPayload, TokenView};
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{AdminIdentity, Authenticated};
use crate::collectors::agent;
use crate::state::AppState;

/// Script lancé une fois sur un contrôleur de domaine.
const DEPLOY_TEMPLATE: &str = include_str!("../../../agent/install/ad/Deploy-DumbMonit.ps1");
/// Script exécuté par la tâche planifiée de la GPO sur chaque serveur.
const BOOTSTRAP_TEMPLATE: &str =
    include_str!("../../../agent/install/ad/Install-DumbMonitAgent.ps1");
/// Installateur Windows, le même que celui de `/install.ps1`.
const INSTALL_PS1: &str = include_str!("../../../agent/install/install.ps1");

/// Nom du fichier proposé au téléchargement.
pub const FILENAME: &str = "Deploy-DumbMonit.ps1";

/// Binaire Windows dont l'empreinte est attendue par le kit.
const WINDOWS_BINARY: &str = "dumbmonit-agent-windows-x86_64.exe";

/// Longueur maximale d'un nom distinctif d'OU ou de groupe saisi.
const MAX_FIELD_LEN: usize = 512;

/// Validité par défaut d'un jeton de flotte AD, en jours. Le jeton est en clair
/// dans SYSVOL, lisible par les ordinateurs du domaine : il ne doit pas y rester
/// valable indéfiniment sans que personne ne l'ait voulu.
pub const DEFAULT_VALIDITY_DAYS: i64 = 14;

/// Nombre de serveurs inscrits par défaut, quand le kit n'en dit rien : de quoi
/// couvrir un parc ordinaire, pas d'enrôler à volonté qui a lu le jeton.
pub const DEFAULT_MAX_USES: i64 = 100;

/// Validité d'un jeton de flotte selon `expires_in_days` : absent ou `null`,
/// [`DEFAULT_VALIDITY_DAYS`] ; 0 (ou moins), « n'expire jamais », choisi
/// explicitement pour que les serveurs ajoutés plus tard au domaine puissent
/// encore s'inscrire. Le jeton reste limité à son domaine, réutilisable et
/// révocable depuis Réglages › Agents.
fn token_validity(expires_in_days: Option<i64>) -> Option<i64> {
    match expires_in_days {
        None => Some(DEFAULT_VALIDITY_DAYS),
        Some(days) => (days > 0).then_some(days),
    }
}

#[derive(Debug, Deserialize)]
pub struct AdKitPayload {
    /// Domaine DNS Active Directory (`corp.example.com`).
    pub domain: String,
    /// URL par laquelle les serveurs joindront DumbMonit (voir [`TokenPayload`]).
    #[serde(default)]
    pub base_url: Option<String>,
    /// Nombre maximal de serveurs inscrits. Absent : [`DEFAULT_MAX_USES`].
    #[serde(default)]
    pub max_uses: Option<i64>,
    /// Jours pendant lesquels le jeton inscrit. Absent ou `null` :
    /// [`DEFAULT_VALIDITY_DAYS`] ; 0 : n'expire jamais (voir [`token_validity`]).
    #[serde(default)]
    pub expires_in_days: Option<i64>,
    /// Couvrir tous les serveurs Windows du domaine, y compris ceux ajoutés plus
    /// tard : réglage par défaut `-AllServers` du script. Incompatible avec un groupe.
    #[serde(default)]
    pub all_servers: bool,
    /// OU à laquelle lier la GPO (nom distinctif). Absent : le script cherche.
    #[serde(default)]
    pub target_ou: Option<String>,
    /// Lier aussi la GPO à l'OU Domain Controllers.
    #[serde(default)]
    pub include_domain_controllers: bool,
    /// Groupe de sécurité auquel restreindre la GPO.
    #[serde(default)]
    pub security_group: Option<String>,
    /// Copier aussi le binaire dans SYSVOL, pour les serveurs sans accès sortant.
    #[serde(default)]
    pub sysvol_binary: bool,
    /// Nom DNS (FQDN) ou adresse IPv4 du serveur DumbMonit que les agents
    /// contacteront, avec un port facultatif (`dumbmonit.corp.example.com`).
    /// Absent : l'hôte de `base_url`. Remplace seulement l'hôte de l'URL.
    #[serde(default)]
    pub server_host: Option<String>,
    /// Serveur DNS (adresse IP) à interroger pour résoudre `server_host` si le
    /// résolveur du serveur visé n'y arrive pas.
    #[serde(default)]
    pub dns_server: Option<String>,
    /// Site derrière un pare-feu : les serveurs du domaine s'installent et
    /// joignent DumbMonit à travers cet agent relais (sa passerelle), chiffrés
    /// de bout en bout. Remplace `base_url` et `server_host`.
    #[serde(default)]
    pub relay_id: Option<dumbmonit_proto::TargetId>,
    /// Adresse du relais vue des serveurs du domaine. Absente : celle réglée.
    #[serde(default)]
    pub relay_host: Option<String>,
}

/// Réponse : le jeton (montré cette fois seulement) et le script qui le porte.
#[derive(Debug, Serialize)]
pub struct CreatedAdKit {
    pub token: TokenView,
    pub secret: String,
    pub script: String,
    pub filename: &'static str,
    /// Dossier dans lequel les serveurs inscrits sont rangés.
    pub folder: String,
    pub install_windows: String,
    /// URL que les agents contacteront, telle qu'écrite dans le kit.
    pub server_url: String,
    /// Serveur DNS inscrit dans le kit, le cas échéant.
    pub dns_server: Option<String>,
}

/// Champ libre facultatif : sans blancs autour, `None` s'il est vide.
fn optional_field(value: Option<&str>, what: &str) -> Result<Option<String>, ApiError> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > MAX_FIELD_LEN || value.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(format!("The {what} is not valid.")));
    }
    Ok(Some(value.to_string()))
}

/// Nom d'hôte (FQDN) ou adresse IPv4, avec un port facultatif, tel qu'accepté
/// pour `server_host`. Ni schéma, ni chemin, ni blanc : rien qui ne soit un nom.
fn clean_server_host(raw: &str) -> Result<String, ApiError> {
    let bad = || {
        ApiError::BadRequest(
            "The server name must be a DNS name or an IPv4 address, optionally followed by \
             :port (for example dumbmonit.corp.example.com)."
                .into(),
        )
    };
    let raw = raw.trim();
    let (host, port) = match raw.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (raw, None),
    };
    if let Some(port) = port
        && !matches!(port.parse::<u16>(), Ok(n) if n > 0)
    {
        return Err(bad());
    }
    let host = host.trim_end_matches('.');
    let label_ok = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    if host.is_empty() || host.len() > 253 || !host.split('.').all(label_ok) {
        return Err(bad());
    }
    Ok(match port {
        Some(port) => format!("{}:{port}", host.to_ascii_lowercase()),
        None => host.to_ascii_lowercase(),
    })
}

/// Adresse IP d'un serveur DNS (IPv4 ou IPv6), rendue sous sa forme canonique.
fn clean_dns_server(raw: &str) -> Result<String, ApiError> {
    raw.trim().parse::<std::net::IpAddr>().map(|ip| ip.to_string()).map_err(|_| {
        ApiError::BadRequest("The DNS server must be an IP address, for example 10.0.0.2.".into())
    })
}

/// URL des agents quand `server_host` remplace l'hôte de `base_url` : en
/// `https://` (le serveur ne sert que HTTPS), même port, sauf port donné dans
/// `host`.
fn url_with_host(base_url: Option<&str>, host: &str) -> String {
    let base = base_url.map(str::trim).filter(|b| !b.is_empty()).unwrap_or("https://x");
    let rest = base.split_once("://").map_or(base, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let base_port = authority
        .rsplit_once(':')
        .map(|(_, port)| port)
        .filter(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()));
    match (host.contains(':'), base_port) {
        (false, Some(port)) => format!("https://{host}:{port}"),
        _ => format!("https://{host}"),
    }
}

/// URL telle qu'elle sera écrite, entre apostrophes, dans les scripts.
///
/// Elle vient du navigateur de l'administrateur ; elle finit dans un script
/// exécuté en administrateur du domaine. Rien d'autre qu'une URL `https://`
/// sans apostrophe, guillemet, accent grave ni blanc n'y entre.
fn script_safe_url(url: &str) -> Result<String, ApiError> {
    let url = url.trim().trim_end_matches('/');
    let scheme_ok = url.starts_with("https://");
    let forbidden = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '\'' | '"' | '`' | '$' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}'
            )
    };
    if !scheme_ok || url.chars().any(forbidden) || url.len() > 2048 {
        return Err(ApiError::BadRequest(
            "The server URL must be a plain https:// address.".into(),
        ));
    }
    Ok(url.to_string())
}

/// Arguments de la commande d'installation Windows générée par le serveur,
/// sans l'appel de l'installateur qui les précède.
///
/// La commande a la forme `… & ([scriptblock]::Create(…install.ps1…)) -Token …` :
/// le kit embarque l'installateur, il ne garde que ce qui commence à `-Token`
/// (ce qui précède règle TLS et l'épingle de la session qui télécharge).
pub fn installer_arguments(command: &str) -> Option<&str> {
    command.find(" -Token ").map(|start| command[start..].trim())
}

/// Épingle de la clé du serveur que porte la commande (`-PinnedKey`), vide
/// sans elle. Elle finit entre apostrophes dans un script : seul le format
/// `sha256//<base64>` passe.
fn pinned_key(arguments: &str) -> String {
    let base64 = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
    arguments
        .split_whitespace()
        .skip_while(|word| *word != "-PinnedKey")
        .nth(1)
        .filter(|pin| pin.len() == 52 && pin.starts_with("sha256//") && pin.chars().all(base64))
        .unwrap_or_default()
        .to_string()
}

/// Valeurs substituées dans les modèles de scripts.
pub struct KitParams<'a> {
    pub domain: &'a str,
    pub url: &'a str,
    pub install_args: &'a str,
    pub sha256: &'a str,
    pub token_prefix: &'a str,
    pub target_ou: &'a str,
    pub include_domain_controllers: bool,
    pub security_group: &'a str,
    /// Valeur par défaut de `-AllServers` dans le script.
    pub all_servers: bool,
    pub sysvol_binary: bool,
    /// Serveur DNS à utiliser pour résoudre l'hôte de `url` ; vide : aucun.
    pub dns_server: &'a str,
    /// Port public du canal chiffré des agents ; vide : canal coupé.
    pub agent_port: &'a str,
    /// Épingle de la clé du serveur (`sha256//…`) ; vide : certificat d'une
    /// autorité de confiance.
    pub pinned_key: &'a str,
    pub generated: &'a str,
}

fn b64(text: &str) -> String {
    STANDARD.encode(text.as_bytes())
}

/// Produit `Deploy-DumbMonit.ps1`.
///
/// Les valeurs libres (OU, groupe, arguments) passent en base64 : aucune
/// apostrophe, typographique ou non, ne peut sortir de sa chaîne. Les autres
/// (domaine, URL, empreinte, préfixe) ont été réduites à des caractères sûrs.
/// Le texte commence par une marque d'ordre UTF-8 : Windows PowerShell 5 lit
/// sinon le fichier en ANSI.
pub fn render_deploy_script(params: &KitParams<'_>) -> String {
    let bootstrap = BOOTSTRAP_TEMPLATE
        .replace("__DM_URL__", params.url)
        .replace("__DM_SHA256__", params.sha256)
        // Version du binaire du kit : un agent plus récent (mis à jour par le
        // serveur) n'est jamais rétrogradé par la stratégie de groupe.
        .replace("__DM_VERSION__", env!("CARGO_PKG_VERSION"))
        .replace("__DM_DOMAIN__", params.domain)
        .replace("__DM_DNS_SERVER__", params.dns_server)
        .replace("__DM_INSTALL_ARGS_B64__", &b64(params.install_args));
    let script = DEPLOY_TEMPLATE
        .replace("__DM_TARGET_OU_B64__", &b64(params.target_ou))
        .replace(
            "__DM_INCLUDE_DCS__",
            if params.include_domain_controllers { "true" } else { "false" },
        )
        .replace("__DM_SECURITY_GROUP_B64__", &b64(params.security_group))
        .replace("__DM_ALL_SERVERS__", if params.all_servers { "true" } else { "false" })
        .replace("__DM_SYSVOL__", if params.sysvol_binary { "true" } else { "false" })
        .replace("__DM_DOMAIN__", params.domain)
        .replace("__DM_URL__", params.url)
        .replace("__DM_DNS_SERVER__", params.dns_server)
        .replace("__DM_SHA256__", params.sha256)
        .replace("__DM_TOKEN_PREFIX__", params.token_prefix)
        .replace("__DM_AGENT_PORT__", params.agent_port)
        .replace("__DM_PINNED_KEY__", params.pinned_key)
        .replace("__DM_GENERATED__", params.generated)
        .replace("__DM_INSTALLER_B64__", &b64(INSTALL_PS1))
        .replace("__DM_BOOTSTRAP_B64__", &b64(&bootstrap));
    format!("\u{feff}{script}")
}

/// `POST /api/agent/ad-kit` — jeton de flotte Active Directory et son script.
pub async fn create_kit(
    _: AdminIdentity,
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    ClientIp(ip): ClientIp,
    Json(payload): Json<AdKitPayload>,
) -> ApiResult<(StatusCode, Json<CreatedAdKit>)> {
    let domain = agent::clean_ad_domain(&payload.domain).ok_or_else(|| {
        ApiError::BadRequest(
            "Enter the DNS name of the Active Directory domain, for example corp.example.com."
                .into(),
        )
    })?;
    let target_ou = optional_field(payload.target_ou.as_deref(), "organisational unit")?;
    let security_group = optional_field(payload.security_group.as_deref(), "security group")?;
    if payload.all_servers && security_group.is_some() {
        return Err(ApiError::BadRequest(
            "Covering all servers cannot be combined with a security group.".into(),
        ));
    }
    let expires_in_days = token_validity(payload.expires_in_days);
    // Refusée avant de créer quoi que ce soit, plutôt qu'avec un jeton déjà fait.
    if let Some(url) = payload.base_url.as_deref().filter(|url| !url.trim().is_empty()) {
        script_safe_url(url)?;
    }
    let server_host = match payload.server_host.as_deref().map(str::trim) {
        Some(host) if !host.is_empty() => Some(clean_server_host(host)?),
        _ => None,
    };
    let dns_server = match payload.dns_server.as_deref().map(str::trim) {
        Some(dns) if !dns.is_empty() => Some(clean_dns_server(dns)?),
        _ => None,
    };
    // Le nom saisi remplace l'hôte de l'URL publique : c'est lui que porteront
    // la commande d'installation, le canal chiffré et le kit.
    let base_url = match &server_host {
        Some(host) => Some(url_with_host(payload.base_url.as_deref(), host)),
        None => payload.base_url.clone(),
    };

    // Le jeton est créé par le chemin ordinaire : mêmes contrôles, même
    // journal d'audit, même commande d'installation. Construit depuis du JSON
    // pour suivre les champs que ce chemin gagnera.
    let token_payload: TokenPayload = serde_json::from_value(serde_json::json!({
        "name": agent::ad_folder(&domain),
        "base_url": base_url,
        "reusable": true,
        "max_uses": payload.max_uses.unwrap_or(DEFAULT_MAX_USES),
        "expires_in_days": expires_in_days,
        "relay_id": payload.relay_id,
        "relay_host": payload.relay_host,
    }))
    .map_err(|error| ApiError::Internal(error.into()))?;
    let (_, Json(created)) = ingest::create_token(
        State(state.clone()),
        Authenticated(me.clone()),
        ClientIp(ip),
        // Pas de sondage : le nom du kit n'est pas forcément l'adresse visitée.
        axum::http::HeaderMap::new(),
        Json(token_payload),
    )
    .await?;
    let CreatedToken { mut token, secret, install_windows, .. } = created;

    agent::set_token_ad_domain(&state.pool, token.id, &domain).await?;
    token.ad_domain = Some(domain.clone());
    audit::record(&state.pool, Some(&me.username), "agent_token.ad_kit", Some(&domain), ip).await;

    let arguments = installer_arguments(&install_windows)
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("unexpected install command shape")))?;
    // L'URL que porte la commande est celle que les serveurs utiliseront.
    let url = arguments
        .split_whitespace()
        .skip_while(|word| *word != "-Url")
        .nth(1)
        .map(str::to_string)
        .unwrap_or_default();
    let url = script_safe_url(&url)?;
    let pinned = pinned_key(arguments);
    let sha256 = crate::api::agent_files::sha256_of(&state.config.agent_dir, WINDOWS_BINARY)
        .await
        .unwrap_or_default()
        .unwrap_or_default();
    let generated = chrono::Utc::now().format("%Y-%m-%d %H:%M").to_string();

    // À travers un relais, c'est le port de sa passerelle que les serveurs
    // joignent ; la session TLS va toujours jusqu'au serveur.
    let agent_port = match payload.relay_id {
        Some(relay) => ingest::relay_route(&state, relay, payload.relay_host.as_deref(), None)
            .await?
            .port
            .to_string(),
        None => state.config.agent_dial_port().map(|port| port.to_string()).unwrap_or_default(),
    };
    let script = render_deploy_script(&KitParams {
        domain: &domain,
        url: &url,
        install_args: arguments,
        sha256: &sha256,
        token_prefix: &token.prefix,
        target_ou: target_ou.as_deref().unwrap_or(""),
        include_domain_controllers: payload.include_domain_controllers,
        security_group: security_group.as_deref().unwrap_or(""),
        all_servers: payload.all_servers,
        sysvol_binary: payload.sysvol_binary,
        dns_server: dns_server.as_deref().unwrap_or(""),
        agent_port: &agent_port,
        pinned_key: &pinned,
        generated: &generated,
    });

    Ok((
        StatusCode::CREATED,
        Json(CreatedAdKit {
            folder: agent::ad_folder(&domain),
            token,
            secret,
            script,
            filename: FILENAME,
            install_windows,
            server_url: url,
            dns_server,
        }),
    ))
}

/// `POST /api/agent/tokens/{id}/close` — plus d'inscriptions, sans couper les
/// machines déjà inscrites (voir [`agent::close_enrolment`]).
pub async fn close_token(
    _: AdminIdentity,
    State(state): State<AppState>,
    Authenticated(me): Authenticated,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if agent::close_enrolment(&state.pool, id).await? {
        let subject = id.to_string();
        audit::record(&state.pool, Some(&me.username), "agent_token.closed", Some(&subject), ip)
            .await;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!("Token {id} not found or revoked.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(args: &str) -> KitParams<'_> {
        KitParams {
            domain: "corp.example.com",
            url: "https://dm.example.com",
            install_args: args,
            sha256: "ab".repeat(32).leak(),
            token_prefix: "dmon_12345678",
            target_ou: "OU=Servers,DC=corp,DC=example,DC=com",
            include_domain_controllers: true,
            security_group: "Serveurs l'équipe",
            all_servers: false,
            sysvol_binary: false,
            dns_server: "10.0.0.2",
            agent_port: "9443",
            pinned_key: "sha256//AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            generated: "2026-10-22 12:00",
        }
    }

    /// Décode la chaîne base64 qui suit `marker` dans un script : le texte
    /// entre les deux apostrophes suivantes.
    fn decode(script: &str, marker: &str) -> String {
        let after = &script[script.find(marker).expect("repère") + marker.len()..];
        let start = after.find('\'').expect("début de chaîne") + 1;
        let end = start + after[start..].find('\'').expect("fin de chaîne");
        String::from_utf8(STANDARD.decode(&after[start..end]).expect("base64")).expect("utf-8")
    }

    #[test]
    fn the_installer_arguments_are_those_of_the_generated_command() {
        let command = "& ([scriptblock]::Create((irm https://dm/install.ps1))) -Token dmon_x \
                       -Url https://dm -Sha256 windows-x86_64:abc";
        assert_eq!(
            installer_arguments(command),
            Some("-Token dmon_x -Url https://dm -Sha256 windows-x86_64:abc")
        );
        // Une autre forme d'appel garde ce qui commence à -Token.
        assert_eq!(installer_arguments("installer.exe -Token t -Url u"), Some("-Token t -Url u"));
        assert_eq!(installer_arguments("nothing here"), None);
        // L'épingle passe, une valeur qui pourrait sortir de sa chaîne non.
        let pin = "sha256//AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        assert_eq!(pinned_key(&format!("-Token t -Url u -PinnedKey {pin} -Sha256 x")), pin);
        assert_eq!(pinned_key("-Token t -PinnedKey sha256//A';calc;'"), "");
        assert_eq!(pinned_key("-Token t -Url u"), "");
    }

    #[test]
    fn the_kit_keeps_the_encrypted_agent_channel_of_the_install_command() {
        // La commande vient de `ingest::install_parameters_for` : canal chiffré et
        // empreinte épinglée passent tels quels dans le script de la tâche.
        let pin = "a".repeat(64);
        let command = format!(
            "& ([scriptblock]::Create((irm https://dm/install.ps1))) -Token dmon_x -Url https://dm \
             -Sha256 windows-x86_64:abc -TlsUrl https://dm:8443 -CaPin {pin}"
        );
        let arguments = installer_arguments(&command).expect("arguments");
        assert!(
            arguments.ends_with(&format!("-TlsUrl https://dm:8443 -CaPin {pin}")),
            "{arguments}"
        );
    }

    #[test]
    fn the_script_carries_every_value_and_no_placeholder() {
        let args = "-Token dmon_secret -Url https://dm.example.com -Sha256 windows-x86_64:00";
        let script = render_deploy_script(&params(args));

        assert!(script.starts_with('\u{feff}'), "marque d'ordre pour Windows PowerShell 5");
        assert!(!script.contains("__DM_"), "un paramètre n'a pas été remplacé");
        assert!(script.contains("$Domain         = 'corp.example.com'"));
        assert!(script.contains("$Url            = 'https://dm.example.com'"));
        assert!(script.contains("$DnsServer      = '10.0.0.2'"));
        assert!(script.contains("$AgentPort      = '9443'"), "le vrai port du canal des agents");
        let pin = "$PinnedKey      = 'sha256//AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='";
        assert!(script.contains(pin), "la clé du serveur, pour le téléchargement du binaire");
        assert!(script.contains("[bool]::Parse('true')"), "contrôleurs de domaine inclus");
        assert!(script.contains("[bool]::Parse('false')"), "pas de binaire dans SYSVOL");
        assert!(
            script.contains("[switch]$AllServers = [bool]::Parse('false')"),
            "-AllServers par défaut du kit"
        );
        // Le jeton n'apparaît pas en clair : il n'est que dans le script de la
        // tâche, encodé, lui-même encodé dans celui-ci.
        assert!(!script.contains("dmon_secret"));

        let bootstrap = decode(&script, "$BootstrapB64");
        assert!(!bootstrap.contains("__DM_"), "un paramètre du script de tâche manque");
        assert!(bootstrap.contains("$Domain         = 'corp.example.com'"));
        assert_eq!(decode(&bootstrap, "$InstallArgsB64"), args);
        // Un agent mis à jour par le serveur, plus récent que le kit, reste en
        // place : la stratégie de groupe ne le rétrograde pas.
        let version = format!("$KitVersion     = '{}'", env!("CARGO_PKG_VERSION"));
        assert!(bootstrap.contains(&version), "version du kit");
        assert!(bootstrap.contains("($current -ge $kit)"));

        // Les champs libres voyagent encodés : l'apostrophe ne s'échappe pas.
        assert_eq!(decode(&script, "[string]$SecurityGroup"), "Serveurs l'équipe");
        assert_eq!(decode(&script, "[string]$TargetOU"), "OU=Servers,DC=corp,DC=example,DC=com");
        assert_eq!(decode(&script, "$InstallerB64"), INSTALL_PS1);
    }

    #[test]
    fn all_servers_becomes_the_default_of_the_script_without_leaving_a_placeholder() {
        let mut kit = params("-Token t -Url https://dm.example.com");
        kit.all_servers = true;
        kit.security_group = "";
        let script = render_deploy_script(&kit);
        assert!(!script.contains("__DM_"), "un paramètre n'a pas été remplacé");
        assert!(script.contains("[switch]$AllServers = [bool]::Parse('true')"));
    }

    #[test]
    fn a_missing_validity_gets_the_default_and_zero_means_never() {
        assert_eq!(token_validity(None), Some(DEFAULT_VALIDITY_DAYS));
        assert_eq!(token_validity(Some(0)), None);
        assert_eq!(token_validity(Some(-5)), None);
        assert_eq!(token_validity(Some(30)), Some(30));
        assert_eq!(token_validity(Some(365)), Some(365));
        let payload: AdKitPayload =
            serde_json::from_str(r#"{"domain": "corp.example.com"}"#).unwrap();
        assert_eq!(token_validity(payload.expires_in_days), Some(DEFAULT_VALIDITY_DAYS));
        assert!(!payload.all_servers);
        assert_eq!(payload.max_uses, None, "le plafond par défaut est posé à la création");
        let null: AdKitPayload =
            serde_json::from_str(r#"{"domain": "corp.example.com", "expires_in_days": null}"#)
                .unwrap();
        assert_eq!(token_validity(null.expires_in_days), Some(DEFAULT_VALIDITY_DAYS));
    }

    #[test]
    fn the_deployment_script_does_what_the_wizard_promises() {
        // Prérequis, simulation, GPO idempotente, tâche immédiate SYSTEM,
        // filtrage, liens, SYSVOL et retrait.
        for needle in [
            "SupportsShouldProcess = $true",
            "Get-Module -ListAvailable -Name $module",
            "-512\"",
            "New-GPO -Name $GpoName",
            "Get-GPO -Name $GpoName",
            "ImmediateTaskV2",
            "runAs=\"NT AUTHORITY\\System\"",
            "{AADCED64-746C-4633-A97C-D61349046527}",
            "Set-GPPermission",
            "New-GPLink",
            "[string]$TargetOU",
            "[switch]$IncludeDomainControllers",
            "[string]$SecurityGroup",
            "[switch]$UseSysvol",
            "Unblock-File .\\Deploy-DumbMonit.ps1; powershell -NoProfile -ExecutionPolicy Bypass -File .\\Deploy-DumbMonit.ps1",
            "Continue? (Y/n)",
            "[switch]$Yes",
            "[switch]$Remove",
            "Remove-GPO",
            "SetAccessRuleProtection($true, $false)",
        ] {
            assert!(DEPLOY_TEMPLATE.contains(needle), "Deploy-DumbMonit.ps1 : {needle}");
        }
        for needle in [
            "Write-EventLog",
            "Get-FileHash",
            "-EncodedCommand",
            "Hide-Secrets",
            "-HostName",
            "ad_ou",
            "-BinPath",
            "-Uninstall",
        ] {
            assert!(BOOTSTRAP_TEMPLATE.contains(needle), "Install-DumbMonitAgent.ps1 : {needle}");
        }
    }

    #[test]
    fn a_url_that_could_break_out_of_its_string_is_refused() {
        assert_eq!(
            script_safe_url("https://dm.example.com/").ok().as_deref(),
            Some("https://dm.example.com")
        );
        assert!(script_safe_url("https://10.0.0.5:8080").is_ok());
        for bad in [
            "",
            "http://10.0.0.5:8080",
            "ftp://dm",
            "https://dm'; Remove-Item C:\\ -Recurse; '",
            "https://dm\u{2019}x",
            "https://dm/$(calc)",
            "https://d m",
            "https://dm`n",
        ] {
            assert!(script_safe_url(bad).is_err(), "{bad:?} doit être refusée");
        }
    }

    #[test]
    fn the_server_name_must_be_a_plain_dns_name_or_address() {
        assert_eq!(
            clean_server_host(" DumbMonit.Corp.Example.com. ").ok().unwrap(),
            "dumbmonit.corp.example.com"
        );
        assert_eq!(clean_server_host("10.0.0.5:8443").ok().unwrap(), "10.0.0.5:8443");
        for bad in [
            "",
            "https://dm",
            "dm/path",
            "dm name",
            "dm'x",
            "-dm.lan",
            "dm..lan",
            "dm:0",
            "dm:99999",
            "dm:abc",
            "dm$x",
        ] {
            assert!(clean_server_host(bad).is_err(), "{bad:?} doit être refusé");
        }
    }

    #[test]
    fn the_dns_server_must_be_an_ip_address() {
        assert_eq!(clean_dns_server(" 10.0.0.2 ").ok().unwrap(), "10.0.0.2");
        assert!(clean_dns_server("::1").is_ok());
        assert!(clean_dns_server("dns.corp.lan").is_err());
        assert!(clean_dns_server("10.0.0.2'; calc").is_err());
    }

    #[test]
    fn the_server_name_replaces_the_host_of_the_public_url() {
        let url = |base, host| url_with_host(Some(base), host);
        assert_eq!(url("https://old.example.com", "dm.corp.lan"), "https://dm.corp.lan");
        assert_eq!(url("https://10.0.0.1:8080", "dm.corp.lan"), "https://dm.corp.lan:8080");
        assert_eq!(url("http://10.0.0.1:8080", "dm.corp.lan:8443"), "https://dm.corp.lan:8443");
        assert_eq!(url_with_host(None, "dm.corp.lan"), "https://dm.corp.lan");
    }

    #[test]
    fn free_fields_are_trimmed_and_bounded() {
        assert!(matches!(optional_field(Some("  "), "x"), Ok(None)));
        assert!(matches!(optional_field(None, "x"), Ok(None)));
        assert!(
            matches!(optional_field(Some(" OU=A,DC=b "), "x"), Ok(Some(ref v)) if v == "OU=A,DC=b")
        );
        assert!(optional_field(Some("a\nb"), "x").is_err());
        assert!(optional_field(Some(&"a".repeat(MAX_FIELD_LEN + 1)), "x").is_err());
    }
}
