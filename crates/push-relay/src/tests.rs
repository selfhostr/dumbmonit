//! Tests des routes DumbMonit, de bout en bout dans le routeur, avec de faux
//! services de remise, et du choix de l'application.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use p256::ecdsa::SigningKey;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::apps::{App, Apps};
use crate::fcm::{Outgoing, PushSender, SendError};
use crate::routes::{Limits, MAX_BODY, Relay, router};
use crate::seal::{Platform, Sealer, Subscription};
use crate::vapid::testing::{authorization, public_key, signing_key};

const PUBLIC: &str = "https://push.example.org";

/// Ce que le faux FCM a reçu : jeton, corps en base64, urgence, durée.
type Sent = (String, String, String, u64);

struct FakeFcm {
    outcome: Result<(), SendError>,
    sent: Mutex<Vec<Sent>>,
}

impl FakeFcm {
    fn new(outcome: Result<(), SendError>) -> Arc<Self> {
        Arc::new(Self { outcome, sent: Mutex::new(Vec::new()) })
    }

    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
}

#[async_trait]
impl PushSender for FakeFcm {
    async fn send(&self, message: &Outgoing<'_>) -> Result<(), SendError> {
        let sent = (
            message.token.to_string(),
            STANDARD.encode(message.body),
            message.urgency.to_string(),
            message.ttl_secs,
        );
        self.sent.lock().unwrap().push(sent);
        self.outcome
    }
}

fn sealer() -> Sealer {
    Sealer::parse(&format!("k1:{}", STANDARD.encode([5u8; 32]))).unwrap()
}

/// Routeur servant les applications données.
fn app_with(apps: Vec<App>, limits: Limits) -> Router {
    let mut registry = Apps::default();
    for app in apps {
        registry.insert(app);
    }
    let url = reqwest::Url::parse(PUBLIC).unwrap();
    router(Arc::new(Relay::new(Some(sealer()), &url, Arc::new(registry), limits, None)))
}

fn dumbmonit(fcm: Option<Arc<dyn PushSender>>, apns: Option<Arc<dyn PushSender>>) -> App {
    App { id: "dumbmonit".into(), fcm, apns }
}

fn app(sender: Option<Arc<dyn PushSender>>, limits: Limits) -> Router {
    app_with(vec![dumbmonit(sender, None)], limits)
}

/// Routeur avec un faux FCM et un faux APNs.
fn app_both(fcm: Arc<FakeFcm>, apns: Option<Arc<FakeFcm>>) -> Router {
    let apns = apns.map(|apns| apns as Arc<dyn PushSender>);
    app_with(vec![dumbmonit(Some(fcm), apns)], Limits::default())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

async fn call(app: &Router, mut request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let peer = SocketAddr::from(([203, 0, 113, 1], 40_000));
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, body)
}

fn register_request(token: &str, vapid: &str) -> Request<Body> {
    let body = json!({ "token": token, "vapid": vapid }).to_string();
    Request::post("/v1/register")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

/// Enregistre un abonnement et renvoie le chemin de son adresse.
async fn register(app: &Router, server: &SigningKey) -> String {
    let request = register_request("tok:abc_1", &public_key(server));
    let (status, headers, body) = call(app, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    let body: Value = serde_json::from_slice(&body).unwrap();
    let endpoint = body["endpoint"].as_str().unwrap();
    assert!(endpoint.len() < 2048, "the DumbMonit server accepts endpoints up to 2048");
    let path = endpoint.strip_prefix(PUBLIC).expect("endpoint on the public URL");
    assert!(path.starts_with("/v1/p/"));
    assert!(!endpoint.contains("tok:abc_1"), "the FCM token is sealed");
    path.to_string()
}

fn push_request(path: &str, authorization: &str, body: Vec<u8>) -> Request<Body> {
    Request::post(path)
        .header("authorization", authorization)
        .header("content-encoding", "aes128gcm")
        .header("ttl", "60")
        .header("urgency", "high")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn un_message_signe_par_le_bon_serveur_part_vers_fcm() {
    let fcm = FakeFcm::new(Ok(()));
    let app = app(Some(fcm.clone()), Limits::default());
    let server = signing_key(11);
    let path = register(&app, &server).await;

    let auth = authorization(&server, PUBLIC, now() + 12 * 3600);
    let (status, _, _) = call(&app, push_request(&path, &auth, vec![1, 2, 3])).await;
    assert_eq!(status, StatusCode::CREATED);
    let expected: Vec<Sent> = vec![("tok:abc_1".into(), "AQID".into(), "high".into(), 60)];
    assert_eq!(fcm.sent(), expected);
}

#[tokio::test]
async fn une_signature_pour_un_autre_service_ou_d_un_autre_serveur_est_refusee() {
    let fcm = FakeFcm::new(Ok(()));
    let app = app(Some(fcm.clone()), Limits::default());
    let server = signing_key(11);
    let path = register(&app, &server).await;

    let wrong_aud = authorization(&server, "https://fcm.googleapis.com", now() + 3600);
    let (status, _, _) = call(&app, push_request(&path, &wrong_aud, vec![1])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let expired = authorization(&server, PUBLIC, now() - 10);
    let (status, _, _) = call(&app, push_request(&path, &expired, vec![1])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let intruder = authorization(&signing_key(12), PUBLIC, now() + 3600);
    let (status, _, _) = call(&app, push_request(&path, &intruder, vec![1])).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut unsigned = push_request(&path, "x", vec![1]);
    unsigned.headers_mut().remove("authorization");
    let (status, _, _) = call(&app, unsigned).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    assert!(fcm.sent().is_empty(), "nothing reached FCM");
}

#[tokio::test]
async fn les_requetes_mal_formees_sont_refusees() {
    let fcm = FakeFcm::new(Ok(()));
    let app = app(Some(fcm.clone()), Limits::default());
    let server = signing_key(11);
    let path = register(&app, &server).await;
    let auth = authorization(&server, PUBLIC, now() + 3600);

    let (status, _, _) = call(&app, push_request(&path, &auth, vec![0; MAX_BODY + 1])).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, _, _) = call(&app, push_request("/v1/p/AAAA", &auth, vec![1])).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown subscription");

    let mut no_ttl = push_request(&path, &auth, vec![1]);
    no_ttl.headers_mut().remove("ttl");
    assert_eq!(call(&app, no_ttl).await.0, StatusCode::BAD_REQUEST);

    let mut plain = push_request(&path, &auth, vec![1]);
    plain.headers_mut().remove("content-encoding");
    assert_eq!(call(&app, plain).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let mut urgency = push_request(&path, &auth, vec![1]);
    urgency.headers_mut().insert("urgency", "asap".parse().unwrap());
    assert_eq!(call(&app, urgency).await.0, StatusCode::BAD_REQUEST);

    let (status, _, _) = call(&app, register_request("bad token", &public_key(&server))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = call(&app, register_request("tok", "not-a-key")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    assert!(fcm.sent().is_empty());
}

#[tokio::test]
async fn les_erreurs_de_fcm_sont_traduites() {
    let server = signing_key(11);
    let auth = authorization(&server, PUBLIC, now() + 3600);

    let gone = app(Some(FakeFcm::new(Err(SendError::Gone))), Limits::default());
    let path = register(&gone, &server).await;
    let (status, _, _) = call(&gone, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::GONE);

    let busy = FakeFcm::new(Err(SendError::Unavailable { retry_after: Some(30), throttled: true }));
    let busy = app(Some(busy), Limits::default());
    let path = register(&busy, &server).await;
    let (status, headers, _) = call(&busy, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(headers["retry-after"], "30");
}

#[tokio::test]
async fn sans_fcm_l_enregistrement_marche_et_l_envoi_repond_503() {
    let app = app(None, Limits::default());
    let server = signing_key(11);
    let path = register(&app, &server).await;
    let auth = authorization(&server, PUBLIC, now() + 3600);
    let (status, headers, _) = call(&app, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(headers.contains_key("retry-after"));

    let health = Request::get("/healthz").body(Body::empty()).unwrap();
    let (status, _, body) = call(&app, health).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    let expected = json!({ "status": "ok", "fcm": false, "apns": false, "apps": ["dumbmonit"] });
    assert_eq!(body, expected);

    // `/health`, au format de Plimail.
    let health = Request::get("/health").body(Body::empty()).unwrap();
    let (status, headers, body) = call(&app, health).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(&body[..], br#"{"ok":true}"#);
}

#[tokio::test]
async fn les_quotas_limitent_l_enregistrement_et_l_envoi() {
    let limits = Limits { register_per_ip: 1, push_per_ip: 100, push_per_endpoint: 1 };
    let app = app(Some(FakeFcm::new(Ok(()))), limits);
    let server = signing_key(11);
    let path = register(&app, &server).await;

    let again = register_request("tok:abc_1", &public_key(&server));
    let (status, headers, _) = call(&app, again).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.contains_key("retry-after"));

    let auth = authorization(&server, PUBLIC, now() + 3600);
    assert_eq!(call(&app, push_request(&path, &auth, vec![1])).await.0, StatusCode::CREATED);
    let (status, _, _) = call(&app, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "per-endpoint quota");
}

const IOS_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn ios_register_request(token: &str, vapid: &str) -> Request<Body> {
    let body = json!({ "token": token, "vapid": vapid, "platform": "ios" }).to_string();
    Request::post("/v1/register")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap()
}

async fn register_ios(app: &Router, server: &SigningKey) -> String {
    let (status, _, body) = call(app, ios_register_request(IOS_TOKEN, &public_key(server))).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    let endpoint = body["endpoint"].as_str().unwrap();
    assert!(!endpoint.contains(IOS_TOKEN), "the device token is sealed");
    endpoint.strip_prefix(PUBLIC).unwrap().to_string()
}

#[tokio::test]
async fn la_plateforme_scellee_choisit_fcm_ou_apns() {
    let fcm = FakeFcm::new(Ok(()));
    let apns = FakeFcm::new(Ok(()));
    let app = app_both(fcm.clone(), Some(apns.clone()));
    let server = signing_key(11);
    let auth = authorization(&server, PUBLIC, now() + 3600);

    let ios_path = register_ios(&app, &server).await;
    let (status, _, _) = call(&app, push_request(&ios_path, &auth, vec![1, 2, 3])).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(fcm.sent().is_empty(), "an iPhone never goes through FCM");
    let expected: Vec<Sent> = vec![(IOS_TOKEN.into(), "AQID".into(), "high".into(), 60)];
    assert_eq!(apns.sent(), expected);

    let android_path = register(&app, &server).await;
    let (status, _, _) = call(&app, push_request(&android_path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(fcm.sent().len(), 1);
    assert_eq!(apns.sent().len(), 1, "an Android phone never goes through APNs");
}

#[tokio::test]
async fn un_jeton_ios_doit_etre_hexadecimal_et_la_plateforme_connue() {
    let app = app_both(FakeFcm::new(Ok(())), None);
    let server = signing_key(11);
    let (status, _, _) = call(&app, ios_register_request("tok:abc_1", &public_key(&server))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "FCM-style token on iOS");
    let body = json!({ "token": IOS_TOKEN, "vapid": public_key(&server), "platform": "palm" });
    let request = Request::post("/v1/register").body(Body::from(body.to_string())).unwrap();
    assert_eq!(call(&app, request).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn apns_absent_repond_503_et_un_jeton_mort_410() {
    let server = signing_key(11);
    let auth = authorization(&server, PUBLIC, now() + 3600);

    let none = app_both(FakeFcm::new(Ok(())), None);
    let path = register_ios(&none, &server).await;
    let (status, _, _) = call(&none, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    let gone = app_both(FakeFcm::new(Ok(())), Some(FakeFcm::new(Err(SendError::Gone))));
    let path = register_ios(&gone, &server).await;
    let (status, _, _) = call(&gone, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::GONE, "the server deletes the subscription");
}

#[tokio::test]
async fn un_gros_message_passe_sur_ios_pas_sur_android() {
    let fcm = FakeFcm::new(Ok(()));
    let apns = FakeFcm::new(Ok(()));
    let app = app_both(fcm.clone(), Some(apns.clone()));
    let server = signing_key(11);
    let auth = authorization(&server, PUBLIC, now() + 3600);

    let android = register(&app, &server).await;
    let (status, _, _) = call(&app, push_request(&android, &auth, vec![7; 4000])).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let ios = register_ios(&app, &server).await;
    let (status, _, _) = call(&app, push_request(&ios, &auth, vec![7; 4000])).await;
    assert_eq!(status, StatusCode::CREATED, "APNs drops the encrypted body, not the alert");
}

// --- Plusieurs applications -------------------------------------------------

fn register_for(app: Option<&str>, platform: &str, token: &str, vapid: &str) -> Request<Body> {
    let mut body = json!({ "token": token, "vapid": vapid, "platform": platform });
    if let Some(app) = app {
        body["app"] = Value::from(app);
    }
    Request::post("/v1/register").body(Body::from(body.to_string())).unwrap()
}

async fn endpoint_path(app: &Router, request: Request<Body>) -> String {
    let (status, _, body) = call(app, request).await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    body["endpoint"].as_str().unwrap().strip_prefix(PUBLIC).unwrap().to_string()
}

#[tokio::test]
async fn l_application_scellee_choisit_ses_propres_identifiants() {
    let dm_apns = FakeFcm::new(Ok(()));
    let mail_apns = FakeFcm::new(Ok(()));
    let mail_fcm = FakeFcm::new(Ok(()));
    let mail = App {
        id: "mail".into(),
        fcm: Some(mail_fcm.clone() as Arc<dyn PushSender>),
        apns: Some(mail_apns.clone() as Arc<dyn PushSender>),
    };
    let app = app_with(vec![dumbmonit(None, Some(dm_apns.clone())), mail], Limits::default());
    let server = signing_key(11);
    let vapid = public_key(&server);
    let auth = authorization(&server, PUBLIC, now() + 3600);

    // Sans `app` : DumbMonit, comme les applications déjà publiées.
    let dm = endpoint_path(&app, register_for(None, "ios", IOS_TOKEN, &vapid)).await;
    let request = register_for(Some("mail"), "ios", IOS_TOKEN, &vapid);
    let mail_ios = endpoint_path(&app, request).await;
    let request = register_for(Some("mail"), "android", "tok:abc_1", &vapid);
    let mail_android = endpoint_path(&app, request).await;

    for path in [&dm, &mail_ios, &mail_android] {
        let (status, _, _) = call(&app, push_request(path, &auth, vec![1, 2, 3])).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    assert_eq!(dm_apns.sent().len(), 1);
    assert_eq!(mail_apns.sent().len(), 1);
    assert_eq!(mail_fcm.sent().len(), 1);
    assert_eq!(mail_fcm.sent()[0].0, "tok:abc_1");

    // DumbMonit sans FCM : 503, même si une autre application en a un.
    let request = register_for(None, "android", "tok:abc_1", &vapid);
    let dm_android = endpoint_path(&app, request).await;
    let (status, _, _) = call(&app, push_request(&dm_android, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(mail_fcm.sent().len(), 1);
}

#[tokio::test]
async fn une_application_inconnue_est_refusee_a_l_inscription() {
    let app = app(Some(FakeFcm::new(Ok(()))), Limits::default());
    let vapid = public_key(&signing_key(11));
    let request = register_for(Some("nope"), "android", "tok:abc_1", &vapid);
    let (status, _, body) = call(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(&body[..], b"unknown app");
}

/// Une adresse émise avant le relais multi-applications (sans `a`) reste
/// celle de DumbMonit.
#[tokio::test]
async fn une_ancienne_adresse_sans_application_va_a_dumbmonit() {
    let fcm = FakeFcm::new(Ok(()));
    let other = FakeFcm::new(Ok(()));
    let decoy = App {
        id: "other".into(),
        fcm: Some(other.clone() as Arc<dyn PushSender>),
        apns: None,
    };
    let app = app_with(vec![dumbmonit(Some(fcm.clone()), None), decoy], Limits::default());
    let server = signing_key(11);
    let legacy = serde_json::from_value::<Subscription>(json!({
        "t": "tok:legacy",
        "v": public_key(&server),
    }))
    .unwrap();
    assert_eq!(legacy.app, "dumbmonit");
    assert_eq!(legacy.platform, Platform::Android);
    let path = format!("/v1/p/{}", sealer().seal(&legacy));
    let auth = authorization(&server, PUBLIC, now() + 3600);
    let (status, _, _) = call(&app, push_request(&path, &auth, vec![1])).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(fcm.sent().len(), 1);
    assert!(other.sent().is_empty());
}

/// Relais Plimail seul (sans `RELAY_SEAL_KEYS`) : pas de routes `/v1/*`.
#[tokio::test]
async fn sans_cles_de_scellement_les_routes_v1_ne_sont_pas_servies() {
    let url = reqwest::Url::parse(PUBLIC).unwrap();
    let relay = Relay::new(None, &url, Arc::new(Apps::default()), Limits::default(), None);
    let app = router(Arc::new(relay));
    let vapid = public_key(&signing_key(11));
    let request = register_for(None, "android", "tok:abc_1", &vapid);
    assert_eq!(call(&app, request).await.0, StatusCode::NOT_FOUND);
    let health = Request::get("/health").body(Body::empty()).unwrap();
    assert_eq!(call(&app, health).await.0, StatusCode::OK);
}
