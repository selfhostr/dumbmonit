use std::collections::BTreeMap;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use dumbmonit_proto::{Credential, CredentialInput, Target, TargetId};
use serde::{Deserialize, Serialize};

use crate::api::targets_bulk::{WithChannels, check_channels};
use crate::api::{ApiError, ApiResult};
use crate::auth::clients;
use crate::auth::middleware::Identity;
use crate::auth::teams::{Access, Level, TeamAccess};
use crate::collectors::relay::{self, JobResult};
use crate::db;
use crate::db::multisite::MultisiteConfig;
use crate::state::AppState;
use crate::web::targets::forget_alerts;

// Descendus dans le serveur : la configuration en fichiers oublie aussi les
// cibles qu'elle retire.
pub(crate) use crate::web::targets::{forget, forget_alerts_of};

/// Période d'interrogation minimale. En dessous, on sature l'équipement surveillé
/// plus qu'on ne l'observe — et la contrainte est aussi posée en base.
const MIN_INTERVAL_SECS: u64 = 10;
const DEFAULT_INTERVAL_SECS: u64 = 60;
/// Période maximale : une semaine. Au-delà, l'équipement passerait pour muet.
const MAX_INTERVAL_SECS: u64 = 7 * 24 * 3600;
/// Longueur maximale de la note libre d'un moniteur.
const MAX_NOTE_CHARS: usize = 2000;

/// Longueur maximale d'un nom, en caractères. Un nom devient une étiquette
/// `host` sur chaque échantillon : VictoriaMetrics plafonne les valeurs
/// d'étiquette à 4096 octets et rejette silencieusement tout le lot au-delà —
/// bien avant, un nom de plusieurs centaines de caractères n'est plus un nom.
const MAX_NAME_CHARS: usize = 200;
/// Longueur maximale d'une adresse : celle d'un nom d'hôte DNS complet.
const MAX_ADDRESS_CHARS: usize = 253;
/// Longueur maximale d'un nom de dossier, comme pour le groupe d'une page de
/// statut (même usage, même limite).
const MAX_GROUP_NAME_CHARS: usize = 60;

/// Représentation d'une cible renvoyée par l'API.
///
/// Le secret n'y figure jamais : seuls son type, sa présence et les parties
/// non secrètes de l'identifiant (utilisateur, identifiant de jeton) sont
/// exposés, ce qui suffit à l'interface pour pré-remplir le formulaire.
#[derive(Debug, Serialize)]
pub struct TargetView {
    pub id: TargetId,
    pub name: String,
    pub address: String,
    pub kind: String,
    pub profile_id: Option<String>,
    pub parent_id: Option<TargetId>,
    /// Agent relais qui interroge cet équipement à la place du serveur ; `None`
    /// pour une cible interrogée en direct.
    pub via_agent: Option<TargetId>,
    /// Groupe de relais qui interroge cet équipement (au lieu d'un relais
    /// choisi) ; `None` : aucun (voir `api/relay_groups.rs`).
    pub relay_group_id: Option<i64>,
    /// Relais du groupe qui l'interroge en ce moment ; `None` : aucun relais du
    /// groupe n'est disponible (ou pas de groupe).
    pub relay_group_agent: Option<TargetId>,
    pub interval_secs: u64,
    pub enabled: bool,
    /// Contrôle des failles connues (CVE) actif pour cet équipement ; vrai par
    /// défaut (voir `api/cves.rs`).
    pub cve_scan: bool,
    pub tags: BTreeMap<String, String>,
    pub credential_kind: String,
    /// Un secret est enregistré : le formulaire l'annonce, laisser le champ
    /// vide le garde.
    pub has_secret: bool,
    /// Parties non secrètes de l'identifiant, sous les clés des champs du
    /// formulaire (`username`, `token_id`, `auth_protocol`…). Jamais un secret ;
    /// vide pour un lecteur.
    pub credential_public: BTreeMap<String, String>,
    /// Dossier plat et libre, affiché sur `/targets`. Vide : aucun dossier.
    pub group_name: String,
    /// Note libre, pour les humains (migration 0263). Vide : aucune.
    pub note: String,
    /// Date de création (UTC, sans suffixe).
    pub created_at: Option<String>,
    /// Rang manuel (drag, Haut/Bas), départagé par l'interface seulement entre
    /// cibles de même état et de même dossier.
    pub position: i64,
    /// Gestion par les étiquettes Docker d'un agent ; `None` : moniteur libre.
    pub managed: Option<db::targets::Managed>,
    /// Emplacement affecté sur la carte du monde ; `None` : aucun (la cible
    /// peut s'y trouver quand même par son site, voir `api/locations.rs`).
    pub location_id: Option<i64>,
    /// Emplacements multiples (serveur, agents relais) et quorum ; `None` :
    /// sondé d'un seul endroit (voir [`crate::multisite`]).
    pub multisite: Option<MultisiteConfig>,
    /// Mode MSP : le client de l'équipement (client par défaut, `1`, sinon).
    pub client_id: i64,
    /// Canaux de notification propres au moniteur (migration 0282) ; vide :
    /// ceux de ses règles (voir `db::target_channels`).
    pub channels: Vec<i64>,
    pub last_probe_at: Option<String>,
    pub last_error: Option<String>,
    /// Nature de `last_error` : `down` (équipement injoignable) ou `config`
    /// (erreur de notre côté : identifiants, adresse, option). L'interface
    /// affiche « Misconfigured » plutôt que « Unreachable » dans le second cas.
    pub error_kind: Option<&'static str>,
}

/// Longueur maximale d'une valeur de `credential_public`.
const MAX_PUBLIC_LEN: usize = 200;

/// Une valeur de `credential_public` doit rester courte, sur une ligne et sans
/// armure PEM : un certificat ou un texte long n'a rien à y faire (l'interface
/// l'afficherait tel quel). Ce qui ne passe pas est simplement omis.
fn is_short_public(value: &str) -> bool {
    value.len() <= MAX_PUBLIC_LEN && !value.contains(['\n', '\r']) && !value.contains("-----BEGIN")
}

/// Classe un message d'erreur de sonde d'après son préfixe.
///
/// Seul le texte est conservé en base ; les préfixes proviennent de l'affichage
/// de `ProbeError`, dont `means_down` fait la même distinction.
fn error_kind(message: &str) -> &'static str {
    if db::targets::error_means_down(message) || db::targets::error_means_service_down(message) {
        "down"
    } else {
        "config"
    }
}

impl TargetView {
    fn new(target: Target, status: Option<db::targets::TargetStatus>) -> Self {
        let (last_probe_at, last_error, via_agent, managed, note, created_at) = match status {
            Some(status) => (
                status.last_probe_at,
                status.last_error,
                status.via_agent,
                status.managed,
                status.note,
                status.created_at,
            ),
            None => (None, None, None, None, String::new(), None),
        };
        let error_kind = last_error.as_deref().map(error_kind);
        Self {
            id: target.id,
            name: target.name,
            address: target.address,
            kind: target.kind,
            profile_id: target.profile_id,
            parent_id: target.parent_id,
            via_agent,
            relay_group_id: None,
            relay_group_agent: None,
            interval_secs: target.interval.as_secs(),
            enabled: target.enabled,
            cve_scan: true,
            tags: target.tags,
            credential_kind: target.credential.kind_label().to_string(),
            has_secret: target.credential.has_secret(),
            credential_public: target
                .credential
                .public_fields()
                .into_iter()
                .filter(|(_, value)| is_short_public(value))
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
            group_name: target.group_name,
            note,
            created_at,
            position: target.position,
            managed,
            location_id: None,
            multisite: None,
            client_id: crate::auth::clients::DEFAULT_CLIENT,
            channels: Vec::new(),
            last_probe_at,
            last_error,
            error_kind,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct TargetPayload {
    pub name: String,
    pub address: String,
    pub kind: String,
    /// Absent lors d'une modification signifie « conserver le profil détecté »,
    /// comme pour `credential` ; une chaîne vide l'efface, et la détection
    /// repartira à la prochaine occasion.
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<TargetId>,
    /// Agent relais (cible de type `agent` ayant déclaré `relay: true`) qui
    /// interroge cet équipement depuis son propre réseau. `null` : interrogation
    /// directe par le serveur. Absent lors d'une modification : conserver le
    /// relais enregistré, comme pour `profile_id` — un client qui ne connaît
    /// pas encore ce champ ne doit pas le défaire en passant par là.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub via_agent: Option<Option<TargetId>>,
    #[serde(default)]
    pub interval_secs: Option<u64>,
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Contrôle des failles connues (CVE) de cet équipement. Absent : inchangé
    /// (actif à la création).
    #[serde(default)]
    pub cve_scan: Option<bool>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
    /// Dossier plat et libre ; vide ou `null` : aucun dossier. Absent lors d'une
    /// modification : conserver le dossier enregistré, comme pour `via_agent` —
    /// un client qui ne connaît pas ce champ (script, ancienne interface) ne doit
    /// pas sortir la cible de son dossier en la modifiant.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub group_name: Option<Option<String>>,
    /// Note libre. Absente lors d'une modification : conservée ; vide : effacée.
    #[serde(default)]
    pub note: Option<String>,
    /// Emplacement de la carte du monde ; `null` : aucun. Absent lors d'une
    /// modification : conserver l'affectation, comme pour `group_name`.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub location_id: Option<Option<i64>>,
    /// Sonde depuis plusieurs emplacements ; `null` : un seul. Absent lors d'une
    /// modification : conserver le réglage, comme pour `location_id`.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub multisite: Option<Option<MultisiteConfig>>,
    /// Absent lors d'une modification signifie « conserver le secret enregistré ».
    /// Présent avec un secret vide ou absent (mot de passe, secret du jeton,
    /// phrase de passe), même chose pour ce secret-là, tant que l'utilisateur ou
    /// l'identifiant de jeton n'a pas changé : voir [`CredentialInput::resolve`].
    ///
    /// Renommer une cible ou changer sa période est bien plus fréquent que changer
    /// ses identifiants : imposer de ressaisir la community à chaque édition serait
    /// une friction inutile. Pour effacer un secret, envoyer explicitement
    /// `{"type": "none"}`.
    #[serde(default)]
    pub credential: Option<CredentialInput>,
    /// Mode MSP : le client de l'équipement. Absent à la création : celui de la
    /// vue de l'administrateur, ou le seul client du compte, sinon le client par
    /// défaut. Absent à la modification : inchangé ; seul l'administrateur MSP
    /// le change.
    #[serde(default)]
    pub client_id: Option<i64>,
}

/// Note libre nettoyée (espaces de bord retirés) ; `None` : absente, à conserver.
fn clean_note(note: Option<&String>) -> ApiResult<Option<String>> {
    let Some(note) = note else { return Ok(None) };
    let note = note.trim();
    if note.chars().count() > MAX_NOTE_CHARS {
        return Err(ApiError::BadRequest(format!(
            "The note must be at most {MAX_NOTE_CHARS} characters."
        )));
    }
    Ok(Some(note.to_string()))
}

/// Forme des options du tunnel SSH, vérifiée à l'enregistrement plutôt qu'à la
/// première sonde : `ssh_tunnel` = `utilisateur@bastion[:port]` (port 1-65535,
/// nom d'hôte ou adresse IP), `ssh_tunnel_fingerprint` = `SHA256:` suivi des
/// 43 caractères base64 qu'affiche `ssh-keygen -lf`.
fn check_tunnel_format(tags: &BTreeMap<String, String>) -> ApiResult<()> {
    let bad = |message: String| Err(ApiError::BadRequest(message));
    if let Some(raw) = tags.get("ssh_tunnel").map(|v| v.trim()).filter(|v| !v.is_empty()) {
        let Some((user, rest)) = raw.split_once('@') else {
            return bad(format!("\"ssh_tunnel\" must read \"user@bastion[:port]\", got \"{raw}\"."));
        };
        if user.is_empty() || user.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return bad("\"ssh_tunnel\" needs a user name before the @.".into());
        }
        let (host, port) = match rest.strip_prefix('[') {
            // IPv6 entre crochets : `[fd00::1]:2222`.
            Some(inner) => match inner.split_once(']') {
                Some((host, tail)) => (host, tail.strip_prefix(':')),
                None => return bad(format!("\"ssh_tunnel\": unclosed bracket in \"{rest}\".")),
            },
            None => match rest.rsplit_once(':') {
                Some((host, port)) if !host.contains(':') => (host, Some(port)),
                _ => (rest, None),
            },
        };
        let ip = host.parse::<std::net::IpAddr>().is_ok();
        let name_ok = !host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            });
        if !ip && !name_ok {
            return bad(format!(
                "\"ssh_tunnel\": \"{host}\" is not a valid host name or IP address."
            ));
        }
        if let Some(port) = port
            && !port.parse::<u16>().is_ok_and(|port| port >= 1)
        {
            return bad(format!(
                "\"ssh_tunnel\": the port must be between 1 and 65535, got \"{port}\"."
            ));
        }
    }
    if let Some(raw) =
        tags.get("ssh_tunnel_fingerprint").map(|v| v.trim()).filter(|v| !v.is_empty())
    {
        let digest = raw.strip_prefix("SHA256:").map(|d| d.trim_end_matches('='));
        let valid = digest.is_some_and(|d| {
            d.len() == 43 && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
        });
        if !valid {
            return bad(
                "\"ssh_tunnel_fingerprint\" takes a SHA256 fingerprint as ssh-keygen -lf prints \
                 it: SHA256: followed by 43 characters."
                    .into(),
            );
        }
    }
    Ok(())
}

/// Les secrets du tunnel SSH citent une variable globale qui existe et qui est
/// secrète : une variable ordinaire ne se développe pas dans une option secrète
/// (le tunnel échouerait) et sa valeur, elle, est lisible par l'API.
pub(super) async fn check_tunnel_secrets(
    state: &AppState,
    tags: &BTreeMap<String, String>,
) -> ApiResult<()> {
    let cited: Vec<(&str, String)> = ["ssh_tunnel_password", "ssh_tunnel_key"]
        .into_iter()
        .filter_map(|key| {
            let value = tags.get(key)?;
            let name = dumbmonit_server::variables::references(value).into_iter().next()?;
            Some((key, name))
        })
        .collect();
    if cited.is_empty() {
        return Ok(());
    }
    let all = dumbmonit_server::variables::list(&state.pool, &state.cipher).await?;
    for (key, name) in cited {
        let reference = dumbmonit_server::variables::reference(&name);
        match all.iter().find(|variable| variable.name == name) {
            None => {
                return Err(ApiError::BadRequest(format!(
                    "\"{key}\" cites {reference}, which does not exist: create it in Settings, \
                     Monitoring, Variables."
                )));
            }
            Some(variable) if !variable.secret => {
                return Err(ApiError::BadRequest(format!(
                    "\"{key}\" cites {reference}, which is not a secret variable: mark it \
                     secret first."
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

impl TargetPayload {
    /// Validation d'une cible neuve : aucun secret enregistré à reprendre.
    pub(super) fn validate(
        self,
        state: &AppState,
        id: Option<TargetId>,
    ) -> ApiResult<db::targets::TargetInput> {
        self.validate_with(state, id, None).map(|(input, _)| input)
    }

    /// Validation, `saved` étant l'identifiant déjà enregistré : un secret laissé
    /// vide le reprend. Le booléen rendu dit si un secret enregistré a été repris
    /// (l'appelant vérifie alors que la destination n'a pas changé).
    pub(super) fn validate_with(
        self,
        state: &AppState,
        id: Option<TargetId>,
        saved: Option<&Credential>,
    ) -> ApiResult<(db::targets::TargetInput, bool)> {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            return Err(ApiError::BadRequest("Name is required.".into()));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(ApiError::BadRequest(format!(
                "The name must be at most {MAX_NAME_CHARS} characters."
            )));
        }
        let address = self.address.trim().to_string();
        if address.is_empty() {
            return Err(ApiError::BadRequest("Address is required.".into()));
        }
        if address.chars().count() > MAX_ADDRESS_CHARS {
            return Err(ApiError::BadRequest(format!(
                "The address must be at most {MAX_ADDRESS_CHARS} characters."
            )));
        }
        if state.collectors.get(&self.kind).is_none() {
            // Le type d'un paquet communautaire absent : dire lequel installer.
            if let Some(message) = dumbmonit_collectors::pack_to_install(&self.kind) {
                return Err(ApiError::BadRequest(message));
            }
            return Err(ApiError::BadRequest(format!(
                "Unknown monitor type \"{}\" (available: {})",
                self.kind,
                state.collectors.kinds().join(", ")
            )));
        }

        // Un planning ou une durée illisibles se refusent ici plutôt que de laisser
        // un moniteur muet : l'erreur dit quel réglage corriger.
        if self.kind == crate::collectors::push::KIND {
            crate::collectors::push::Settings::from_tags(&self.tags)
                .map_err(|error| ApiError::BadRequest(error.to_string()))?;
        }
        if self.kind == crate::collectors::agent::scripts::KIND {
            crate::collectors::agent::scripts::validate_tags(&self.tags)
                .map_err(ApiError::BadRequest)?;
        }
        // Tunnel SSH : le secret du bastion ne s'écrit jamais en clair dans une
        // option (les options ne sont pas chiffrées), seulement comme référence à
        // une variable globale, chiffrée et jamais renvoyée.
        for key in ["ssh_tunnel_password", "ssh_tunnel_key"] {
            let Some(value) = self.tags.get(key).map(|value| value.trim()) else { continue };
            let names = dumbmonit_server::variables::references(value);
            let single =
                names.len() == 1 && value == dumbmonit_server::variables::reference(&names[0]);
            if !value.is_empty() && !single {
                return Err(ApiError::BadRequest(format!(
                    "\"{key}\" takes the reference of a secret global variable, such as \
                     {{$BASTION_KEY}}: create it in Settings, Monitoring, Variables."
                )));
            }
        }

        check_tunnel_format(&self.tags)?;

        let group_name = self.group_name.flatten().unwrap_or_default().trim().to_string();
        if group_name.chars().count() > MAX_GROUP_NAME_CHARS {
            return Err(ApiError::BadRequest(format!(
                "The folder name must be at most {MAX_GROUP_NAME_CHARS} characters."
            )));
        }

        let interval_secs = self.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS);
        if interval_secs < MIN_INTERVAL_SECS {
            return Err(ApiError::BadRequest(format!(
                "The polling interval must be at least {MIN_INTERVAL_SECS} seconds."
            )));
        }
        if interval_secs > MAX_INTERVAL_SECS {
            return Err(ApiError::BadRequest(format!(
                "The polling interval must be at most {MAX_INTERVAL_SECS} seconds (7 days)."
            )));
        }

        // Une cible qui se déclare son propre parent créerait une dépendance
        // circulaire, et donc une alerte éternellement supprimée.
        if let (Some(id), Some(parent_id)) = (id, self.parent_id)
            && id == parent_id
        {
            return Err(ApiError::BadRequest("A monitor cannot be its own parent.".into()));
        }
        let via_agent = self.via_agent.flatten();
        if let (Some(id), Some(via_agent)) = (id, via_agent)
            && id == via_agent
        {
            return Err(ApiError::BadRequest("A monitor cannot relay itself.".into()));
        }
        // Une machine à agent n'est jamais interrogée : ses mesures arrivent en
        // poussée. Le relais par lequel elle se connecte (sa passerelle) est
        // constaté par le serveur, pas saisi : la valeur envoyée est ignorée et
        // l'enregistrement garde celle qui est rangée.
        let via_agent = if self.kind == "agent" { None } else { via_agent };
        // Même chose pour un heartbeat : c'est le travail qui appelle le serveur,
        // et le relais ne connaît pas ce type.
        if via_agent.is_some() && self.kind == crate::collectors::push::KIND {
            return Err(ApiError::BadRequest(
                "A heartbeat is called by the job itself: it cannot be reached through a relay."
                    .into(),
            ));
        }
        // La surveillance d'un site garde ses instantanés sur le serveur : un
        // relais ne sait pas la faire.
        if via_agent.is_some()
            && (self.kind == crate::webchange::KIND || self.kind == crate::website::KIND)
        {
            return Err(ApiError::BadRequest(
                "Website checks run on the server itself: they cannot go through a relay.".into(),
            ));
        }
        // Le scénario de navigateur passe par le conteneur du serveur.
        if via_agent.is_some() && self.kind == crate::browser::KIND {
            return Err(ApiError::BadRequest(
                "Browser scenarios run on the browser sidecar of the server: they cannot go \
                 through a relay."
                    .into(),
            ));
        }

        let (credential, reused_secret) = match self.credential {
            Some(credential) => {
                let resolved = credential
                    .resolve(saved)
                    .map_err(|error| ApiError::BadRequest(format!("Credential: {error}")))?;
                (Some(resolved.credential), resolved.reused_secret)
            }
            None => (None, false),
        };

        let input = db::targets::TargetInput {
            name,
            address,
            kind: self.kind,
            profile_id: self.profile_id.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()),
            parent_id: self.parent_id,
            via_agent,
            interval: Duration::from_secs(interval_secs),
            enabled: self.enabled.unwrap_or(true),
            tags: self.tags,
            group_name,
            credential,
        };
        Ok((input, reused_secret))
    }
}

/// Pour un compte restreint par ses équipes : l'équipement doit rester dans un
/// dossier qu'il gère, et ne peut dépendre (parent, relais) que d'équipements
/// qu'il voit — sans quoi on pourrait sonder l'existence des autres.
async fn check_team_placement(
    state: &AppState,
    access: &Access,
    input: &db::targets::TargetInput,
) -> ApiResult<()> {
    if !access.is_scoped() {
        return Ok(());
    }
    if access.folder_level(&input.group_name) < Some(Level::Manage) {
        return Err(ApiError::Forbidden(
            "Your teams do not let you put targets in this folder.".into(),
        ));
    }
    for linked in [input.parent_id, input.via_agent].into_iter().flatten() {
        if !access.can_see(&state.pool, linked).await? {
            return Err(ApiError::BadRequest("The linked target does not exist.".into()));
        }
    }
    Ok(())
}

pub async fn list(
    Identity(who): Identity,
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<TargetView>>> {
    let visible = access.visible_targets(&state.pool).await?;
    let mut targets = db::targets::list(&state.pool, &state.cipher).await?;
    if let Some(visible) = &visible {
        targets.retain(|target| visible.contains(&target.id));
    }
    let mut statuses = db::targets::statuses(&state.pool).await?;
    let places = super::locations::assignments(&state.pool).await?;
    let mut multisite = db::multisite::all(&state.pool).await?;
    let owners = clients::target_clients(&state.pool).await?;
    let cve_off = db::targets::cve_scan_off(&state.pool).await?;
    let mut channels = db::target_channels::all(&state.pool).await?;
    let relay_groups = db::relay_groups::target_views(&state.pool).await?;
    let admin = who.is_admin();
    let wall = who.is_wall();
    Ok(Json(
        targets
            .into_iter()
            .map(|target| {
                let target_id = target.id;
                let status = statuses.remove(&target.id);
                let location = places.get(&target.id).copied();
                let sites = multisite.remove(&target.id);
                let client = owners.get(&target.id).copied();
                let cve_scan = !cve_off.contains(&target.id);
                let relay_group = relay_groups.get(&target.id).copied();
                TargetView::new(target, status)
                    .at(location)
                    .sites(sites)
                    .client(client)
                    .cve(cve_scan)
                    .relay_group(relay_group)
                    .with_channels(channels.remove(&target_id).unwrap_or_default())
                    .for_reader(admin)
                    .for_wall(wall)
            })
            .collect(),
    ))
}

pub async fn get_one(
    Identity(who): Identity,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<TargetView>> {
    let target = load(&state, id).await?;
    let status = db::targets::statuses(&state.pool).await?.remove(&id);
    let location = super::locations::location_of(&state.pool, id).await?;
    let sites = db::multisite::get(&state.pool, id).await?;
    let client = clients::target_client(&state.pool, id).await?;
    let cve_scan = db::targets::cve_scan_of(&state.pool, id).await?;
    let channels = db::target_channels::of(&state.pool, id).await?;
    let relay_group = db::relay_groups::target_view(&state.pool, id).await?;
    Ok(Json(
        TargetView::new(target, status)
            .at(location)
            .sites(sites)
            .client(client)
            .cve(cve_scan)
            .relay_group(relay_group)
            .with_channels(channels)
            .for_reader(who.is_admin()),
    ))
}

/// Valeur substituée à ce qui ressemble à un secret, pour qui n'administre pas.
pub const REDACTED: &str = "***";

impl TargetView {
    fn at(mut self, location: Option<i64>) -> Self {
        self.location_id = location;
        self
    }

    fn sites(mut self, multisite: Option<MultisiteConfig>) -> Self {
        self.multisite = multisite;
        self
    }

    fn cve(mut self, cve_scan: bool) -> Self {
        self.cve_scan = cve_scan;
        self
    }

    fn relay_group(mut self, group: Option<db::relay_groups::TargetGroupView>) -> Self {
        self.relay_group_id = group.map(|g| g.group_id);
        self.relay_group_agent = group.and_then(|g| g.agent_id);
        self
    }

    fn client(mut self, client: Option<i64>) -> Self {
        if let Some(client) = client {
            self.client_id = client;
        }
        self
    }

    /// Version de la vue destinée à un écran mural (rôle `wall`) : le mur
    /// affiche le nom, le type et l'état d'un équipement, jamais son adresse,
    /// ses options, sa note ni l'origine de sa déclaration. Ce qu'il ne montre
    /// pas ne lui est pas envoyé ; la forme de la réponse, elle, ne change pas.
    fn for_wall(mut self, wall: bool) -> Self {
        if !wall {
            return self;
        }
        self.address = String::new();
        self.tags.clear();
        self.credential_public.clear();
        self.note = String::new();
        self.managed = None;
        self
    }

    /// Version de la vue destinée à un lecteur : les options dont la clé nomme
    /// un secret (`api_key`, `password`…), les en-têtes d'un moniteur HTTP (un
    /// `Authorization` s'y glisse vite) et le mot de passe d'une adresse
    /// `https://user:pass@hôte` sont masqués. Un administrateur, qui peut
    /// modifier la cible, voit tout : le formulaire renvoie ces valeurs telles
    /// quelles.
    fn for_reader(mut self, admin: bool) -> Self {
        if admin {
            return self;
        }
        self.tags = reader_tags(&self.tags);
        self.credential_public.clear();
        self.address = redact_userinfo(&self.address);
        self
    }
}

/// Options d'une cible telles qu'un lecteur (ou un assistant) peut les voir :
/// voir [`TargetView::for_reader`].
pub fn reader_tags(tags: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    tags.iter()
        .map(|(key, value)| {
            let shown = if dumbmonit_proto::looks_secret(key) || key.eq_ignore_ascii_case("headers")
            {
                REDACTED.to_string()
            } else if key == "steps" {
                reader_steps(value)
            } else {
                redact_userinfo(value)
            };
            (key.clone(), shown)
        })
        .collect()
}

/// Les étapes d'un scénario HTTP (`http_steps`) telles qu'un lecteur les voit :
/// le nom, la méthode et l'URL de chacune, de quoi suivre le dernier passage sur
/// la page du moniteur. En-têtes, corps, vérifications et extractions sont
/// retirés : un jeton ou un mot de passe s'y glisse vite. Un texte illisible est
/// masqué en entier.
fn reader_steps(value: &str) -> String {
    let Ok(steps) = serde_json::from_str::<Vec<serde_json::Value>>(value) else {
        return REDACTED.to_string();
    };
    let shown: Vec<serde_json::Value> = steps
        .iter()
        .map(|step| {
            let field = |key: &str| step.get(key).and_then(|v| v.as_str()).unwrap_or_default();
            let mut shown = serde_json::json!({
                "name": field("name"),
                "method": field("method"),
                "url": redact_userinfo(field("url")),
            });
            // Scénario de navigateur : l'action, sans valeur ni sélecteur.
            if !field("action").is_empty() {
                shown["action"] = field("action").into();
            }
            shown
        })
        .collect();
    serde_json::Value::Array(shown).to_string()
}

/// Masque le mot de passe d'une URL `schéma://user:pass@hôte…`, sans toucher au
/// reste du texte. Une valeur qui n'est pas une URL ressort intacte.
pub fn redact_userinfo(text: &str) -> String {
    let Some(scheme_end) = text.find("://") else { return text.to_string() };
    let rest = &text[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at) = authority.rfind('@') else { return text.to_string() };
    let userinfo = &authority[..at];
    let user = userinfo.split(':').next().unwrap_or_default();
    format!(
        "{}://{}{}{}",
        &text[..scheme_end],
        if userinfo.contains(':') { format!("{user}:{REDACTED}") } else { REDACTED.to_string() },
        &authority[at..],
        &rest[authority_end..]
    )
}

pub async fn create(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Json(WithChannels { target: payload, channels, relay_group_id }): Json<WithChannels>,
) -> ApiResult<(StatusCode, Json<TargetView>)> {
    let relay_group = relay_group_id.flatten();
    if relay_group.is_some() && matches!(payload.via_agent, Some(Some(_))) {
        return Err(ApiError::BadRequest(BOTH_RELAY_AND_GROUP.into()));
    }
    let location = payload.location_id.flatten();
    let multisite = payload.multisite.clone().flatten();
    let wanted_client = payload.client_id;
    let cve_scan = payload.cve_scan.unwrap_or(true);
    let note = clean_note(payload.note.as_ref())?;
    let input = payload.validate(&state, None)?;
    check_tunnel_secrets(&state, &input.tags).await?;
    let client = clients::target_client_for(&state.pool, &access, wanted_client)
        .await
        .map_err(super::clients::api_error)?;
    check_team_placement(&state, &access, &input).await?;
    super::locations::check_location(&state.pool, location).await?;
    check_parent(&state, input.parent_id).await?;
    check_relay(&state, input.via_agent).await?;
    check_pack_relay(&input)?;
    let multisite = check_multisite(&state, None, &input, multisite).await?;
    check_client_links(&state, client, &input, multisite.as_ref()).await?;
    check_relay_group(&state, &input, relay_group, client, multisite.as_ref()).await?;
    let channels = check_channels(&state, client, channels.as_deref()).await?.unwrap_or_default();
    let id = db::targets::create_in(&state.pool, &state.cipher, &input, client)
        .await
        .map_err(duplicate_address_to_conflict)?;
    if location.is_some() {
        super::locations::set_location(&state.pool, &[id], location).await?;
    }
    if multisite.is_some() {
        db::multisite::set(&state.pool, id, multisite.as_ref()).await?;
    }
    if relay_group.is_some() {
        db::relay_groups::set_target_group(&state.pool, id, relay_group).await?;
    }
    if !cve_scan {
        db::targets::set_cve_scan(&state.pool, &[id], false).await?;
    }
    if let Some(note) = note.filter(|note| !note.is_empty()) {
        db::targets::set_note(&state.pool, id, &note).await?;
    }
    if !channels.is_empty() {
        db::target_channels::set(&state.pool, id, &channels).await?;
    }
    let target = load(&state, id).await?;
    crate::packs::apply_thresholds(&state.pool, &target).await;

    // La détection tourne en arrière-plan : l'équipement apparaît immédiatement dans
    // l'interface, et son profil s'y ajoute une seconde plus tard.
    if target.profile_id.is_none() {
        spawn_discovery(state.clone(), id);
    }

    // Le relais fait partie du statut, pas de la cible : sans lui, la réponse
    // dirait `via_agent: null` alors qu'il vient d'être enregistré.
    let status = db::targets::statuses(&state.pool).await?.remove(&id);
    let relay_group = db::relay_groups::target_view(&state.pool, id).await?;
    let view = TargetView::new(target, status)
        .at(location)
        .sites(multisite)
        .client(Some(client))
        .cve(cve_scan)
        .relay_group(relay_group)
        .with_channels(channels);
    Ok((StatusCode::CREATED, Json(view)))
}

pub async fn update(
    Identity(who): Identity,
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
    Json(WithChannels { target: mut payload, channels, relay_group_id }): Json<WithChannels>,
) -> ApiResult<Json<TargetView>> {
    let keep_profile = payload.profile_id.is_none();
    let keep_relay = payload.via_agent.is_none();
    let relay_chosen = matches!(payload.via_agent, Some(Some(_)));
    if relay_chosen && matches!(relay_group_id, Some(Some(_))) {
        return Err(ApiError::BadRequest(BOTH_RELAY_AND_GROUP.into()));
    }
    let keep_group = payload.group_name.is_none();
    let new_location = payload.location_id;
    let new_multisite = payload.multisite.clone();
    let wanted_client = payload.client_id;
    let new_cve_scan = payload.cve_scan;
    let new_note = clean_note(payload.note.as_ref())?;
    let before = load(&state, id).await?;
    // Qui n'administre pas a lu des options masquées : il les renvoie telles quelles.
    if !who.is_admin() {
        super::targets_redaction::restore(&mut payload, &before);
    }
    let current_client =
        clients::target_client(&state.pool, id).await?.ok_or_else(|| not_found(id))?;
    let client = wanted_client.unwrap_or(current_client);
    if client != current_client {
        // Changer de client est un geste d'administrateur MSP : un compte
        // restreint ne sort pas un équipement de chez son client.
        if access.is_scoped() {
            return Err(ApiError::Forbidden(
                "Only an MSP administrator can move a target to another client.".into(),
            ));
        }
        if !clients::exists(&state.pool, client).await? {
            return Err(ApiError::BadRequest("This client does not exist.".into()));
        }
    }
    let multisite_before = db::multisite::get(&state.pool, id).await?;
    // Un moniteur géré ne change que par ses étiquettes, sauf la pause.
    if let Some(managed) = db::targets::managed_get(&state.pool, id).await?
        && !payload_only_toggles(&payload, &before)
    {
        return Err(ApiError::Conflict(super::label_monitors::managed_message(&managed).into()));
    }
    let (mut input, reused_secret) =
        payload.validate_with(&state, Some(id), Some(&before.credential))?;
    check_tunnel_secrets(&state, &input.tags).await?;
    if let Some(location) = new_location {
        super::locations::check_location(&state.pool, location).await?;
    }
    let relay_before = db::targets::relay_of(&state.pool, id).await?;
    if keep_relay || input.kind == "agent" {
        input.via_agent = relay_before;
    }
    // Groupe de relais : celui demandé ; à défaut, celui d'avant, sauf si un
    // relais vient d'être choisi à sa place. Les deux s'excluent.
    let group_before = db::relay_groups::group_of_target(&state.pool, id).await?;
    let group_after = match relay_group_id {
        Some(group) => group,
        None if relay_chosen => None,
        None => group_before,
    };
    let group_after = if input.kind == "agent" { None } else { group_after };
    if group_after.is_some() {
        input.via_agent = None;
    }
    let multisite = match new_multisite {
        Some(multisite) => multisite,
        None => multisite_before.clone(),
    };
    let multisite = check_multisite(&state, Some(id), &input, multisite).await?;
    let agents = |config: &Option<MultisiteConfig>| {
        let mut agents = config.as_ref().map(|c| c.agents.clone()).unwrap_or_default();
        agents.sort_unstable();
        agents.dedup();
        agents
    };
    // Changer de groupe de relais change aussi la destination du secret.
    let sites_moved =
        agents(&multisite_before) != agents(&multisite) || group_before != group_after;
    check_secret_destination(&before, relay_before, &input, reused_secret, sites_moved)?;
    if keep_group {
        input.group_name = before.group_name;
    }
    if keep_profile {
        input.profile_id = before.profile_id;
    }
    check_pack_relay(&input)?;
    // Le garde a vérifié la gestion du dossier d'origine ; un déplacement exige
    // aussi celle du dossier d'arrivée.
    check_team_placement(&state, &access, &input).await?;
    check_parent(&state, input.parent_id).await?;
    check_relay(&state, input.via_agent).await?;
    check_client_links(&state, client, &input, multisite.as_ref()).await?;
    if group_after != group_before {
        check_relay_group(&state, &input, group_after, client, multisite.as_ref()).await?;
    } else if group_after.is_some() && multisite.is_some() {
        return Err(ApiError::BadRequest(GROUP_AND_LOCATIONS.into()));
    }
    let channels = check_channels(&state, client, channels.as_deref()).await?;
    let updated = db::targets::update(&state.pool, &state.cipher, id, &input)
        .await
        .map_err(duplicate_address_to_conflict)?;
    if !updated {
        return Err(not_found(id));
    }
    if client != current_client {
        clients::move_targets(&state.pool, &[id], client)
            .await
            .map_err(super::clients::api_error)?;
    }
    if let Some(location) = new_location {
        super::locations::set_location(&state.pool, &[id], location).await?;
    }
    if let Some(note) = new_note {
        db::targets::set_note(&state.pool, id, &note).await?;
    }
    if let Some(channels) = &channels {
        db::target_channels::set(&state.pool, id, channels).await?;
    }
    if let Some(cve_scan) = new_cve_scan {
        db::targets::set_cve_scan(&state.pool, &[id], cve_scan).await?;
        if cve_scan {
            crate::vulns::request_refresh();
        }
    }
    if multisite != multisite_before {
        db::multisite::set(&state.pool, id, multisite.as_ref()).await?;
    }
    if group_after != group_before {
        db::relay_groups::set_target_group(&state.pool, id, group_after).await?;
    }
    // Mettre en pause promet « ne lève aucune alerte » : ce qui était en cours
    // s'éteint tout de suite, sans notification.
    if before.enabled && !input.enabled {
        forget_alerts(&state, id).await;
    }
    let target = load(&state, id).await?;
    crate::packs::apply_thresholds(&state.pool, &target).await;
    let status = db::targets::statuses(&state.pool).await?.remove(&id);
    let location = super::locations::location_of(&state.pool, id).await?;
    let cve_scan = db::targets::cve_scan_of(&state.pool, id).await?;
    let channels = db::target_channels::of(&state.pool, id).await?;
    let relay_group = db::relay_groups::target_view(&state.pool, id).await?;
    Ok(Json(
        TargetView::new(target, status)
            .at(location)
            .sites(multisite)
            .client(Some(client))
            .cve(cve_scan)
            .relay_group(relay_group)
            .with_channels(channels),
    ))
}

/// Un relais choisi et un groupe de relais à la fois.
const BOTH_RELAY_AND_GROUP: &str =
    "Choose either a relay or a relay group for this monitor, not both.";
/// Un groupe de relais et plusieurs emplacements à la fois.
const GROUP_AND_LOCATIONS: &str = "A monitor probed from several locations cannot also go \
                                   through a relay group: add its relays to its locations instead.";

/// Un moniteur confié à un groupe de relais : le groupe existe, il est du
/// même client que le moniteur (ses relais recevront ses identifiants), et le
/// type passe par un relais. La sauvegarde de configuration et les paquets
/// d'intégration restent à un relais choisi ou au serveur.
async fn check_relay_group(
    state: &AppState,
    input: &db::targets::TargetInput,
    group: Option<i64>,
    client: i64,
    multisite: Option<&MultisiteConfig>,
) -> ApiResult<()> {
    let Some(group_id) = group else { return Ok(()) };
    if multisite.is_some() {
        return Err(ApiError::BadRequest(GROUP_AND_LOCATIONS.into()));
    }
    let group = db::relay_groups::get(&state.pool, group_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest(format!("Relay group {group_id} not found.")))?;
    if !super::relay::relayable(&input.kind)
        || input.kind == crate::netconfig::KIND
        || dumbmonit_pack::id_from_kind(&input.kind).is_some()
    {
        return Err(ApiError::BadRequest(format!(
            "Monitors of type \"{}\" cannot go through a relay group.",
            input.kind
        )));
    }
    if group.client_id != client {
        return Err(ApiError::BadRequest("This relay group belongs to another client.".into()));
    }
    Ok(())
}

/// Mode MSP : un équipement ne dépend (parent, relais, emplacements de sonde)
/// que d'équipements de son client. Un relais d'un autre client recevrait ses
/// identifiants ; un parent d'un autre client lierait leurs alertes.
async fn check_client_links(
    state: &AppState,
    client: i64,
    input: &db::targets::TargetInput,
    multisite: Option<&MultisiteConfig>,
) -> ApiResult<()> {
    let mut linked: Vec<TargetId> =
        [input.parent_id, input.via_agent].into_iter().flatten().collect();
    if let Some(config) = multisite {
        linked.extend(config.agents.iter().copied());
    }
    for target in linked {
        if clients::target_client(&state.pool, target).await?.is_some_and(|other| other != client) {
            return Err(ApiError::BadRequest(
                "A linked target (parent, relay or probe location) belongs to another client."
                    .into(),
            ));
        }
    }
    Ok(())
}

/// Étiquettes qui changent l'endroit (ou la manière) dont le secret est envoyé.
/// `steps` : les étapes d'un scénario HTTP ou de navigateur disent elles-mêmes
/// où partent les secrets qu'elles citent (`{{secret.…}}`).
/// `allow_private_targets` : lever le filtre réseau ouvre le réseau local et les
/// métadonnées de cloud comme destinations possibles.
pub(crate) const DESTINATION_TAGS: &[&str] = &[
    "scheme",
    "port",
    "insecure_tls",
    "tls",
    "path",
    "base_path",
    "url",
    "host",
    "steps",
    "allow_private_targets",
];

/// Un secret enregistré ne part jamais vers une destination qu'il n'a pas
/// connue sans être ressaisi.
///
/// Garder le secret quand `credential` est absent (ou quand un de ses secrets
/// est laissé vide, `reused_secret`) évite de le redemander à chaque
/// renommage ; mais si l'adresse, le relais ou le transport changent dans la
/// même requête, le conserver reviendrait à laisser n'importe quel porteur d'un
/// jeton `write` l'envoyer chez lui — sans jamais l'avoir lu.
fn check_secret_destination(
    before: &Target,
    relay_before: Option<TargetId>,
    input: &db::targets::TargetInput,
    reused_secret: bool,
    sites_moved: bool,
) -> ApiResult<()> {
    let keeps_saved = input.credential.is_none() || reused_secret;
    if !keeps_saved || matches!(before.credential, Credential::None) {
        return Ok(());
    }
    let tag_changed =
        DESTINATION_TAGS.iter().any(|key| before.tags.get(*key) != input.tags.get(*key));
    let moved = before.address.trim() != input.address.trim()
        || before.kind != input.kind
        || relay_before != input.via_agent
        || sites_moved
        || tag_changed;
    if moved {
        return Err(ApiError::BadRequest(
            "Re-enter the credential when changing the address, relay or connection settings: \
             a stored secret is never sent to a new destination."
                .into(),
        ));
    }
    Ok(())
}

/// Corps de `POST /api/targets/test` : le formulaire tel qu'il serait enregistré,
/// plus l'identifiant de la cible en cours de modification (pour réutiliser son
/// secret enregistré quand le champ est laissé vide).
#[derive(Debug, Deserialize)]
pub struct TestPayload {
    #[serde(default)]
    pub id: Option<TargetId>,
    #[serde(flatten)]
    pub target: TargetPayload,
    /// Groupe de relais choisi dans le formulaire : l'essai depuis le serveur
    /// n'aurait pas de sens.
    #[serde(default, deserialize_with = "deserialize_present")]
    pub relay_group_id: Option<Option<i64>>,
}

/// Résultat d'un test de connexion. Un échec de sonde n'est pas une erreur HTTP :
/// c'est précisément la réponse attendue, que le formulaire affiche telle quelle.
#[derive(Debug, Serialize)]
pub struct TestReport {
    pub ok: bool,
    /// Message de l'erreur de sonde (`ProbeError`), absent en cas de succès.
    pub error: Option<String>,
    /// Vrai si l'échec signifie « équipement injoignable » plutôt qu'une erreur
    /// de réglage (communauté refusée, vue SNMP trop restreinte…).
    pub unreachable: bool,
    pub sysname: Option<String>,
    pub sysdescr: Option<String>,
    pub profile_id: Option<String>,
}

/// Types sans sonde active à essayer : données poussées (agent, heartbeat,
/// OTLP, Telegraf, scripts), calculées (service métier) ou confiées à une tâche
/// à part (sauvegarde de configuration, exploration de site).
const UNTESTABLE_KINDS: &[&str] = &[
    "agent",
    crate::collectors::push::KIND,
    crate::collectors::otlp::KIND,
    crate::collectors::telegraf::KIND,
    crate::collectors::agent::scripts::KIND,
    crate::business::KIND,
    crate::netconfig::KIND,
    crate::website::KIND,
];

/// Identifiant jetable d'un essai depuis le formulaire : négatif et décroissant,
/// il ne croise jamais un moniteur enregistré ni un autre essai.
fn draft_target_id() -> TargetId {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(-1_000_000_000);
    NEXT.fetch_sub(1, Ordering::Relaxed)
}

/// `POST /api/targets/test` — sonde une fois l'adresse et les identifiants saisis,
/// sans rien enregistrer : lit l'identité d'un équipement SNMP, ou passe une
/// sonde ordinaire pour les autres types.
pub async fn test_connection(
    State(state): State<AppState>,
    Json(payload): Json<TestPayload>,
) -> ApiResult<Json<TestReport>> {
    let TestPayload { id, target: payload, relay_group_id } = payload;
    let grouped = match (relay_group_id, id) {
        (Some(group), _) => group.is_some(),
        (None, Some(id)) => db::relay_groups::group_of_target(&state.pool, id).await?.is_some(),
        (None, None) => false,
    };
    let before = match id {
        Some(id) => Some(load(&state, id).await?),
        None => None,
    };
    let (mut input, reused_secret) =
        payload.validate_with(&state, id, before.as_ref().map(|t| &t.credential))?;
    // Un type sans sonde active (données reçues, calculées ou confiées à une
    // tâche à part) n'a rien à essayer depuis le formulaire.
    if UNTESTABLE_KINDS.contains(&input.kind.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "A \"{}\" monitor receives or computes its data: save it, then watch it report.",
            input.kind
        )));
    }
    if input.via_agent.is_some() || grouped {
        return Err(ApiError::BadRequest(
            "A monitor behind a relay cannot be tested from the form: save it, then use Probe now."
                .into(),
        ));
    }
    // Secret laissé vide en modification : on réutilise celui qui est enregistré,
    // sous la même garde que `update` (jamais vers une destination nouvelle).
    if let (Some(id), Some(before)) = (id, before.as_ref()) {
        let relay_before = db::targets::relay_of(&state.pool, id).await?;
        let sites_moved = false;
        check_secret_destination(before, relay_before, &input, reused_secret, sites_moved)?;
    }
    let mut credential = input.credential.take();
    if credential.is_none()
        && let Some(before) = before
    {
        credential = Some(before.credential);
    }
    let snmp = input.kind == "snmp";
    // Les autres collecteurs gardent une session en cache par identifiant de
    // cible : l'essai porte un identifiant jetable, jamais celui d'un moniteur
    // (ni l'identifiant 0 partagé), pour ne pas remplacer la session de
    // l'équipement réel par des identifiants en cours de saisie.
    let probe_id = if snmp { id.unwrap_or(0) } else { draft_target_id() };
    let target = Target {
        id: probe_id,
        name: input.name,
        address: input.address,
        kind: input.kind,
        profile_id: input.profile_id,
        parent_id: None,
        interval: input.interval,
        enabled: true,
        tags: input.tags,
        credential: credential.unwrap_or(Credential::None),
        group_name: String::new(),
        position: 0,
    };
    let timeout = state.config.probe_timeout;
    if !snmp {
        // Une sonde ordinaire, sans rien envoyer à la base de séries ni rien
        // enregistrer : seul le verdict revient au formulaire. Les variables
        // globales citées sont développées, comme au planificateur.
        let mut target = target;
        dumbmonit_server::variables::apply_all(
            &state.pool,
            &state.cipher,
            std::slice::from_mut(&mut target),
        )
        .await;
        let outcome = match state.collectors.probe(&target, timeout).await {
            Ok(samples) => match db::targets::service_failure(&samples) {
                None => TestReport {
                    ok: true,
                    error: None,
                    unreachable: false,
                    sysname: None,
                    sysdescr: None,
                    profile_id: None,
                },
                Some(verdict) => TestReport {
                    ok: false,
                    error: Some(verdict),
                    unreachable: true,
                    sysname: None,
                    sysdescr: None,
                    profile_id: None,
                },
            },
            Err(error) => TestReport {
                ok: false,
                unreachable: error.means_down(),
                error: Some(error.to_string()),
                sysname: None,
                sysdescr: None,
                profile_id: None,
            },
        };
        return Ok(Json(outcome));
    }
    // Une requête par tentative ne dispose que d'un tiers du budget : une v2c muette
    // laisse ainsi le temps au repli v1 (et la v3 a deux échanges, découverte puis GET).
    let outcome = match tokio::time::timeout(
        timeout,
        dumbmonit_collectors::snmp::identify(&target, timeout / 3),
    )
    .await
    {
        Ok(Ok((identity, profile_id))) => Ok(TestReport {
            ok: true,
            error: None,
            unreachable: false,
            sysname: identity.sysname,
            sysdescr: identity.sysdescr,
            profile_id,
        }),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(dumbmonit_proto::ProbeError::Timeout(timeout)),
    };
    Ok(Json(outcome.unwrap_or_else(|error| TestReport {
        ok: false,
        unreachable: error.means_down(),
        error: Some(error.to_string()),
        sysname: None,
        sysdescr: None,
        profile_id: None,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ReorderPayload {
    /// Identifiants dans l'ordre d'affichage voulu. Seules les cibles listées
    /// voient leur rang réécrit (0, 1, 2…) : une réorganisation locale (un
    /// dossier, un bouton Haut/Bas) n'a pas besoin de connaître le rang des
    /// autres cibles.
    pub order: Vec<TargetId>,
}

/// Réordonne un lot de cibles — drag-and-drop ou boutons Haut/Bas sur `/targets`.
pub async fn reorder(
    State(state): State<AppState>,
    Json(payload): Json<ReorderPayload>,
) -> ApiResult<StatusCode> {
    if payload.order.is_empty() {
        return Err(ApiError::BadRequest("The order list cannot be empty.".into()));
    }
    db::targets::reorder(&state.pool, &payload.order).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct RenameFolderPayload {
    pub from: String,
    pub to: String,
}

/// Renomme un dossier d'un bloc ; les pages de statut qui l'ont coché le
/// suivent (voir `db::targets::rename_folder`).
pub async fn rename_folder(
    State(state): State<AppState>,
    Json(payload): Json<RenameFolderPayload>,
) -> ApiResult<StatusCode> {
    let from = payload.from.trim();
    let to = payload.to.trim();
    if from.is_empty() || to.is_empty() {
        return Err(ApiError::BadRequest("The folder names cannot be empty.".into()));
    }
    if to.chars().count() > MAX_GROUP_NAME_CHARS {
        return Err(ApiError::BadRequest(format!(
            "The folder name must be at most {MAX_GROUP_NAME_CHARS} characters."
        )));
    }
    if from != to {
        db::targets::rename_folder(&state.pool, from, to).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// La requête ne change-t-elle que l'état actif d'un moniteur géré ?
fn payload_only_toggles(payload: &TargetPayload, before: &Target) -> bool {
    payload.name.trim() == before.name
        && payload.address.trim() == before.address
        && payload.kind == before.kind
        && payload.interval_secs.is_none_or(|secs| secs == before.interval.as_secs())
        && payload.tags == before.tags
        && payload.parent_id == before.parent_id
        && payload
            .group_name
            .as_ref()
            .is_none_or(|group| group.as_deref().unwrap_or_default().trim() == before.group_name)
        && payload.credential.is_none()
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<StatusCode> {
    super::label_monitors::refuse_if_managed(&state, id, true).await?;
    // Les services qu'un agent a trouvés partent avec leur machine (la base
    // les supprime d'elle-même) : leurs alertes et leurs séries aussi.
    let services: Vec<TargetId> = crate::collectors::agent::modules::states(&state.pool, id)
        .await?
        .into_values()
        .filter_map(|module| module.target_id)
        .collect();
    if !db::targets::delete(&state.pool, id).await? {
        return Err(not_found(id));
    }
    for gone in std::iter::once(id).chain(services) {
        forget(&state, gone).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Un parent inexistant est une erreur de saisie, pas une panne : on la dit
/// avant que la contrainte de clé étrangère ne la transforme en erreur 500.
async fn check_parent(state: &AppState, parent_id: Option<TargetId>) -> ApiResult<()> {
    if let Some(parent_id) = parent_id
        && db::targets::get(&state.pool, &state.cipher, parent_id).await?.is_none()
    {
        return Err(ApiError::BadRequest(format!("Parent device {parent_id} not found.")));
    }
    Ok(())
}

/// Distingue « champ absent » de « champ à `null` » : serde ne le fait pas
/// seul pour un `Option<Option<_>>`.
pub(super) fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Le relais doit être une machine à agent : c'est lui qui viendra chercher les
/// sondes. Qu'il ait déclaré `relay: true` n'est pas exigé ici — l'agent peut
/// être configuré après la cible — mais l'interface le signale.
pub(super) async fn check_relay(state: &AppState, via_agent: Option<TargetId>) -> ApiResult<()> {
    let Some(via_agent) = via_agent else { return Ok(()) };
    match db::targets::get(&state.pool, &state.cipher, via_agent).await? {
        None => Err(ApiError::BadRequest(format!("Relay agent {via_agent} not found."))),
        Some(agent) if agent.kind != "agent" => Err(ApiError::BadRequest(format!(
            "Monitor {via_agent} ({}) is not an agent: only an agent can relay probes.",
            agent.name
        ))),
        Some(_) => Ok(()),
    }
}

/// Un paquet d'intégration tourne sur le serveur : les agents relais ne le
/// connaissent pas, une sonde déléguée échouerait à chaque cycle.
fn check_pack_relay(input: &db::targets::TargetInput) -> ApiResult<()> {
    if input.via_agent.is_some() && dumbmonit_pack::id_from_kind(&input.kind).is_some() {
        return Err(ApiError::BadRequest(
            "Monitors of an integration pack are probed by the server itself: relay agents \
             cannot probe them yet."
                .into(),
        ));
    }
    Ok(())
}

#[derive(Serialize)]
pub struct DiscoveryReport {
    pub profile_id: Option<String>,
}

/// Identifie l'équipement et enregistre le profil de collecte détecté.
///
/// C'est ce qui tient la promesse « saisir une adresse et une community suffit » :
/// sans cette persistance, chaque interrogation redétecterait le profil, et
/// l'interface ne pourrait jamais afficher ce qu'elle a reconnu.
pub async fn discover(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<DiscoveryReport>> {
    let target = load(&state, id).await?;

    match db::relay_groups::route(&state.pool, id).await? {
        db::relay_groups::Route::Relay(agent_id) => {
            let profile_id = discover_through_relay(&state, target, agent_id).await?;
            return Ok(Json(DiscoveryReport { profile_id }));
        }
        db::relay_groups::Route::Unrouted(group) => {
            return Err(ApiError::BadRequest(db::relay_groups::unrouted_message(&group)));
        }
        db::relay_groups::Route::Direct => {}
    }

    let profile_id = state
        .collectors
        .discover(&target, state.config.probe_timeout)
        .await
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;

    if let Some(profile_id) = &profile_id {
        db::targets::set_profile(&state.pool, id, profile_id).await?;
    }
    Ok(Json(DiscoveryReport { profile_id }))
}

/// Identification d'une cible relayée, par l'agent. Le profil reconnu est
/// enregistré par le compte rendu lui-même (`relay::settle`).
async fn discover_through_relay(
    state: &AppState,
    target: Target,
    agent_id: TargetId,
) -> ApiResult<Option<String>> {
    let timeout = state.config.probe_timeout;
    let deadline = relay::deadline_for(timeout);
    let receiver = state
        .relay()
        .enqueue(agent_id, target, timeout, true, tokio::time::Instant::now() + deadline)
        .map_err(|error| ApiError::Conflict(error.to_string()))?;
    match tokio::time::timeout(deadline + Duration::from_secs(5), receiver).await {
        Ok(Ok(JobResult::Done(outcome))) => match outcome.error {
            None => Ok(outcome.profile_id),
            Some(message) => Err(ApiError::BadRequest(message)),
        },
        Ok(Ok(JobResult::Expired)) | Ok(Err(_)) | Err(_) => Err(ApiError::BadRequest(format!(
            "Timed out: relay agent {agent_id} did not answer within {}s (is it running with relay enabled?)",
            deadline.as_secs()
        ))),
    }
}

/// Lance la détection sans faire attendre l'appelant.
///
/// Un équipement injoignable mettrait le délai complet à répondre : imposer cette
/// attente au formulaire d'ajout donnerait l'impression que le produit est lent,
/// alors que la cible est simplement à revérifier.
fn spawn_discovery(state: AppState, id: TargetId) {
    tokio::spawn(async move {
        let Ok(Some(target)) = db::targets::get(&state.pool, &state.cipher, id).await else {
            return;
        };
        match db::relay_groups::route(&state.pool, id).await {
            Ok(db::relay_groups::Route::Relay(agent_id)) => {
                // Le compte rendu enregistre le profil lui-même ; ici on ne fait
                // qu'attendre pour journaliser l'issue.
                if let Err(error) = discover_through_relay(&state, target, agent_id).await {
                    let (_, why) = error.into_parts();
                    tracing::debug!(target = id, error = %why, "detection through relay failed");
                }
                return;
            }
            // Confié à un groupe sans relais disponible : la détection attendra
            // la première sonde d'un relais du groupe.
            Ok(db::relay_groups::Route::Unrouted(_)) | Err(_) => return,
            Ok(db::relay_groups::Route::Direct) => {}
        }
        match state.collectors.discover(&target, state.config.probe_timeout).await {
            Ok(Some(profile_id)) => {
                if let Err(error) = db::targets::set_profile(&state.pool, id, &profile_id).await {
                    tracing::warn!(target = id, ?error, "profile detected but not saved");
                } else {
                    tracing::info!(target = id, profile = profile_id, "profile detected");
                }
            }
            Ok(None) => tracing::debug!(target = id, "no matching profile"),
            Err(error) => tracing::debug!(target = id, %error, "detection failed"),
        }
    });
}

#[derive(Serialize)]
pub struct ProbeReport {
    pub sample_count: usize,
    pub series: Vec<String>,
}

/// Interroge immédiatement une cible et renvoie ce qui a été mesuré.
///
/// C'est l'outil de diagnostic central : il répond à « pourquoi cet équipement ne
/// remonte-t-il rien ? » sans faire attendre le prochain cycle du planificateur.
pub async fn probe_now(
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<ProbeReport>> {
    let mut target = load(&state, id).await?;
    // Comme le planificateur : les variables globales citées sont développées.
    dumbmonit_server::variables::apply_all(
        &state.pool,
        &state.cipher,
        std::slice::from_mut(&mut target),
    )
    .await;

    // Un service métier se calcule depuis la base : pas de collecteur à interroger.
    if target.kind == crate::business::KIND {
        crate::business::engine::probe(&state, &target).await;
        return Ok(Json(ProbeReport { sample_count: 0, series: Vec::new() }));
    }

    if let Some(config) = db::multisite::get(&state.pool, id).await?
        && crate::multisite::supports(&target.kind)
    {
        return probe_from_locations(&state, target, config).await;
    }

    match db::relay_groups::route(&state.pool, id).await? {
        db::relay_groups::Route::Relay(agent_id) => {
            return probe_through_relay(&state, target, agent_id).await;
        }
        db::relay_groups::Route::Unrouted(group) => {
            return Err(ApiError::BadRequest(db::relay_groups::unrouted_message(&group)));
        }
        db::relay_groups::Route::Direct => {}
    }

    match state.collectors.probe(&target, state.config.probe_timeout).await {
        Ok(samples) => {
            let verdict = db::targets::service_failure(&samples);
            db::targets::record_probe(&state.pool, id, verdict.as_deref()).await?;
            let series = samples.iter().map(|s| s.series_key()).collect();
            let sample_count = samples.len();
            // Écriture directe plutôt que par le tampon : l'utilisateur qui vient
            // de cliquer relit aussitôt l'équipement, et le lot ne partirait qu'à
            // la prochaine échéance du tampon. En cas d'échec, le tampon reprend
            // le lot et le réessaiera comme les autres. Le délai borne l'attente
            // d'un VictoriaMetrics lent : la réponse ne doit pas en dépendre.
            let written =
                tokio::time::timeout(Duration::from_secs(5), state.victoria.write(&samples)).await;
            if !matches!(written, Ok(Ok(()))) {
                tracing::debug!(target = id, "direct write failed, samples buffered");
                state.sink.send(samples).await;
            }
            Ok(Json(ProbeReport { sample_count, series }))
        }
        Err(error) => {
            let message = error.to_string();
            db::targets::record_probe(&state.pool, id, Some(&message)).await?;
            Err(ApiError::BadRequest(message))
        }
    }
}

/// Sonde immédiate d'une cible relayée : la demande est confiée à l'agent et
/// l'appelant attend sa réponse, au plus jusqu'à l'échéance de la sonde. Le
/// serveur n'a aucun moyen de joindre l'équipement lui-même — c'est tout
/// l'intérêt du relais.
async fn probe_through_relay(
    state: &AppState,
    target: Target,
    agent_id: TargetId,
) -> ApiResult<Json<ProbeReport>> {
    // Même relèvement que pour la sonde planifiée (`scheduler::delegate`).
    let timeout = dumbmonit_collectors::Registry::deadline_for(&target, state.config.probe_timeout);
    let deadline = relay::deadline_for(timeout);
    let receiver = state
        .relay()
        .enqueue(agent_id, target.clone(), timeout, false, tokio::time::Instant::now() + deadline)
        .map_err(|error| ApiError::Conflict(error.to_string()))?;
    // Un peu au-delà de l'échéance : c'est le planificateur qui la constate, à
    // son prochain tour, et il répond alors `Expired` ici.
    match tokio::time::timeout(deadline + Duration::from_secs(5), receiver).await {
        Ok(Ok(JobResult::Done(outcome))) => match outcome.error {
            None => {
                // Les mesures sont déjà rangées par le compte rendu ; on ne fait
                // que les décrire à l'appelant.
                let prepared = relay::prepare(
                    &state.collectors,
                    &target,
                    outcome.samples,
                    chrono::Utc::now().timestamp_millis(),
                );
                Ok(Json(ProbeReport {
                    sample_count: prepared.len(),
                    series: prepared.iter().map(|s| s.series_key()).collect(),
                }))
            }
            Some(message) => Err(ApiError::BadRequest(message)),
        },
        Ok(Ok(JobResult::Expired)) | Ok(Err(_)) | Err(_) => Err(ApiError::BadRequest(format!(
            "Timed out: relay agent {agent_id} did not answer within {}s (is it running with relay enabled?)",
            deadline.as_secs()
        ))),
    }
}

/// Sonde immédiate d'une cible multi-emplacements : une ronde complète, dont la
/// décision est publiée sans ronde de confirmation (le geste en tient lieu).
async fn probe_from_locations(
    state: &AppState,
    target: Target,
    config: MultisiteConfig,
) -> ApiResult<Json<ProbeReport>> {
    let timeout = dumbmonit_collectors::Registry::deadline_for(&target, state.config.probe_timeout);
    let deadline = relay::deadline_for(timeout) + Duration::from_secs(10);
    let receiver = crate::multisite::start(state, &target, &config, true).ok_or_else(|| {
        ApiError::Conflict("A probe round is already running for this monitor.".into())
    })?;
    match tokio::time::timeout(deadline, receiver).await {
        Ok(Ok(published)) => {
            Ok(Json(ProbeReport { sample_count: published.series.len(), series: published.series }))
        }
        Ok(Err(_)) | Err(_) => Err(ApiError::BadRequest(format!(
            "Timed out: the probe locations did not answer within {}s",
            deadline.as_secs()
        ))),
    }
}

/// Plafond d'emplacements d'un moniteur : au-delà, la sonde ne gagne plus rien
/// en certitude, et chaque ronde charge autant de sites.
const MAX_PROBE_LOCATIONS: usize = 16;

/// Valide le réglage multi-emplacements d'une cible et le rend normalisé
/// (agents dédoublonnés et triés).
async fn check_multisite(
    state: &AppState,
    id: Option<TargetId>,
    input: &db::targets::TargetInput,
    config: Option<MultisiteConfig>,
) -> ApiResult<Option<MultisiteConfig>> {
    let Some(mut config) = config else { return Ok(None) };
    if !crate::multisite::supports(&input.kind) {
        return Err(ApiError::BadRequest(format!(
            "Only uptime monitors ({}) can be probed from several locations.",
            crate::multisite::KINDS.join(", ")
        )));
    }
    if input.via_agent.is_some() {
        return Err(ApiError::BadRequest(
            "A monitor probed from several locations cannot also be reached through a single              relay: add that agent to its locations instead."
                .into(),
        ));
    }
    config.agents.sort_unstable();
    config.agents.dedup();
    if config.locations() < 2 {
        return Err(ApiError::BadRequest(
            "Probing from several locations needs at least two locations (this server counts as one)."
                .into(),
        ));
    }
    if config.locations() > MAX_PROBE_LOCATIONS {
        return Err(ApiError::BadRequest(format!(
            "A monitor can be probed from at most {MAX_PROBE_LOCATIONS} locations."
        )));
    }
    if let Some(quorum) = config.quorum
        && (quorum == 0 || quorum as usize > config.locations())
    {
        return Err(ApiError::BadRequest(format!(
            "The quorum must be between 1 and the number of locations ({}).",
            config.locations()
        )));
    }
    for agent in &config.agents {
        if Some(*agent) == id {
            return Err(ApiError::BadRequest("A monitor cannot probe itself.".into()));
        }
        check_relay(state, Some(*agent)).await?;
    }
    Ok(Some(config))
}

/// Un emplacement de sonde tel que la page du moniteur l'affiche.
#[derive(Debug, Serialize)]
pub struct ProbeLocationView {
    pub location: String,
    pub agent_id: Option<TargetId>,
    pub name: String,
    pub site: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub state: crate::multisite::LocationState,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    pub excluded_reason: Option<crate::multisite::Exclusion>,
    pub checked_at: Option<String>,
}

/// Réponse de `GET /api/targets/{id}/probe-locations`.
#[derive(Debug, Serialize)]
pub struct ProbeLocationsReport {
    pub decision: crate::multisite::Verdict,
    pub quorum: usize,
    pub counted: usize,
    pub failing: usize,
    pub confirming: bool,
    pub decided_at: Option<String>,
    pub locations: Vec<ProbeLocationView>,
}

/// Horodatage UTC sans suffixe, comme ceux de la base.
fn server_time(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// `GET /api/targets/{id}/probe-locations` — état et latence par emplacement,
/// et dernière décision de quorum.
pub async fn probe_locations(
    TeamAccess(access): TeamAccess,
    State(state): State<AppState>,
    Path(id): Path<TargetId>,
) -> ApiResult<Json<ProbeLocationsReport>> {
    load(&state, id).await?;
    // Un compte restreint ne lit pas le nom d'un agent relais hors de ses dossiers.
    let visible = access.visible_targets(&state.pool).await?;
    let Some(config) = db::multisite::get(&state.pool, id).await? else {
        return Ok(Json(ProbeLocationsReport {
            decision: crate::multisite::Verdict::Unknown,
            quorum: 0,
            counted: 0,
            failing: 0,
            confirming: false,
            decided_at: None,
            locations: Vec::new(),
        }));
    };
    let snapshot = state.multisite().snapshot(id, &config);
    let hosts: std::collections::HashMap<TargetId, (String, Option<String>)> =
        crate::collectors::agent::list_hosts(&state.pool)
            .await?
            .into_iter()
            .map(|(target_id, name, info)| (target_id, (name, info.site)))
            .collect();
    let places = probe_places(&state, &config).await?;
    let locations = snapshot
        .locations
        .into_iter()
        .map(|(location, status)| {
            let agent_id = location.agent_id();
            let (name, site) = match agent_id {
                Some(agent) if visible.as_ref().is_some_and(|v| !v.contains(&agent)) => {
                    ("Relay agent".to_string(), None)
                }
                Some(agent) => {
                    hosts.get(&agent).cloned().unwrap_or_else(|| (format!("Agent {agent}"), None))
                }
                None => (String::new(), None),
            };
            let place = places.get(&location).copied();
            ProbeLocationView {
                location: location.label(),
                agent_id,
                name,
                site,
                latitude: place.map(|(lat, _)| lat),
                longitude: place.map(|(_, lon)| lon),
                state: status
                    .as_ref()
                    .map_or(crate::multisite::LocationState::Pending, |s| s.state),
                latency_ms: status.as_ref().and_then(|s| s.latency_ms),
                error: status.as_ref().and_then(|s| s.error.clone()),
                excluded_reason: status.as_ref().and_then(|s| s.excluded_reason),
                checked_at: status.as_ref().map(|s| server_time(s.checked_at)),
            }
        })
        .collect();
    let configured = config.locations();
    let (decision, decided_at) = match snapshot.decision {
        Some((decision, at)) => (decision, Some(server_time(at))),
        None => (
            crate::multisite::Decision {
                verdict: crate::multisite::Verdict::Unknown,
                quorum: crate::multisite::required(configured, config.quorum),
                counted: 0,
                failing: 0,
            },
            None,
        ),
    };
    Ok(Json(ProbeLocationsReport {
        decision: decision.verdict,
        quorum: decision.quorum,
        counted: decision.counted,
        failing: decision.failing,
        confirming: snapshot.confirming,
        decided_at,
        locations,
    }))
}

/// Coordonnées des emplacements de sonde sur la carte du monde, quand ils y
/// sont : l'agent par son emplacement (affectation, site).
async fn probe_places(
    state: &AppState,
    config: &MultisiteConfig,
) -> ApiResult<std::collections::HashMap<crate::multisite::Location, (f64, f64)>> {
    let mut places = std::collections::HashMap::new();
    let locations = super::locations::load(&state.pool).await?;
    if locations.is_empty() {
        return Ok(places);
    }
    for agent in &config.agents {
        if let Some(found) = super::locations::location_for(state, *agent).await? {
            places.insert(
                crate::multisite::Location::Agent(*agent),
                (found.latitude, found.longitude),
            );
        }
    }
    Ok(places)
}

async fn load(state: &AppState, id: TargetId) -> ApiResult<Target> {
    db::targets::get(&state.pool, &state.cipher, id).await?.ok_or_else(|| not_found(id))
}

fn not_found(id: TargetId) -> ApiError {
    ApiError::monitor_not_found(&id)
}

/// La contrainte `UNIQUE (kind, address)` traduit une erreur d'utilisateur, pas une
/// panne : on la présente comme telle plutôt qu'en erreur 500.
fn duplicate_address_to_conflict(error: anyhow::Error) -> ApiError {
    if error.downcast_ref::<db::targets::QuotaReached>().is_some() {
        return ApiError::Conflict(
            "This client has reached its target quota: ask your MSP administrator.".into(),
        );
    }
    if db::is_unique_violation(&error) {
        ApiError::Conflict("A monitor with this type and address already exists.".into())
    } else {
        ApiError::Internal(error)
    }
}

#[cfg(test)]
mod public_tests {
    use super::*;

    #[test]
    fn public_values_must_be_short_single_line_and_not_pem() {
        assert!(is_short_public("dumbmonit@pve!monitor"));
        assert!(is_short_public("DOMAIN\\svc-monit"));
        assert!(!is_short_public("-----BEGIN CERTIFICATE-----MIIB"));
        assert!(!is_short_public("a\nb"));
        assert!(!is_short_public(&"x".repeat(MAX_PUBLIC_LEN + 1)));
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    /// Un lecteur voit le nom, la méthode et l'URL de chaque étape, jamais ses
    /// en-têtes ni son corps.
    #[test]
    fn un_lecteur_ne_voit_que_le_squelette_des_etapes() {
        let steps = r#"[{"name":"Login","method":"POST","url":"https://u:motdepasse@app.test/login",
            "headers":[{"name":"Authorization","value":"Bearer JETON"}],"body":"p=SECRET"}]"#;
        let tags = BTreeMap::from([("steps".to_string(), steps.to_string())]);
        let reader = reader_tags(&tags);
        let shown = &reader["steps"];
        for hidden in ["JETON", "SECRET", "motdepasse", "headers", "body"] {
            assert!(!shown.contains(hidden), "{hidden} : {shown}");
        }
        let parsed: serde_json::Value = serde_json::from_str(shown).unwrap();
        assert_eq!(parsed[0]["name"], "Login");
        assert_eq!(parsed[0]["method"], "POST");
        assert!(parsed[0]["url"].as_str().unwrap().ends_with("@app.test/login"), "{shown}");
        let illisible = BTreeMap::from([("steps".to_string(), "pas du json".to_string())]);
        assert_eq!(reader_tags(&illisible)["steps"], REDACTED);
    }
}
