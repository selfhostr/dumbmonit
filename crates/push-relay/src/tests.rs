//! Tests des deux routes, de bout en bout dans le routeur, avec un faux FCM.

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

use crate::fcm::{Outgoing, PushSender, SendError};
use crate::routes::{Limits, MAX_BODY, Relay, router};
use crate::seal::Sealer;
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
            message.body_b64.to_string(),
            message.urgency.to_string(),
            message.ttl_secs,
        );
        self.sent.lock().unwrap().push(sent);
        self.outcome
    }
}

fn app(sender: Option<Arc<dyn PushSender>>, limits: Limits) -> Router {
    let sealer = Sealer::parse(&format!("k1:{}", STANDARD.encode([5u8; 32]))).unwrap();
    let url = reqwest::Url::parse(PUBLIC).unwrap();
    router(Arc::new(Relay::new(sealer, &url, sender, limits, None)))
}

/// Routeur avec un faux FCM et un faux APNs.
fn app_both(fcm: Arc<FakeFcm>, apns: Option<Arc<FakeFcm>>) -> Router {
    let sealer = Sealer::parse(&format!("k1:{}", STANDARD.encode([5u8; 32]))).unwrap();
    let url = reqwest::Url::parse(PUBLIC).unwrap();
    let apns = apns.map(|apns| apns as Arc<dyn PushSender>);
    let relay = Relay::new(sealer, &url, Some(fcm), Limits::default(), None).with_apns(apns);
    router(Arc::new(relay))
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

    let busy = FakeFcm::new(Err(SendError::Unavailable { retry_after: 30 }));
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
    assert_eq!(body, json!({ "status": "ok", "fcm": false, "apns": false }));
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
