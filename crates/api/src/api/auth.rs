//! Routes d'authentification.
//!
//! Savoir où l'on en est, créer le premier administrateur, se connecter, se
//! déconnecter, changer son mot de passe, se voir. L'administration des comptes
//! vit dans `api::users`, la connexion déléguée dans `api::oidc`.

use std::time::Instant;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::{Authenticated, CurrentSession, current_session_details};
use crate::auth::permissions::Permission;
use crate::auth::rate_limit::Key;
use crate::auth::session::{SignIn, UserAgent, Via};
use crate::auth::teams::TeamAccess;
use crate::auth::users::{self, Role, User};
use crate::auth::{
    AuthError, AuthResult, AuthState, audit, cookie, ldap, oidc, password, policy, saml, session,
};
use crate::state::AppState;

/// Un compte, tel que l'interface le voit. Jamais d'empreinte de mot de passe.
#[derive(Debug, Clone, Serialize)]
pub struct UserView {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    /// « password », « ldap » ou « oidc » : la façon dont ce compte se connecte.
    pub auth: &'static str,
    pub disabled: bool,
    /// Second facteur actif sur ce compte.
    pub totp_enabled: bool,
    pub created_at: String,
    pub last_login_at: Option<String>,
    /// Adresse électronique facultative, jamais un moyen de connexion.
    pub email: Option<String>,
    /// Rôle personnalisé du compte (son `role` est alors `viewer`).
    pub custom_role: Option<CustomRoleRef>,
    /// Ce que le compte peut faire, dans les termes du catalogue
    /// (`GET /api/roles/permissions`) : l'interface masque le reste.
    pub permissions: Vec<Permission>,
    /// Connexion ralentie après des échecs venus de plusieurs adresses :
    /// secondes d'attente restantes. Seulement dans `GET /api/users`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_wait_secs: Option<u64>,
}

/// Le rôle personnalisé d'un compte, désigné.
#[derive(Debug, Clone, Serialize)]
pub struct CustomRoleRef {
    pub id: i64,
    pub name: String,
}

impl From<User> for UserView {
    fn from(user: User) -> Self {
        let permissions = crate::auth::permissions::effective(&user);
        let custom_role =
            user.custom_role.as_ref().map(|r| CustomRoleRef { id: r.id, name: r.name.clone() });
        Self {
            custom_role,
            permissions,
            sign_in_wait_secs: None,
            auth: user.auth_method(),
            totp_enabled: user.totp_enabled,
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            role: user.role,
            disabled: user.disabled,
            created_at: user.created_at,
            last_login_at: user.last_login_at,
            email: user.email,
        }
    }
}

/// Ce que l'écran de connexion a besoin de savoir du SSO, sans session.
#[derive(Debug, Serialize)]
pub struct OidcStatus {
    pub enabled: bool,
    pub provider_name: String,
    pub login_url: &'static str,
}

/// Ce que l'écran de connexion a besoin de savoir de la connexion SAML : le
/// bouton à montrer. Il mène à `/api/auth/saml/start`.
#[derive(Debug, Serialize)]
pub struct SamlStatus {
    pub enabled: bool,
    pub label: String,
}

/// Ce que l'écran de connexion a besoin de savoir de l'annuaire : seulement
/// s'il est actif, pour le dire à côté du formulaire.
#[derive(Debug, Serialize)]
pub struct LdapStatus {
    pub enabled: bool,
}

/// État de l'authentification, tel que l'interface le lit au chargement.
///
/// `configured: false` signifie « instance vierge » : l'interface propose alors la
/// création du premier administrateur au lieu de l'écran de connexion.
#[derive(Debug, Serialize)]
pub struct StatusView {
    configured: bool,
    authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<UserView>,
    oidc: OidcStatus,
    ldap: LdapStatus,
    saml: SamlStatus,
    /// Au moins une clé d'accès est enregistrée : l'écran de connexion propose
    /// de s'en servir.
    passkeys: bool,
    /// Mode démonstration publique : l'écran de connexion propose le compte
    /// `demo`, et toute écriture sera refusée (voir `crate::demo`).
    demo: bool,
    /// HTTPS du port de l'interface, pour la bannière « session en clair ».
    https: HttpsStatus,
    /// La politique de l'instance retient ce compte à l'enrôlement du second
    /// facteur : l'interface n'affiche rien d'autre (voir `auth::policy`).
    totp_setup_required: bool,
    /// « Mot de passe oublié ? » envoie un lien par courriel ; faux, l'écran
    /// de connexion renvoie à la documentation (voir `api::recovery`).
    password_reset: bool,
}

/// Ce que l'interface doit savoir du HTTPS avant même la connexion : rien de
/// secret, l'empreinte du certificat est celle que tout client reçoit.
#[derive(Debug, Serialize)]
pub struct HttpsStatus {
    /// Le port de l'interface sert aussi HTTPS.
    available: bool,
    /// Cette requête arrive en HTTPS (direct, ou mandataire de confiance).
    secure: bool,
    /// Empreinte SHA-256 du certificat servi, à comparer avec celle que le
    /// navigateur affiche.
    fingerprint_sha256: Option<String>,
    /// Le certificat servi est autosigné : le navigateur avertira.
    self_signed: bool,
}

/// Corps de `setup`. `username` est facultatif : « admin » par défaut.
///
/// `Debug` est écrit à la main — comme pour les identifiants d'équipement — afin
/// qu'aucune trace de requête ne puisse imprimer le mot de passe.
#[derive(Deserialize)]
pub struct SetupPayload {
    /// Code affiché dans le journal du serveur au démarrage.
    #[serde(default)]
    setup_code: String,
    #[serde(default)]
    username: Option<String>,
    password: String,
}

impl std::fmt::Debug for SetupPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SetupPayload {{ setup_code: <redacted>, username: {:?}, password: <redacted> }}",
            self.username
        )
    }
}

/// Seau des tentatives de code dont l'adresse est inconnue.
const SETUP_BUCKET: &str = "\u{0}setup";

/// Seaux d'une tentative de code de première configuration : l'adresse seule.
///
/// Un seau commun à toutes les adresses laisserait n'importe qui sur le réseau
/// tenir le propriétaire dehors en échouant exprès toutes les cinq minutes. Le
/// code (une cinquantaine de bits, renouvelé à chaque démarrage) rend inutile de
/// cumuler les essais de plusieurs adresses. Sans adresse connue, un seau commun
/// reste le seul recours.
fn setup_keys(ip: Option<std::net::IpAddr>) -> Vec<Key> {
    match ip {
        Some(ip) => vec![Key::ip(ip)],
        None => vec![Key::User(SETUP_BUCKET.to_string(), None)],
    }
}

/// Corps de `login`. Sans `username`, le mot de passe seul suffit tant qu'il n'y
/// a qu'un compte local : c'est ce que l'ancienne interface envoie.
#[derive(Deserialize)]
pub struct LoginPayload {
    #[serde(default)]
    username: Option<String>,
    password: String,
}

impl std::fmt::Debug for LoginPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LoginPayload {{ username: {:?}, password: <redacted> }}", self.username)
    }
}

/// Corps de `password` : l'actuel prouve qu'on a le droit, le nouveau le remplace.
#[derive(Deserialize)]
pub struct ChangePayload {
    current_password: String,
    new_password: String,
}

impl std::fmt::Debug for ChangePayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChangePayload { current_password: <redacted>, new_password: <redacted> }")
    }
}

/// `GET /api/auth/status` — toujours accessible, y compris sans session.
///
/// C'est le seul moyen pour l'interface de savoir quel écran afficher ; la
/// protéger la rendrait inutile.
pub async fn status(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    headers: HeaderMap,
) -> AuthResult<Json<StatusView>> {
    let configured = auth.is_configured(&state.pool).await?;
    let session = if configured {
        current_session_details(&state.pool, &headers).await?
    } else {
        // Instance vierge : il n'y a pas encore de compte, donc pas de session.
        None
    };
    let totp_setup_required = match &session {
        Some((_, user, verified)) => {
            policy::setup_required(&state.pool, user, verified.via).await?
        }
        None => false,
    };
    let user = session.map(|(_, user, _)| UserView::from(user));
    let resolved = oidc::resolve(&state.pool, &state.cipher, &state.config.oidc).await?;
    let directory = ldap::resolve(&state.pool, &state.cipher, &state.config.ldap).await?;
    let saml_config = saml::load(&state.pool).await?;
    Ok(Json(StatusView {
        configured,
        authenticated: user.is_some(),
        user,
        oidc: OidcStatus {
            enabled: resolved.config.enabled(),
            provider_name: resolved.config.provider_name,
            login_url: "/api/auth/oidc/start",
        },
        ldap: LdapStatus { enabled: directory.config.enabled() },
        saml: SamlStatus { enabled: saml_config.usable(), label: saml_config.label().to_string() },
        passkeys: configured && crate::auth::passkeys::count(&state.pool, None).await? > 0,
        demo: state.config.demo,
        totp_setup_required,
        password_reset: configured
            && !state.config.demo
            && super::recovery::self_service_available(&state).await,
        https: {
            let summary = state.web_tls().summary();
            HttpsStatus {
                // Le port ne sert que HTTPS : toujours vrai, gardé pour les
                // clients qui lisent ces champs.
                available: true,
                secure: true,
                self_signed: summary
                    .as_ref()
                    .is_some_and(|s| s.source == crate::web_tls::Source::SelfSigned),
                fingerprint_sha256: summary.map(|s| s.fingerprint_sha256),
            }
        },
    }))
}

/// Ce que les équipes ouvrent au compte, pour que l'interface masque ce qu'il
/// ne peut pas ouvrir. Le serveur l'applique de toute façon.
#[derive(Debug, Serialize)]
pub struct AccessView {
    /// Vrai si le compte est restreint par ses équipes.
    pub scoped: bool,
    pub teams: Vec<String>,
    pub grants: Vec<crate::auth::teams::Grant>,
    /// Plafond imposé par le rôle, `null` sans restriction.
    pub ceiling: Option<crate::auth::teams::Level>,
}

impl From<&crate::auth::teams::Access> for AccessView {
    fn from(access: &crate::auth::teams::Access) -> Self {
        match access.scope().filter(|_| access.is_scoped()) {
            None => Self { scoped: false, teams: Vec::new(), grants: Vec::new(), ceiling: None },
            Some(scope) => Self {
                scoped: true,
                teams: scope.teams.clone(),
                grants: scope.grants.clone(),
                ceiling: Some(scope.ceiling),
            },
        }
    }
}

/// Mode MSP, vu du compte : de quoi afficher le sélecteur de client.
#[derive(Debug, Serialize)]
pub struct MspView {
    pub enabled: bool,
    /// Administrateur MSP : voit et gère tous les clients.
    pub admin: bool,
    /// Les clients qu'il peut choisir : tous pour l'administrateur, les siens
    /// sinon. Vide mode coupé.
    pub clients: Vec<crate::auth::clients::ClientRef>,
    /// Client de la vue en cours (en-tête `X-DumbMonit-Client`), s'il y en a un.
    pub current: Option<i64>,
}

/// Réponse de `GET /api/auth/me` : le compte, et ses droits d'équipe.
#[derive(Debug, Serialize)]
pub struct MeView {
    #[serde(flatten)]
    pub user: UserView,
    pub access: AccessView,
    pub msp: MspView,
}

/// `GET /api/auth/me` — le compte de la session courante.
pub async fn me(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    TeamAccess(access): TeamAccess,
) -> AuthResult<Json<MeView>> {
    use crate::auth::clients;
    let enabled = clients::enabled(&state.pool).await?;
    let admin = user.role.is_admin();
    let clients = if !enabled {
        Vec::new()
    } else if admin {
        clients::refs(&state.pool, None).await?
    } else {
        let mine = clients::memberships(&state.pool, user.id).await?;
        clients::refs(&state.pool, Some(mine.as_slice())).await?
    };
    let current = match access.clients() {
        Some([only]) if enabled => Some(*only),
        _ => None,
    };
    let msp = MspView { enabled, admin, clients, current };
    Ok(Json(MeView { user: user.into(), access: AccessView::from(&access), msp }))
}

/// `POST /api/auth/setup` — création du premier administrateur.
///
/// Aucune session n'est ouverte au passage : l'interface enchaîne sur `login`, ce
/// qui vérifie tout de suite que le mot de passe saisi est bien celui que
/// l'utilisateur croit avoir tapé.
pub async fn setup(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    ClientIp(ip): ClientIp,
    Json(payload): Json<SetupPayload>,
) -> AuthResult<StatusCode> {
    if auth.is_configured(&state.pool).await? {
        return Err(already_configured());
    }

    // Le code prouve qu'on a la main sur le serveur : sans lui, le premier venu
    // sur le réseau prendrait l'instance avant son propriétaire.
    let keys = setup_keys(ip);
    guard_attempt(&auth, &keys).await?;
    if !crate::auth::setup_code::matches(auth.setup_code(), &payload.setup_code) {
        auth.limiter().lock().await.record_failure(&keys, Instant::now());
        audit::record(&state.pool, None, "setup.failed", None, ip).await;
        return Err(AuthError::Unauthorized(
            "Wrong setup code. It is printed in the server logs at startup \
             (docker compose logs dumbmonit) and changes at every restart."
                .into(),
        ));
    }
    auth.limiter().lock().await.record_success(&keys);
    let username = payload.username.as_deref().map(str::trim).filter(|name| !name.is_empty());
    let username = username.unwrap_or("admin");
    users::validate_username(username).map_err(AuthError::Invalid)?;
    password::validate(&payload.password)?;

    let hash = password::hash(payload.password).await?;
    if !users::insert_first_admin(&state.pool, username, &hash).await? {
        // Une autre requête a gagné la course entre la vérification et l'écriture.
        auth.remember_configured(true);
        return Err(already_configured());
    }

    auth.remember_configured(true);
    crate::first_run::record(&state.pool, crate::first_run::Milestone::Setup).await;
    tracing::info!(user = username, "first admin created");
    Ok(StatusCode::NO_CONTENT)
}

fn already_configured() -> AuthError {
    AuthError::Conflict(
        "This instance already has an admin account. Sign in, then manage users from the settings."
            .into(),
    )
}

/// `POST /api/auth/login` — ouvre une session et pose le cookie.
///
/// Quand le compte a un second facteur, la réponse est `200 {"totp_required":
/// true, "pending": …}` : le mot de passe est accepté, mais la session n'est
/// ouverte que par `POST /api/auth/login/totp` (voir `api::totp`).
pub async fn login(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    ClientIp(ip): ClientIp,
    UserAgent(user_agent): UserAgent,
    Json(payload): Json<LoginPayload>,
) -> AuthResult<Response> {
    if !auth.is_configured(&state.pool).await? {
        return Err(AuthError::Conflict(
            "No account has been created on this instance yet.".into(),
        ));
    }

    let username = payload.username.as_deref().map(str::trim).filter(|name| !name.is_empty());
    let mut keys = limiter_keys(ip, username);
    // Démonstration : le compte `demo` est partagé par tous les visiteurs. Un
    // compteur par compte laisserait un seul visiteur malveillant l'enfermer
    // pour tout le monde ; seul le seau de l'adresse du client subsiste.
    if state.config.demo {
        keys.retain(|key| matches!(key, Key::Ip(_)));
    }
    guard_attempt(&auth, &keys).await?;

    let user = match username {
        Some(username) => users::by_username(&state.pool, username).await?,
        None => users::sole_password_user(&state.pool).await?,
    };

    // Un identifiant sans mot de passe local va à l'annuaire, s'il y en a un.
    // Un compte local, lui, ne le consulte jamais : l'administrateur local reste
    // une issue de secours quand l'annuaire est en panne ou mal configuré.
    if let Some(username) = username
        && user.as_ref().is_none_or(|user| user.password_hash.is_none())
    {
        let directory = ldap::resolve(&state.pool, &state.cipher, &state.config.ldap).await?;
        if directory.config.enabled() {
            let origin = SignIn { via: Via::Ldap, ip, user_agent: user_agent.as_deref() };
            return ldap_login(
                &state,
                &auth,
                &directory.config,
                username,
                &payload.password,
                keys,
                origin,
            )
            .await;
        }
    }

    // Un compte absent, désactivé ou sans mot de passe est traité comme un mot de
    // passe faux, coût Argon2id compris : rien à apprendre en comparant les
    // réponses, ni leurs durées.
    let stored = user
        .as_ref()
        .filter(|user| !user.disabled)
        .and_then(|user| user.password_hash.clone())
        .unwrap_or_else(|| DUMMY_HASH.to_string());
    let verified = password::verify(payload.password, stored).await?;
    let Some(user) = user.filter(|user| !user.disabled && user.password_hash.is_some() && verified)
    else {
        record_failure(&state, &auth, &keys, ip).await;
        audit::record(&state.pool, username, "login.failed", None, ip).await;
        return Err(AuthError::Unauthorized(if username.is_some() {
            "Wrong username or password.".into()
        } else {
            "Wrong password.".into()
        }));
    };
    if user.totp_enabled && user.totp_secret.is_some() {
        // La connexion n'est qu'à mi-chemin : l'ardoise des tentatives n'est
        // effacée qu'une fois le code accepté. Sinon, qui tient le mot de passe
        // repartirait de zéro à chaque jeton usé, et essaierait les codes sans
        // jamais être ralenti.
        let pending = auth.pending_totp().lock().await.start(user.id, Instant::now());
        return Ok(
            Json(serde_json::json!({ "totp_required": true, "pending": pending })).into_response()
        );
    }
    auth.limiter().lock().await.record_success(&keys);

    let origin = SignIn { via: Via::Password, ip, user_agent: user_agent.as_deref() };
    open_session(&state, &user, &origin).await
}

/// Connexion par l'annuaire : l'identifiant et le mot de passe sont vérifiés
/// par une liaison LDAP, puis le compte est créé ou mis à jour.
///
/// Toutes les issues négatives donnent la même réponse que pour un compte
/// local — « identifiant ou mot de passe incorrect » — et la raison exacte va
/// au journal. Une panne de l'annuaire n'est pas comptée comme une tentative :
/// elle ne prouve rien sur le mot de passe, et la compter enfermerait dehors
/// des utilisateurs qui n'y sont pour rien.
async fn ldap_login(
    state: &AppState,
    auth: &AuthState,
    config: &ldap::LdapConfig,
    username: &str,
    password: &str,
    keys: Vec<Key>,
    origin: SignIn<'_>,
) -> AuthResult<Response> {
    let ip = origin.ip;
    let refuse = |reason: &str| {
        tracing::warn!(user = username, reason, "LDAP login refused");
        AuthError::Unauthorized("Wrong username or password.".into())
    };
    let verdict =
        ldap::client::authenticate(config, state.config.ldap_allow_plain, username, password).await;
    let entry = match verdict {
        Ok(ldap::client::Verdict::Accepted(entry)) => entry,
        Ok(ldap::client::Verdict::Rejected(rejection)) => {
            record_failure(state, auth, &keys, ip).await;
            audit::record(&state.pool, Some(username), "login.failed", None, ip).await;
            return Err(refuse(rejection.as_str()));
        }
        Err(error) => {
            tracing::error!(user = username, error = %error, "LDAP directory error during login");
            audit::record(&state.pool, Some(username), "login.failed", None, ip).await;
            return Err(AuthError::Unauthorized("Wrong username or password.".into()));
        }
    };
    let user = match ldap::login::provision(&state.pool, config, &entry).await? {
        Ok(user) => user,
        Err(denied) => {
            // Le mot de passe était bon : l'ardoise n'est pas noircie, mais
            // l'accès est refusé avec la même réponse.
            audit::record(&state.pool, Some(username), "login.failed", None, ip).await;
            return Err(refuse(denied.as_str()));
        }
    };
    if user.totp_enabled && user.totp_secret.is_some() {
        // Comme pour un compte local : l'ardoise n'est effacée qu'une fois le
        // code accepté.
        let pending = auth.pending_totp().lock().await.start(user.id, Instant::now());
        return Ok(
            Json(serde_json::json!({ "totp_required": true, "pending": pending })).into_response()
        );
    }
    auth.limiter().lock().await.record_success(&keys);
    open_session(state, &user, &origin).await
}

/// Ouvre la session d'un compte dont l'identité vient d'être établie et pose le
/// cookie. Partagé avec le second facteur et les clés d'accès.
pub async fn open_session(
    state: &AppState,
    user: &User,
    origin: &SignIn<'_>,
) -> AuthResult<Response> {
    let ip = origin.ip;
    let token = session::create(&state.pool, user.id, origin).await?;
    users::touch_login(&state.pool, user.id).await?;
    audit::record(&state.pool, Some(&user.username), "login", None, ip).await;
    tracing::info!(user = %user.username, "login succeeded");
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie::set(&token))]).into_response())
}

/// Seaux du compteur de tentatives : l'adresse du client (son /64 en IPv6), le
/// compte visé depuis cette adresse, et le compte seul, toutes adresses
/// confondues (voir `auth::rate_limit`).
pub fn limiter_keys(ip: Option<std::net::IpAddr>, username: Option<&str>) -> Vec<Key> {
    let mut keys = Vec::with_capacity(3);
    if let Some(ip) = ip {
        keys.push(Key::ip(ip));
    }
    // Sans identifiant (ancien formulaire), c'est le compte local unique qui est
    // visé : une clé vide le désigne aussi bien.
    keys.push(Key::user(username.unwrap_or(""), ip));
    keys.push(Key::account(username.unwrap_or("")));
    keys
}

/// Compte un échec dans les seaux de la tentative. Quand le seau du compte se
/// ferme (attaque répartie sur plusieurs adresses), l'inscrit au journal
/// d'audit — une fois par fermeture, pas à chaque essai.
pub async fn record_failure(
    state: &AppState,
    auth: &AuthState,
    keys: &[Key],
    ip: Option<std::net::IpAddr>,
) {
    let throttled = auth.limiter().lock().await.record_failure(keys, Instant::now());
    if let Some(account) = throttled {
        tracing::warn!(%account, "sign-in slowed down for this account after repeated failures");
        audit::record(&state.pool, None, "login.throttled", Some(&account), ip).await;
    }
}

/// Empreinte d'un mot de passe inconnu, vérifiée quand le compte n'existe pas,
/// pour que la réponse prenne le même temps qu'une vraie vérification.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2VsLWRlLXJlbXBsaXNzYWdl$\
                          Yl2wR9v5N4FSGz8m2q4y3Hc1yq0x0eE6Xk1wJ9Q7Kf0";

/// `POST /api/auth/logout` — ferme la session courante et efface le cookie.
pub async fn logout(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    user: Option<Extension<crate::auth::middleware::CurrentUser>>,
    current: Option<Extension<CurrentSession>>,
) -> AuthResult<Response> {
    if let Some(Extension(CurrentSession(token))) = current {
        session::delete(&state.pool, token.id()).await?;
        let actor = user.as_ref().map(|Extension(user)| user.0.username.as_str());
        audit::record(&state.pool, actor, "logout", None, ip).await;
    }
    // Le cookie est effacé même sans session en base : c'est la seule façon de se
    // débarrasser d'un cookie devenu inutilisable.
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie::clear())]).into_response())
}

/// `POST /api/auth/password` — remplace son mot de passe et se déconnecte partout
/// ailleurs.
///
/// Fermer les autres sessions n'est pas un supplément : c'est précisément le geste
/// qu'on attend de ce bouton quand on croit son mot de passe compromis. La session
/// qui fait la demande, elle, survit — sinon on se mettrait dehors soi-même.
pub async fn change_password(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthState>,
    Authenticated(user): Authenticated,
    ClientIp(ip): ClientIp,
    current: Option<Extension<CurrentSession>>,
    Json(payload): Json<ChangePayload>,
) -> AuthResult<StatusCode> {
    let Some(stored) = user.password_hash.clone() else {
        return Err(AuthError::Conflict(
            "This account signs in through the identity provider: there is no password to change."
                .into(),
        ));
    };

    let keys = limiter_keys(ip, Some(&user.username));
    guard_attempt(&auth, &keys).await?;

    if !password::verify(payload.current_password, stored).await? {
        record_failure(&state, &auth, &keys, ip).await;
        return Err(AuthError::Unauthorized("Current password is wrong.".into()));
    }
    auth.limiter().lock().await.record_success(&keys);

    password::validate(&payload.new_password)?;
    let hash = password::hash(payload.new_password).await?;
    users::set_password_hash(&state.pool, user.id, &hash).await?;

    let keep = current.as_ref().map(|Extension(CurrentSession(token))| token.id());
    let closed = session::delete_for_user(&state.pool, user.id, keep).await?;
    audit::record(&state.pool, Some(&user.username), "password.changed", None, ip).await;
    tracing::info!(user = %user.username, sessions_closed = closed, "password changed");

    Ok(StatusCode::NO_CONTENT)
}

/// Refuse la tentative si l'un des seaux est en cours de blocage.
pub async fn guard_attempt(auth: &AuthState, keys: &[Key]) -> AuthResult<()> {
    auth.limiter().lock().await.check(keys, Instant::now()).map_err(|retry_after| {
        AuthError::TooManyAttempts {
            message: format!("Too many failed attempts. Try again in {retry_after} seconds."),
            retry_after,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_echecs_de_code_d_une_adresse_ne_bloquent_pas_les_autres() {
        let attaquant: std::net::IpAddr = "192.168.1.66".parse().unwrap();
        let proprietaire: std::net::IpAddr = "192.168.1.10".parse().unwrap();
        let mut buckets = crate::auth::rate_limit::Buckets::new();
        let now = Instant::now();
        for _ in 0..20 {
            buckets.record_failure(&setup_keys(Some(attaquant)), now);
        }
        assert!(buckets.check(&setup_keys(Some(attaquant)), now).is_err());
        assert!(
            buckets.check(&setup_keys(Some(proprietaire)), now).is_ok(),
            "the owner must not be locked out of setup by someone else's failures"
        );
    }

    /// Garde-fou : une régression ici recopierait des mots de passe en clair dans
    /// les journaux à la première trace de requête.
    #[test]
    fn debug_never_leaks_a_secret() {
        let secrets = ["s3cr3t-actuel", "s3cr3t-nouveau", "s3cr3t-connexion"];

        let rendered = format!(
            "{:?} {:?} {:?}",
            LoginPayload { username: Some("admin".into()), password: secrets[2].into() },
            SetupPayload { setup_code: "code".into(), username: None, password: secrets[2].into() },
            ChangePayload { current_password: secrets[0].into(), new_password: secrets[1].into() },
        );

        for secret in secrets {
            assert!(!rendered.contains(secret), "le secret {secret} a fuité dans : {rendered}");
        }
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    #[tokio::test]
    async fn the_dummy_hash_is_a_readable_phc_string() {
        // S'il devenait illisible, un identifiant inconnu provoquerait une 500 au
        // lieu d'un 401 — et trahirait qu'il est inconnu.
        assert!(!password::verify("n'importe-quoi".into(), DUMMY_HASH.into()).await.unwrap());
    }
}
