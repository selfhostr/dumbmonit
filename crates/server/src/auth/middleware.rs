//! Le garde posé devant les routes d'API qui touchent à l'instance.
//!
//! Il ne protège que `/api/**`. Les fichiers de l'interface restent servis
//! librement : c'est l'application elle-même qui affiche l'écran de connexion, et
//! elle doit donc pouvoir se charger avant que l'on sache qui la consulte.
//!
//! Il applique aussi la règle des rôles, en un seul endroit : toute écriture
//! (POST, PUT, DELETE) exige un administrateur, sauf ce que chacun fait pour
//! lui-même — se déconnecter, changer son mot de passe — et le traitement des
//! alertes, ouvert aussi aux opérateurs ([`OPERATOR_ROUTES`], liste fermée :
//! une route d'écriture qui n'y figure pas reste réservée à l'administrateur).
//! Les lectures sont ouvertes aux trois rôles ; les quelques lectures réservées
//! (liste des comptes, réglages SSO) le disent elles-mêmes avec l'extracteur
//! [`AdminUser`]. Le quatrième rôle, `wall` (écran mural), n'a droit qu'à la
//! liste blanche [`wall::WALL_ROUTES`] : le reste lui répond 403, lectures
//! comprises. Un compte à rôle personnalisé est un lecteur à qui ses
//! permissions ouvrent leurs routes, et rien d'autre ([`permissions`]).
//!
//! Deux façons de se présenter : le cookie de session d'un navigateur, ou un
//! jeton d'API (`Authorization: Bearer dmt_…`) pour les scripts et les
//! assistants. Un jeton `read` vaut un lecteur, un jeton `write` vaut un
//! administrateur — à ceci près qu'un jeton ne gère jamais les comptes, les
//! sessions, le second facteur, le SSO ni les autres jetons ([`TOKEN_DENIED`]) :
//! ce sont des gestes que l'on fait soi-même, dans l'interface. Une requête
//! portée par un jeton n'a pas de cookie, donc pas de CSRF possible : la preuve
//! d'origine n'est exigée que des sessions.
//!
//! L'application mobile appairée en mode clé présente sa clé d'appareil
//! (`Authorization: Bearer dmd_…`, voir [`device_key`]) : une session comme
//! les autres, avec les droits du compte, sans cookie — donc sans preuve
//! d'origine à fournir —, mais fermée à la gestion des comptes et des jetons.

use std::net::IpAddr;

use axum::extract::{Extension, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::auth::permissions::{self, Delegated};
use crate::auth::session::{Credential, SessionToken};
use crate::auth::token::{self, ApiToken, Scope};
use crate::auth::users::{self, User};
use crate::auth::{
    AuthError, AuthState, clients, cookie, device_key, policy, session, teams, wall,
};
use crate::db::Db;
use crate::state::AppState;

/// Session validée, déposée dans la requête pour les gestionnaires qui en ont
/// besoin (déconnexion, changement de mot de passe) : elle a déjà été vérifiée
/// contre la base, inutile de recommencer.
#[derive(Clone)]
pub struct CurrentSession(pub SessionToken);

/// Ce que la base dit de la session courante (façon dont elle a été ouverte,
/// preuve qu'elle accepte), déposé à côté de [`CurrentSession`] : une route de
/// l'application mobile s'en sert pour n'accepter qu'une session `mobile`.
#[derive(Clone)]
pub struct CurrentSessionInfo(pub session::Verified);

/// Compte de la session, déposé de la même façon. Absent quand la requête est
/// portée par un jeton d'API : voir [`CurrentPrincipal`].
#[derive(Clone)]
pub struct CurrentUser(pub User);

/// Qui fait la requête : un compte connecté par session, ou un jeton d'API.
///
/// Une valeur par requête, posée dans ses extensions : la différence de taille
/// entre les deux variantes ne coûte rien qui vaille une indirection.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Principal {
    User(User),
    Token(ApiToken),
}

impl Principal {
    /// Nom à inscrire dans les journaux : l'identifiant du compte, ou le nom du
    /// jeton précédé de `token:` pour qu'on ne le confonde pas avec un compte.
    pub fn label(&self) -> String {
        match self {
            Self::User(user) => user.username.clone(),
            Self::Token(token) => format!("token:{}", token.name),
        }
    }

    /// Un administrateur, ou un jeton `write` — ce qui revient au même.
    pub fn is_admin(&self) -> bool {
        match self {
            Self::User(user) => user.role.is_admin(),
            Self::Token(token) => token.scope.allows(Scope::Write),
        }
    }

    /// Un compte d'écran mural (jamais un jeton : voir `token::authenticate`).
    pub fn is_wall(&self) -> bool {
        matches!(self, Self::User(user) if user.role.is_wall())
    }

    /// Peut traiter les alertes : administrateur ou opérateur, ou jeton `write`.
    /// Un jeton `read` ne le peut pas, quel que soit son propriétaire.
    pub fn can_operate(&self) -> bool {
        match self {
            Self::User(user) => user.role.can_operate(),
            Self::Token(token) => token.scope.allows(Scope::Write),
        }
    }
}

/// L'identité de la requête, quel qu'en soit le porteur. Toujours déposée par le
/// garde, là où [`CurrentUser`] et [`CurrentSession`] ne le sont que pour une
/// session.
#[derive(Clone)]
pub struct CurrentPrincipal(pub Principal);

/// Écritures que chacun peut faire sans être admin : sur son propre compte.
/// Ces routes refusent les jetons d'API.
const SELF_SERVICE: &[&str] = &[
    "/auth/logout",
    "/auth/password",
    "/auth/totp",
    "/auth/totp/enroll",
    "/auth/totp/verify",
    "/auth/passkeys/register/begin",
    "/auth/passkeys/register/finish",
    "/auth/sessions/revoke-others",
    "/auth/totp/recovery-codes",
    "/auth/notifications",
    "/auth/notifications/test",
    // Appairer l'application mobile : une session de plus pour soi (`api::mobile`).
    "/auth/mobile/pairing",
    // L'application mobile : se déconnecter, gérer ses notifications natives.
    "/auth/mobile/session",
    "/auth/mobile/push",
];

/// Écritures ouvertes au rôle `operator`, en plus de [`SELF_SERVICE`] : le
/// traitement des alertes, rien de la configuration. Chaque entrée est une
/// méthode et un gabarit de chemin (sans le préfixe `/api`) où `*` vaut un
/// segment quelconque, non vide.
///
/// Liste fermée, refus par défaut : une route ajoutée demain à `api/mod.rs`
/// reste réservée à l'administrateur tant qu'on ne l'a pas inscrite ici. Un
/// gabarit ne doit couvrir que des routes de traitement d'alerte — y compris
/// celles qu'axum ferait correspondre au même chemin.
///
/// Les surcharges de règle par équipement (`/alerts/rules/*/overrides/*`) ne
/// sont ouvertes qu'en partie : le gestionnaire n'y accepte d'un opérateur que
/// le geste « ignorer » (`enabled: false`, sans seuil) et son annulation — voir
/// `api::alerts::put_override`.
pub const OPERATOR_ROUTES: &[(&str, &str)] = &[
    ("POST", "/alerts/*/ack"),
    ("DELETE", "/alerts/*/ack"),
    ("POST", "/alerts/*/dismiss"),
    ("DELETE", "/alerts/*/dismiss"),
    // Sévérité choisie à la main et fermeture forcée d'un problème en cours
    // (`api::alerts::set_alert_severity`, `api::alerts::close_alert`).
    ("PUT", "/alerts/*/severity"),
    ("POST", "/alerts/*/close"),
    ("POST", "/alerts/silences"),
    ("PUT", "/alerts/silences/*"),
    ("DELETE", "/alerts/silences/*"),
    ("POST", "/alerts/history/dismiss-resolved"),
    ("POST", "/alerts/history/*/dismiss"),
    ("PUT", "/alerts/rules/*/overrides/*"),
    ("DELETE", "/alerts/rules/*/overrides/*"),
    // Remplacements d'astreinte : prendre la garde d'un collègue est un geste
    // d'exploitation, pas de configuration (`api::oncall`).
    ("POST", "/oncall/schedules/*/overrides"),
    ("DELETE", "/oncall/schedules/*/overrides/*"),
    // Lancer à la main une action de remédiation définie par un
    // administrateur, depuis une alerte en cours (`api::remediation::run_action`).
    ("POST", "/remediation/actions/*/run"),
    // Repères de changement : documenter un déploiement ou une maintenance est un
    // geste d'exploitation (`api::annotations`).
    ("POST", "/annotations"),
    ("PATCH", "/annotations/*"),
    ("DELETE", "/annotations/*"),
];

/// Préfixes de routes interdits aux jetons d'API, quelle que soit leur portée :
/// comptes et sessions (`/auth/**`, journal d'audit compris), gestion des
/// comptes (`/users/**`), jetons d'API et d'agents. Un jeton ne fabrique pas
/// d'autres secrets et ne touche pas à qui peut se connecter.
pub const TOKEN_DENIED: &[&str] = &[
    "/auth",
    "/users",
    "/teams",
    "/clients",
    "/roles",
    "/tokens",
    "/telegraf/tokens",
    "/agent/tokens",
    "/agent/ad-kit",
    "/agent/tls",
    "/agent/updates",
    // Accepter une machine, c'est lui ouvrir le serveur : un geste de session.
    "/agent/enrolment",
    "/account",
    // HTTPS de l'interface : couper la redirection se fait en session.
    "/security/https",
    // Agir sur une machine (remédiation) reste un geste fait dans l'interface.
    "/remediation",
    // Moteur de la base, bascule et redémarrage : mot de passe redemandé en session.
    "/settings/database",
];

const TOKEN_DENIED_MESSAGE: &str = "API tokens cannot manage accounts, sessions, two-factor \
                                    authentication, SSO or other tokens: sign in to the web \
                                    interface for that.";

/// En-tête que l'interface pose sur chaque écriture, et sa valeur attendue.
///
/// Un navigateur n'ajoute jamais un en-tête de ce nom à une requête tierce sans
/// l'accord CORS de ce serveur — qui ne l'accorde à personne. Sa présence prouve
/// donc que la requête vient de notre propre origine, ou d'un script qui a le
/// jeton de session sous la main : c'est la protection contre le CSRF, en
/// complément de `SameSite=Strict` sur le cookie.
pub const CSRF_HEADER: &str = "x-requested-with";
pub const CSRF_VALUE: &str = "DumbMonit";

/// Exige une session valide.
///
/// Tant qu'aucun compte n'existe, il ne peut pas y avoir de session : tout ce qui
/// est sous ce garde répond 401. L'interface n'a besoin, à ce stade, que des
/// routes publiques (`/auth/status`, `/auth/setup`, `/auth/login`) pour proposer
/// la création du premier compte. Ouvrir davantage laisserait quiconque joint le
/// port préparer l'instance — jetons, équipements, canaux — avant son propriétaire,
/// et ces préparatifs survivraient à la création du compte.
pub async fn require_session(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    mut request: Request,
    next: Next,
) -> Response {
    auth.purge_once(&state.pool).await;

    match auth.is_configured(&state.pool).await {
        Err(error) => return error.into_response(),
        Ok(false) => {
            return AuthError::Unauthorized(
                "No account exists yet: create the first admin account, then sign in.".into(),
            )
            .into_response();
        }
        Ok(true) => {}
    }

    // Un jeton d'API présenté prime : on ne retombe pas sur le cookie s'il est
    // refusé, sinon un jeton révoqué dans un navigateur connecté passerait
    // inaperçu.
    if token::extract_bearer(request.headers()).is_some() {
        let method = request.method().clone();
        let path = request.uri().path().to_string();
        // Le routeur `/api` est imbriqué : le chemin vu ici a perdu son préfixe.
        // Le journal porte le chemin complet, sans chaîne de requête.
        let full_path = request
            .extensions()
            .get::<axum::extract::OriginalUri>()
            .map_or_else(|| path.clone(), |uri| uri.path().to_string());
        let ip = token::request_ip(request.extensions(), request.headers());
        let checked = match bearer_identity(&state, request.headers(), ip, &method, &path).await {
            Ok(checked) => checked,
            Err(response) => return *response,
        };
        let api_token = checked.token.clone();
        let principal = Principal::Token(checked.token.clone());
        let access = match teams::access_for(&state.pool, &principal).await {
            Ok(access) => access,
            Err(error) => return AuthError::from(error).into_response(),
        };
        if let Err(error) = teams::guard(&state.pool, &access, &method, &path).await {
            let mut response = error.into_response();
            checked.rate.apply(response.headers_mut());
            return response;
        }
        request.extensions_mut().insert(teams::CurrentAccess(access));
        request.extensions_mut().insert(CurrentPrincipal(principal));
        let mut response = next.run(request).await;
        checked.rate.apply(response.headers_mut());
        if is_mutation(&method) {
            // Toute écriture faite par un jeton laisse une trace : qui (le nom et
            // l'identifiant du jeton, jamais le secret), quoi (méthode et chemin,
            // sans la chaîne de requête ni le corps), et le résultat.
            tracing::info!(
                token = %api_token.name,
                token_id = api_token.id,
                %method,
                path = %full_path,
                status = response.status().as_u16(),
                ip = ?ip,
                "API write by token"
            );
        }
        return response;
    }

    // Clé d'appareil de l'application mobile : vérifiée, comptée et bornée
    // avant tout le reste. `rate` n'existe que pour elle.
    let (token, user, verified, rate) = if device_key::extract(request.headers()).is_some() {
        let (method, uri) = (request.method().clone(), request.uri().clone());
        match device_key_identity(&state.pool, request.headers(), &method, &uri).await {
            Ok((token, user, verified, rate)) => (token, user, verified, Some(rate)),
            Err(response) => return *response,
        }
    } else {
        match current_session_details(&state.pool, request.headers()).await {
            Ok(Some((token, user, verified))) => (token, user, verified, None),
            Ok(None) => {
                return AuthError::Unauthorized("Authentication required.".into()).into_response();
            }
            Err(error) => return error.into_response(),
        }
    };

    // Un écran mural ne joint que ce que lit le mur : tout le reste, lecture
    // comprise, est refusé avant même le calcul de ses droits.
    if user.role.is_wall() && !wall::is_wall_route(request.method(), request.uri().path()) {
        return AuthError::Forbidden(wall::WALL_ONLY_MESSAGE.into()).into_response();
    }

    // Mode mural coupé (réglage « Modules ») : ses comptes n'ont plus rien à lire.
    if user.role.is_wall() && !crate::features::load(&state.pool).await.wall {
        return AuthError::Forbidden("The wall module is turned off.".into()).into_response();
    }

    // Politique « second facteur obligatoire » : un administrateur ou un
    // opérateur qui n'en a pas ne peut plus que l'enrôler. Le réglage n'est lu
    // que pour les comptes qu'il pourrait viser (jamais un écran mural).
    if !policy::allowed_while_blocked(request.method(), request.uri().path()) {
        match policy::setup_required(&state.pool, &user, verified.via).await {
            Ok(false) => {}
            Ok(true) => return AuthError::totp_setup_required().into_response(),
            Err(error) => return AuthError::from(error).into_response(),
        }
    }

    // Rôle personnalisé : la permission qui ouvre cette route, s'il y en a une.
    let delegated = permissions::granted(&user, request.method(), request.uri().path());

    let access = match teams::access_for_user(&state.pool, &user).await {
        Ok(access) => access,
        Err(error) => return AuthError::from(error).into_response(),
    };
    // Mode MSP : le client choisi dans l'en-tête limite l'affichage. Jamais
    // plus de droits : voir `clients::narrow`.
    let access =
        match clients::apply_view(&state.pool, request.headers(), access, user.role.is_admin())
            .await
        {
            Ok(access) => access,
            Err(error) => return AuthError::from(error).into_response(),
        };

    if is_mutation(request.method()) {
        // Une clé d'appareil n'est jamais envoyée d'office par un navigateur
        // (et la requête n'a pas de cookie) : pas de CSRF possible, pas de
        // preuve d'origine à exiger.
        if rate.is_none()
            && let Err(reason) = same_origin(request.headers())
        {
            return AuthError::Forbidden(reason.into()).into_response();
        }
        let path = request.uri().path();
        // Un opérateur restreint par ses équipes peut aussi modifier les
        // équipements des dossiers qu'il gère : le niveau est vérifié juste
        // après, par le garde des équipes.
        let allowed = user.role.is_admin()
            || is_self_service(path)
            || delegated.is_some()
            || (user.role.can_operate() && is_operator_route(request.method(), path))
            || (user.role.can_operate()
                && access.is_scoped()
                && teams::is_manage_route(request.method(), path));
        if !allowed {
            return AuthError::admin_required().into_response();
        }
    }

    if let Err(error) =
        teams::guard(&state.pool, &access, request.method(), request.uri().path()).await
    {
        return error.into_response();
    }

    request.extensions_mut().insert(teams::CurrentAccess(access));
    if let Some(permission) = delegated {
        request.extensions_mut().insert(Delegated(permission));
    }

    // Dernière activité, pour la liste « mes sessions » : au plus une écriture
    // toutes les quelques minutes, et seulement pour une requête admise. Un
    // échec ne coûte que l'horodatage. Un écran mural et l'application mobile
    // renouvellent au passage leur session (voir `session::touch`) — et leur
    // cookie, s'ils en ont un : ils restent connectés tant qu'ils servent.
    let mut renewed = None;
    if verified.needs_touch(chrono::Utc::now()) {
        let ip = token::request_ip(request.extensions(), request.headers());
        let slide = session::sliding_days(user.role.is_wall(), verified.via);
        match session::touch(&state.pool, token.id(), ip, slide).await {
            Ok(()) if verified.credential == Credential::Cookie => {
                renewed = slide.map(|days| cookie::set_for_days(&token, days));
            }
            Ok(()) => {}
            Err(error) => tracing::warn!(?error, "activité de la session non notée"),
        }
    }

    request.extensions_mut().insert(CurrentSessionInfo(verified));
    request.extensions_mut().insert(CurrentSession(token));
    request.extensions_mut().insert(CurrentPrincipal(Principal::User(user.clone())));
    request.extensions_mut().insert(CurrentUser(user));
    let mut response = next.run(request).await;
    // Le cookie renouvelé ne passe pas devant celui que la route pose ou
    // efface elle-même (déconnexion) : le dernier posé l'emporterait.
    if let Some(value) = renewed
        && !response.headers().contains_key(header::SET_COOKIE)
    {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    if let Some(rate) = rate {
        rate.apply(response.headers_mut());
    }
    response
}

/// Vérifie la clé d'appareil d'une requête et ce qu'elle a le droit de faire
/// ici : jamais avec un cookie de session (401), seulement pour une session
/// `mobile` ouverte en mode clé (401 sinon, comme une clé inconnue), jamais
/// pour gérer comptes et jetons (403), au plus
/// [`device_key::RATE_LIMIT_PER_MINUTE`] appels par minute (429).
async fn device_key_identity(
    pool: &Db,
    headers: &HeaderMap,
    method: &Method,
    uri: &axum::http::Uri,
) -> Result<(SessionToken, User, session::Verified, token::RateStatus), Box<Response>> {
    let refuse = |error: AuthError| Box::new(error.into_response());
    if cookie::extract(headers).is_some() {
        return Err(refuse(AuthError::Unauthorized(
            "Send either the device key or the session cookie, not both.".into(),
        )));
    }
    let unknown = || refuse(AuthError::Unauthorized("Authentication required.".into()));
    let raw = device_key::extract(headers).ok_or_else(unknown)?;
    let token = SessionToken::parse_device_key(raw).ok_or_else(unknown)?;
    let verified = match session::authenticate(pool, &token).await {
        Ok(Some(verified)) => verified,
        Ok(None) => return Err(unknown()),
        Err(error) => return Err(refuse(error.into())),
    };
    if verified.credential != Credential::DeviceKey || verified.via != Some(session::Via::Mobile) {
        return Err(unknown());
    }
    let user = match users::get(pool, verified.user_id).await {
        Ok(Some(user)) if !user.disabled && !user.role.is_wall() => user,
        Ok(_) => {
            if let Err(error) = session::delete(pool, token.id()).await {
                return Err(refuse(error.into()));
            }
            return Err(unknown());
        }
        Err(error) => return Err(refuse(error.into())),
    };
    let rate = match device_key::count(token.id()) {
        Ok(rate) => rate,
        Err(retry_after) => {
            tracing::warn!(user = %user.username, "mobile device key rate limit reached");
            return Err(Box::new(device_key::too_many_requests(retry_after)));
        }
    };
    if device_key::is_denied(method, uri.path()) {
        let mut response = AuthError::Forbidden(device_key::DENIED_MESSAGE.into()).into_response();
        rate.apply(response.headers_mut());
        return Err(Box::new(response));
    }
    Ok((token, user, verified, rate))
}

/// Vérifie le jeton d'API d'une requête et ce qu'il a le droit de faire ici.
///
/// Jeton inconnu ou révoqué : 401 ; route interdite aux jetons : 403 ; écriture
/// avec un jeton `read` : 403 ; jeton qui boucle : 429 — les mêmes réponses que
/// le point d'entrée MCP, qui passe par la même vérification.
async fn bearer_identity(
    state: &AppState,
    headers: &HeaderMap,
    ip: Option<IpAddr>,
    method: &Method,
    path: &str,
) -> Result<token::Checked, Box<Response>> {
    let checked = token::check(&state.pool, headers, ip, Scope::Read)
        .await
        .map_err(|error| Box::new(error.into_response()))?;
    let refuse = |error: AuthError| {
        let mut response = error.into_response();
        checked.rate.apply(response.headers_mut());
        Box::new(response)
    };
    if is_token_denied(path) {
        return Err(refuse(AuthError::Forbidden(TOKEN_DENIED_MESSAGE.into())));
    }
    if is_mutation(method) {
        checked
            .token
            .require(Scope::Write)
            .map_err(|reason| refuse(AuthError::Forbidden(reason)))?;
    }
    Ok(checked)
}

/// Vrai si la route est de celles qu'un jeton d'API ne peut pas appeler.
fn is_token_denied(path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    TOKEN_DENIED.iter().any(|prefix| {
        path == *prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Une écriture portée par le cookie de session doit prouver qu'elle vient de
/// chez nous : l'en-tête posé par l'interface, à défaut les métadonnées de
/// récupération du navigateur (`Sec-Fetch-Site`), à défaut une `Origin` en
/// `https://` qui coïncide avec l'hôte — une page en clair au même nom (servie
/// par qui intercepte le réseau, puisque nous ne servons que HTTPS) n'est pas
/// des nôtres. Sans rien de tout cela, c'est un formulaire tiers ou un
/// client qui n'a pas lu la documentation ; les deux sont refusés, avec le mot
/// de passe du remède.
fn same_origin(headers: &HeaderMap) -> Result<(), &'static str> {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    if value(CSRF_HEADER).is_some_and(|v| v.eq_ignore_ascii_case(CSRF_VALUE)) {
        return Ok(());
    }
    if let Some(site) = value("sec-fetch-site") {
        return match site {
            "same-origin" | "none" => Ok(()),
            _ => Err(CROSS_SITE),
        };
    }
    if let Some(origin) = value("origin") {
        let Some(origin_host) = origin.strip_prefix("https://") else { return Err(CROSS_SITE) };
        let origin_host = origin_host.split('/').next().unwrap_or(origin_host);
        return match value("host") {
            Some(host) if host.eq_ignore_ascii_case(origin_host) => Ok(()),
            _ => Err(CROSS_SITE),
        };
    }
    Err(NO_PROOF)
}

/// La même preuve d'origine, exigée par les routes publiques qui écrivent sans
/// session : réinitialisation du mot de passe, acceptation d'une invitation.
pub fn require_same_origin(headers: &HeaderMap) -> Result<(), AuthError> {
    same_origin(headers).map_err(|reason| AuthError::Forbidden(reason.into()))
}

const CROSS_SITE: &str = "Cross-site request refused.";
const NO_PROOF: &str = "State-changing requests must carry the header \
                        `X-Requested-With: DumbMonit` (browsers add it automatically \
                        through the web interface).";

fn is_mutation(method: &Method) -> bool {
    matches!(*method, Method::POST | Method::PUT | Method::DELETE | Method::PATCH)
}

/// Le routeur `/api` est imbriqué : selon la couche, le chemin vu ici porte ou non
/// le préfixe. On tolère les deux plutôt que de dépendre de ce détail.
fn is_self_service(path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    SELF_SERVICE.contains(&path)
        || is_own_push_device(path)
        || is_own_oncall_profile(path)
        || is_own_passkey(path)
        || is_own_session(path)
        || is_own_dashboard(path)
}

/// Tableaux de bord : chacun crée, modifie et supprime *les siens*, et choisit
/// sa page d'accueil (`/dashboards/home`). Le gestionnaire (`api::dashboards`)
/// cache les tableaux privés d'autrui, réserve aux administrateurs la
/// modification d'un tableau partagé qui n'est pas le leur et l'accueil de
/// l'instance (`/dashboards/home/instance`, hors de cette liste), et refuse les
/// jetons.
fn is_own_dashboard(path: &str) -> bool {
    path == "/dashboards"
        || path == "/dashboards/home"
        || path
            .strip_prefix("/dashboards/")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Sessions : chacun ferme *les siennes* (`api::sessions` filtre par compte).
/// L'identifiant est la partie publique du cookie, en hexadécimal.
fn is_own_session(path: &str) -> bool {
    path.strip_prefix("/auth/sessions/")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Contacts, heures calmes et lien de calendrier d'astreinte : chacun gère les
/// siens (`api::oncall`), en session seulement — les gestionnaires exigent un
/// compte connecté et ne voient que ce compte.
fn is_own_oncall_profile(path: &str) -> bool {
    let digits = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    match path {
        "/account/contacts" | "/account/oncall" | "/account/oncall/calendar" => true,
        _ => path
            .strip_prefix("/account/contacts/")
            .is_some_and(|rest| digits(rest) || rest.strip_suffix("/test").is_some_and(digits)),
    }
}

/// Clés d'accès : chacun renomme et retire *les siennes* (`api::passkeys` filtre
/// par compte), comme il gère son TOTP.
fn is_own_passkey(path: &str) -> bool {
    path.strip_prefix("/auth/passkeys/")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Abonnements Web Push : chacun abonne, teste et retire *ses* appareils, ce
/// qui ne touche à rien de la supervision. Les gestionnaires (`api::webpush`)
/// ne voient que les abonnements du compte connecté et refusent les jetons.
fn is_own_push_device(path: &str) -> bool {
    path == "/webpush/test"
        || path == "/webpush/subscriptions"
        || path
            .strip_prefix("/webpush/subscriptions/")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Vrai si l'écriture `method path` fait partie de ce qu'un opérateur peut faire.
pub fn is_operator_route(method: &Method, path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    OPERATOR_ROUTES.iter().any(|(allowed, pattern)| {
        *allowed == method.as_str() && {
            let mut wanted = pattern.split('/');
            let mut actual = path.split('/');
            loop {
                match (wanted.next(), actual.next()) {
                    (None, None) => break true,
                    (Some("*"), Some(segment)) if !segment.is_empty() => {}
                    (Some(w), Some(a)) if w == a => {}
                    _ => break false,
                }
            }
        }
    })
}

/// Relit le cookie et confirme la session auprès de la base, puis charge le
/// compte. Une session dont le compte est désactivé ou a disparu est fermée.
///
/// Rendre `None` plutôt qu'une erreur pour un cookie absent, illisible, inconnu ou
/// expiré : de l'extérieur, ces cas sont le même — « pas authentifié » — et les
/// distinguer dans la réponse aiderait surtout celui qui cherche à deviner.
pub async fn current_session(
    pool: &Db,
    headers: &HeaderMap,
) -> Result<Option<(SessionToken, User)>, AuthError> {
    Ok(current_session_details(pool, headers).await?.map(|(token, user, _)| (token, user)))
}

/// Comme [`current_session`], avec ce que la base dit de la session : façon
/// dont elle a été ouverte, dernière activité notée.
pub async fn current_session_details(
    pool: &Db,
    headers: &HeaderMap,
) -> Result<Option<(SessionToken, User, session::Verified)>, AuthError> {
    let Some(token) = cookie::extract(headers) else { return Ok(None) };
    let Some(verified) = session::authenticate(pool, &token).await? else { return Ok(None) };
    // La clé d'appareil de l'application mobile ne s'ouvre jamais par cookie :
    // elle n'aurait plus les limites d'une clé d'appareil.
    if verified.credential != Credential::Cookie {
        return Ok(None);
    }
    match users::get(pool, verified.user_id).await? {
        // Inactive trop longtemps (`DUMBMONIT_SESSION_IDLE_HOURS`) : fermée.
        Some(user) if !user.disabled => {
            let idle = session::close_if_idle(pool, token.id(), &verified, user.role.is_wall());
            Ok((!idle.await?).then_some((token, user, verified)))
        }
        _ => {
            session::delete(pool, token.id()).await?;
            Ok(None)
        }
    }
}

/// Extracteur : le compte courant, ou 401 s'il n'y en a pas.
pub struct Authenticated(pub User);

impl<S: Send + Sync> FromRequestParts<S> for Authenticated {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<CurrentUser>()
            .map(|current| Self(current.0.clone()))
            .ok_or_else(|| AuthError::Unauthorized("Authentication required.".into()))
    }
}

/// Extracteur : l'identité de la requête — compte ou jeton — ou 401.
pub struct Identity(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for Identity {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<CurrentPrincipal>()
            .map(|current| Self(current.0.clone()))
            .ok_or_else(|| AuthError::Unauthorized("Authentication required.".into()))
    }
}

/// Extracteur : une identité d'administrateur — compte `admin` ou jeton `write`
/// — ou un compte dont le rôle personnalisé ouvre cette route ([`Delegated`]).
pub struct AdminIdentity(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for AdminIdentity {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Identity(principal) = Identity::from_request_parts(parts, state).await?;
        if !principal.is_admin() && parts.extensions.get::<Delegated>().is_none() {
            return Err(AuthError::admin_required());
        }
        Ok(Self(principal))
    }
}

/// Extracteur : une identité qui peut traiter les alertes — compte `admin` ou
/// `operator`, ou jeton `write`. Réservé aux gestionnaires inscrits dans
/// [`OPERATOR_ROUTES`] ; partout ailleurs, c'est [`AdminIdentity`].
pub struct OperatorIdentity(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for OperatorIdentity {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Identity(principal) = Identity::from_request_parts(parts, state).await?;
        if !principal.can_operate() && parts.extensions.get::<Delegated>().is_none() {
            return Err(AuthError::operator_required());
        }
        Ok(Self(principal))
    }
}

/// Extracteur : le compte courant, à condition qu'il soit administrateur.
/// Réservé aux routes que les jetons ne peuvent pas appeler ; ailleurs,
/// [`AdminIdentity`] accepte aussi un jeton `write`.
pub struct AdminUser(pub User);

impl<S: Send + Sync> FromRequestParts<S> for AdminUser {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Authenticated(user) = Authenticated::from_request_parts(parts, state).await?;
        if !user.role.is_admin() {
            return Err(AuthError::admin_required());
        }
        Ok(Self(user))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_service_routes_are_recognised_with_or_without_the_prefix() {
        assert!(is_self_service("/auth/logout"));
        assert!(is_self_service("/api/auth/password"));
        assert!(is_self_service("/auth/totp/enroll"));
        assert!(!is_self_service("/targets"));
        assert!(!is_self_service("/api/users"));
        assert!(is_self_service("/api/webpush/subscriptions"));
        assert!(is_self_service("/webpush/subscriptions/12"));
        assert!(is_self_service("/webpush/test"));
        assert!(!is_self_service("/webpush/subscriptions/12/../../users"));
        assert!(!is_self_service("/webpush/subscriptions/"));
        assert!(is_self_service("/api/account/contacts"));
        assert!(is_self_service("/account/contacts/3"));
        assert!(is_self_service("/account/contacts/3/test"));
        assert!(is_self_service("/account/oncall/calendar"));
        assert!(!is_self_service("/account/contacts/3/../../../users"));
        assert!(!is_self_service("/account/contacts//test"));
        assert!(!is_self_service("/oncall/schedules"));
        assert!(is_self_service("/api/auth/passkeys/register/begin"));
        assert!(is_self_service("/auth/passkeys/register/finish"));
        assert!(is_self_service("/api/auth/passkeys/3"));
        assert!(!is_self_service("/auth/passkeys/"));
        assert!(!is_self_service("/auth/passkeys/3/../../users"));
        assert!(is_self_service("/api/auth/sessions/revoke-others"));
        assert!(is_self_service("/auth/sessions/0123abcdef"));
        assert!(!is_self_service("/auth/sessions/"));
        assert!(!is_self_service("/auth/sessions/12/../../users"));
        assert!(is_self_service("/auth/totp/recovery-codes"));
        assert!(is_self_service("/api/auth/notifications"));
        assert!(is_self_service("/auth/notifications/test"));
        assert!(is_self_service("/api/auth/mobile/pairing"));
        assert!(is_self_service("/api/auth/mobile/session"));
        assert!(is_self_service("/api/auth/mobile/push"));
        assert!(!is_self_service("/api/auth/mobile/complete"));
        assert!(!is_self_service("/auth/recovery"));
        assert!(!is_self_service("/auth/policy"));
        assert!(!is_self_service("/users/3/sessions"));
        assert!(is_self_service("/api/dashboards"));
        assert!(is_self_service("/dashboards/12"));
        assert!(!is_self_service("/dashboards/"));
        assert!(!is_self_service("/dashboards/12/../../users"));
        assert!(is_self_service("/api/dashboards/home"));
        assert!(!is_self_service("/dashboards/home/instance"));
    }

    #[test]
    fn operators_get_alert_handling_and_nothing_else() {
        let yes = |m: Method, p: &str| assert!(is_operator_route(&m, p), "{m} {p}");
        let no = |m: Method, p: &str| assert!(!is_operator_route(&m, p), "{m} {p}");
        yes(Method::POST, "/alerts/abc123/ack");
        yes(Method::DELETE, "/api/alerts/abc123/ack");
        yes(Method::POST, "/alerts/abc123/dismiss");
        yes(Method::DELETE, "/api/alerts/abc123/dismiss");
        yes(Method::POST, "/alerts/silences");
        yes(Method::PUT, "/alerts/silences/4");
        yes(Method::DELETE, "/alerts/silences/4");
        yes(Method::POST, "/alerts/history/dismiss-resolved");
        yes(Method::POST, "/alerts/history/9/dismiss");
        yes(Method::PUT, "/alerts/rules/2/overrides/7");
        yes(Method::DELETE, "/alerts/rules/2/overrides/7");
        yes(Method::POST, "/remediation/actions/3/run");
        yes(Method::POST, "/annotations");
        yes(Method::PATCH, "/annotations/4");
        yes(Method::DELETE, "/api/annotations/4");

        no(Method::PUT, "/alerts/abc123/ack");
        no(Method::POST, "/alerts//ack");
        no(Method::PUT, "/alerts/abc123/dismiss");
        no(Method::POST, "/alerts/abc/dismiss/extra");
        no(Method::POST, "/alerts/abc/ack/extra");
        no(Method::POST, "/alerts/rules");
        no(Method::PUT, "/alerts/rules/2");
        no(Method::DELETE, "/alerts/rules/2");
        no(Method::POST, "/alerts/rules/2/enable");
        no(Method::PATCH, "/alerts/silences/4");
        no(Method::POST, "/targets");
        no(Method::PUT, "/targets/1");
        no(Method::POST, "/targets/1/probe");
        no(Method::POST, "/users");
        no(Method::PUT, "/users/1");
        no(Method::POST, "/tokens");
        no(Method::PUT, "/notify/policy");
        no(Method::POST, "/notify/channels");
        no(Method::PUT, "/settings");
        no(Method::POST, "/backup/restore");
        no(Method::POST, "/status-pages");
        // La remédiation se lance, ne se configure pas, depuis un compte opérateur.
        no(Method::POST, "/remediation/actions");
        no(Method::PUT, "/remediation/actions/3");
        no(Method::POST, "/remediation/policies/1/arm");
        no(Method::POST, "/remediation/policies/1/confirm");
        no(Method::POST, "/runbooks");
        no(Method::PUT, "/annotations/4");
        no(Method::POST, "/annotations/4");
    }

    #[test]
    fn the_routes_denied_to_tokens_are_matched_by_prefix() {
        assert!(is_token_denied("/auth/me"));
        assert!(is_token_denied("/api/auth/audit"));
        assert!(is_token_denied("/users"));
        assert!(is_token_denied("/api/users/3/totp"));
        assert!(is_token_denied("/tokens/4"));
        assert!(is_token_denied("/agent/tokens"));
        assert!(!is_token_denied("/targets"));
        assert!(!is_token_denied("/api/agent/relay"));
        assert!(!is_token_denied("/authors"), "un préfixe, pas une sous-chaîne");
        assert!(is_token_denied("/api/remediation/actions/1/run"));
        assert!(!is_token_denied("/runbooks"));
    }

    #[test]
    fn a_mutation_needs_a_proof_of_origin() {
        let mut headers = HeaderMap::new();
        assert!(same_origin(&headers).is_err(), "rien du tout : refusé");

        headers.insert("x-requested-with", "dumbmonit".parse().unwrap());
        assert!(same_origin(&headers).is_ok(), "l'en-tête de l'interface suffit");

        let mut fetch = HeaderMap::new();
        fetch.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(same_origin(&fetch).is_err());
        fetch.insert("sec-fetch-site", "same-origin".parse().unwrap());
        assert!(same_origin(&fetch).is_ok());

        let mut origin = HeaderMap::new();
        origin.insert("origin", "https://monit.lan:8080".parse().unwrap());
        origin.insert("host", "monit.lan:8080".parse().unwrap());
        assert!(same_origin(&origin).is_ok());
        origin.insert("origin", "http://monit.lan:8080".parse().unwrap());
        assert!(same_origin(&origin).is_err(), "une page en clair au même nom n'est pas la nôtre");
        origin.insert("origin", "http://evil.example".parse().unwrap());
        assert!(same_origin(&origin).is_err());
    }

    #[test]
    fn only_writes_are_mutations() {
        assert!(is_mutation(&Method::POST));
        assert!(is_mutation(&Method::DELETE));
        assert!(!is_mutation(&Method::GET));
        assert!(!is_mutation(&Method::HEAD));
    }
}
