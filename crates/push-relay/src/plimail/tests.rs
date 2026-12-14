//! Routes Plimail dans le routeur, avec un faux service de remise : port de
//! `apps/push-relay/src/app.test.ts` (mêmes cas, mêmes statuts, mêmes motifs).
//! Ce qui demande l'horloge truquée de Plimail (fenêtre de quota qui se
//! renouvelle, attentes mesurées) est vérifié dans `backoff.rs` et `limit.rs`.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use p256::ecdsa::SigningKey;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::backoff::Backoff;
use super::instances::{InstanceAuth, hash_instance_token};
use super::store::Store;
use super::{Limits, PlimailRelay, router};
use crate::apps::App;
use crate::fcm::{Outgoing, PushSender, SendError};
use crate::vapid::testing::{authorization, public_key, signing_key};

const ORIGIN: &str = "https://push.example.org";
const FCM_TOKEN: &str = "fcm-device-token-0123456789:abcdef";
const INSTANCE_TOKEN: &str = "instance-one-token-0123456789abcdefghij";
const OTHER_INSTANCE_TOKEN: &str = "instance-two-token-0123456789abcdefghij";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    token: String,
    body: Vec<u8>,
    urgency: String,
    ttl: u64,
    topic: Option<String>,
    sandbox: Option<bool>,
}

#[derive(Default)]
struct Fake {
    sent: Mutex<Vec<Sent>>,
    /// Réponses servies d'abord, une par envoi, avant `next`.
    queue: Mutex<VecDeque<Result<(), SendError>>>,
    next: Mutex<Option<SendError>>,
}

impl Fake {
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    fn answer(&self, error: SendError) {
        *self.next.lock().unwrap() = Some(error);
    }

    fn queue(&self, answers: impl IntoIterator<Item = Result<(), SendError>>) {
        self.queue.lock().unwrap().extend(answers);
    }
}

#[async_trait]
impl PushSender for Fake {
    async fn send(&self, message: &Outgoing<'_>) -> Result<(), SendError> {
        self.sent.lock().unwrap().push(Sent {
            token: message.token.to_string(),
            body: message.body.to_vec(),
            urgency: message.urgency.to_string(),
            ttl: message.ttl_secs,
            topic: message.topic.map(str::to_string),
            sandbox: message.sandbox,
        });
        if let Some(answer) = self.queue.lock().unwrap().pop_front() {
            return answer;
        }
        match *self.next.lock().unwrap() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

struct Harness {
    app: Router,
    relay: Arc<PlimailRelay>,
    fcm: Arc<Fake>,
    apns: Option<Arc<Fake>>,
}

async fn harness_with(limits: Limits, apns: bool) -> Harness {
    let fcm = Arc::new(Fake::default());
    let apns = apns.then(|| Arc::new(Fake::default()));
    let app = App {
        id: "plimail".into(),
        fcm: Some(fcm.clone() as Arc<dyn PushSender>),
        apns: apns.clone().map(|apns| apns as Arc<dyn PushSender>),
    };
    let instances = InstanceAuth::new(vec![
        ("one".into(), hash_instance_token(INSTANCE_TOKEN)),
        ("two".into(), hash_instance_token(OTHER_INSTANCE_TOKEN)),
    ]);
    let store = Store::open(":memory:").await.unwrap();
    let backoff = Backoff {
        attempts: 3,
        base: Duration::from_millis(1),
        max: Duration::from_millis(4000),
        budget: Duration::from_secs(15),
    };
    let relay = PlimailRelay::new(store, Arc::new(app), instances, ORIGIN.into(), limits, None)
        .with_backoff(backoff);
    let relay = Arc::new(relay);
    Harness { app: router(relay.clone()), relay, fcm, apns }
}

async fn harness() -> Harness {
    harness_with(Limits::default(), false).await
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

fn json_of(body: &Bytes) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

fn server() -> SigningKey {
    signing_key(21)
}

async fn register_with(h: &Harness, over: Value) -> (StatusCode, Value) {
    let mut body = json!({
        "platform": "fcm",
        "deviceToken": FCM_TOKEN,
        "applicationServerKey": public_key(&server()),
    });
    for (key, value) in over.as_object().unwrap() {
        body[key] = value.clone();
    }
    let request = Request::post("/register")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, body) = call(&h.app, request).await;
    (status, json_of(&body))
}

async fn register(h: &Harness) -> String {
    let (status, json) = register_with(h, json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["token"].as_str().unwrap().to_string()
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn auth(key: &SigningKey) -> String {
    authorization(key, ORIGIN, now() + 3600)
}

/// Comme `fakeCiphertext` : un en-tête aes128gcm bien formé, le reste quelconque.
fn ciphertext(len: usize) -> Vec<u8> {
    let mut body: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
    if len > 20 {
        body[16..20].copy_from_slice(&4096u32.to_be_bytes());
        body[20] = 65;
    }
    body
}

fn push_request(token: &str, over: &[(&str, &str)], body: Vec<u8>) -> Request<Body> {
    let mut headers: Vec<(String, String)> = vec![
        ("authorization".into(), auth(&server())),
        ("x-relay-token".into(), INSTANCE_TOKEN.into()),
        ("ttl".into(), "86400".into()),
        ("content-encoding".into(), "aes128gcm".into()),
    ];
    for (name, value) in over {
        headers.retain(|(known, _)| known != name);
        headers.push((name.to_string(), value.to_string()));
    }
    let mut request = Request::post(format!("/push/{token}"));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    request.body(Body::from(body)).unwrap()
}

async fn push(h: &Harness, token: &str, over: &[(&str, &str)]) -> (StatusCode, HeaderMap, Value) {
    push_body(h, token, over, ciphertext(300)).await
}

async fn push_body(
    h: &Harness,
    token: &str,
    over: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, HeaderMap, Value) {
    let (status, headers, body) = call(&h.app, push_request(token, over, body)).await;
    (status, headers, json_of(&body))
}

// --- POST /register ---------------------------------------------------------

#[tokio::test]
async fn l_adresse_est_sur_l_origine_et_reste_la_meme_a_la_reinscription() {
    let h = harness().await;
    let (status, first) = register_with(&h, json!({})).await;
    assert_eq!(status, StatusCode::CREATED);
    let token = first["token"].as_str().unwrap();
    assert_eq!(first["endpoint"], format!("{ORIGIN}/push/{token}"));
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    // Exactement {endpoint, token}, comme Plimail.
    assert_eq!(first.as_object().unwrap().len(), 2);
    assert_eq!(register_with(&h, json!({})).await.1["token"], token);
    // Une autre instance (une autre clé VAPID) : une autre adresse.
    let other = json!({ "applicationServerKey": public_key(&signing_key(22)) });
    assert_ne!(register_with(&h, other).await.1["token"], token);
}

#[tokio::test]
async fn les_inscriptions_invalides_sont_refusees_avec_le_motif_de_plimail() {
    let h = harness().await;
    let apns_token = "a".repeat(64);
    let cases = [
        (json!({ "platform": "wns" }), "platform must be apns or fcm"),
        (
            json!({ "platform": "apns", "deviceToken": apns_token }),
            "apns is not enabled on this relay",
        ),
        (json!({ "deviceToken": "x y" }), "invalid deviceToken"),
        (
            json!({ "applicationServerKey": "AAAA" }),
            "applicationServerKey must be an uncompressed P-256 key, base64url",
        ),
        (json!({ "sandbox": true }), "sandbox applies to apns only"),
    ];
    for (over, reason) in cases {
        let (status, json) = register_with(&h, over).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{reason}");
        assert_eq!(json, json!({ "error": reason }));
    }
    let request = Request::post("/register").body(Body::from("nope")).unwrap();
    let (status, _, body) = call(&h.app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json_of(&body), json!({ "error": "platform must be apns or fcm" }));
}

#[tokio::test]
async fn un_corps_d_inscription_trop_gros_repond_413() {
    let h = harness().await;
    let big = format!("{{\"platform\":\"fcm\",\"pad\":\"{}\"}}", "x".repeat(9000));
    let request = Request::post("/register").body(Body::from(big)).unwrap();
    let (status, _, body) = call(&h.app, request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_of(&body), json!({ "error": "body too large" }));
}

#[tokio::test]
async fn les_inscriptions_sont_limitees_par_adresse_de_client() {
    let limits = Limits { register_per_minute: 2, ..Limits::default() };
    let h = harness_with(limits, false).await;
    assert_eq!(register_with(&h, json!({})).await.0, StatusCode::CREATED);
    assert_eq!(register_with(&h, json!({})).await.0, StatusCode::CREATED);
    let (status, json) = register_with(&h, json!({})).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(json, json!({ "error": "rate limited" }));
}

#[tokio::test]
async fn une_inscription_apns_garde_son_bac_a_sable() {
    let h = harness_with(Limits::default(), true).await;
    let device = "cd".repeat(32);
    let over = json!({ "platform": "apns", "deviceToken": device, "sandbox": true });
    let (status, json) = register_with(&h, over).await;
    assert_eq!(status, StatusCode::CREATED);
    let token = json["token"].as_str().unwrap();
    assert_eq!(push(&h, token, &[]).await.0, StatusCode::CREATED);
    let apns = h.apns.as_ref().unwrap().sent();
    assert_eq!(apns.len(), 1);
    assert_eq!(apns[0].sandbox, Some(true));
    assert_eq!(apns[0].token, device);
    assert!(h.fcm.sent().is_empty());
}

// --- DELETE /register/:token ------------------------------------------------

#[tokio::test]
async fn la_desinscription_exige_le_jeton_de_l_appareil() {
    let h = harness().await;
    let token = register(&h).await;
    let delete = |device: &str| {
        Request::delete(format!("/register/{token}"))
            .body(Body::from(json!({ "deviceToken": device }).to_string()))
            .unwrap()
    };
    let (status, _, body) = call(&h.app, delete("another-device-token-123456")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_of(&body), json!({ "error": "not found" }));
    let (status, _, body) = call(&h.app, delete(FCM_TOKEN)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty());
    assert_eq!(push(&h, &token, &[]).await.0, StatusCode::NOT_FOUND);
}

// --- POST /push/:token ------------------------------------------------------

#[tokio::test]
async fn le_chiffre_part_intact_avec_ttl_urgence_et_sujet() {
    let h = harness().await;
    let token = register(&h).await;
    let body = ciphertext(500);
    let over = [("ttl", "60"), ("urgency", "high"), ("topic", "inbox")];
    let (status, headers, _) = push_body(&h, &token, &over, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(headers.get("content-type").is_none(), "201 without a body");
    let sent = h.fcm.sent();
    assert_eq!(
        sent,
        vec![Sent {
            token: FCM_TOKEN.into(),
            body,
            urgency: "high".into(),
            ttl: 60,
            topic: Some("inbox".into()),
            sandbox: Some(false),
        }]
    );
}

#[tokio::test]
async fn l_urgence_par_defaut_est_normale_et_le_ttl_est_borne() {
    let h = harness().await;
    let token = register(&h).await;
    assert_eq!(push(&h, &token, &[("ttl", "9999999999")]).await.0, StatusCode::CREATED);
    let sent = h.fcm.sent();
    assert_eq!(sent[0].urgency, "normal");
    assert_eq!(sent[0].ttl, 28 * 86_400);
}

#[tokio::test]
async fn une_adresse_inconnue_repond_404() {
    let h = harness().await;
    let (status, _, json) = push(&h, "nope", &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json, json!({ "error": "no such subscription" }));
}

#[tokio::test]
async fn sans_vapid_valide_401_et_pour_une_autre_cle_403_sans_rien_envoyer() {
    let h = harness().await;
    let token = register(&h).await;
    let (status, _, json) = push(&h, &token, &[("authorization", "")]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json, json!({ "error": "missing Authorization" }));
    let other_aud = authorization(&server(), "https://other", now() + 3600);
    let (status, _, json) = push(&h, &token, &[("authorization", other_aud.as_str())]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json, json!({ "error": "aud is not this relay" }));
    let intruder = auth(&signing_key(23));
    let (status, _, json) = push(&h, &token, &[("authorization", intruder.as_str())]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(json, json!({ "error": "key differs from the registered applicationServerKey" }));
    assert!(h.fcm.sent().is_empty());
}

#[tokio::test]
async fn les_en_tetes_invalides_sont_refuses() {
    let h = harness().await;
    let token = register(&h).await;
    let long_topic = "a".repeat(33);
    type Case<'a> = (&'a [(&'a str, &'a str)], StatusCode, &'a str);
    let cases: [Case; 6] = [
        (&[("ttl", "")], StatusCode::BAD_REQUEST, "TTL header required"),
        (&[("ttl", "-1")], StatusCode::BAD_REQUEST, "TTL header required"),
        (
            &[("content-encoding", "aesgcm")],
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Encoding must be aes128gcm",
        ),
        (&[("urgency", "urgent")], StatusCode::BAD_REQUEST, "invalid Urgency"),
        (&[("topic", long_topic.as_str())], StatusCode::BAD_REQUEST, "invalid Topic"),
        (&[("topic", "a b")], StatusCode::BAD_REQUEST, "invalid Topic"),
    ];
    for (over, expected, reason) in cases {
        let (status, _, json) = push(&h, &token, over).await;
        assert_eq!(status, expected, "{reason}");
        assert_eq!(json, json!({ "error": reason }));
    }
    assert!(h.fcm.sent().is_empty());
}

#[tokio::test]
async fn au_dela_de_3000_octets_413_et_un_corps_trop_court_400() {
    let h = harness().await;
    let token = register(&h).await;
    assert_eq!(push_body(&h, &token, &[], ciphertext(3000)).await.0, StatusCode::CREATED);
    let (status, _, json) = push_body(&h, &token, &[], ciphertext(3001)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json, json!({ "error": "payload larger than 3000 bytes" }));
    let (status, _, json) = push_body(&h, &token, &[], ciphertext(50)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json, json!({ "error": "body is not an aes128gcm message" }));
}

#[tokio::test]
async fn un_appareil_disparu_efface_l_inscription_et_repond_410() {
    let h = harness().await;
    let token = register(&h).await;
    h.fcm.answer(SendError::Gone);
    let (status, _, json) = push(&h, &token, &[]).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(json, json!({ "error": "subscription expired" }));
    assert!(h.relay.store().get(&token).await.unwrap().is_none());
    assert_eq!(push(&h, &token, &[]).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn une_panne_repond_502_apres_trois_essais_et_garde_l_inscription() {
    let h = harness().await;
    let token = register(&h).await;
    h.fcm.answer(SendError::unavailable());
    let (status, _, json) = push(&h, &token, &[]).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(json, json!({ "error": "push provider failed" }));
    assert_eq!(h.fcm.sent().len(), 3);
    assert!(h.relay.store().get(&token).await.unwrap().is_some());
}

#[tokio::test]
async fn un_5xx_est_reessaye_et_le_message_part_une_fois_le_service_revenu() {
    let h = harness().await;
    let token = register(&h).await;
    h.fcm.queue([Err(SendError::unavailable()), Err(SendError::unavailable())]);
    assert_eq!(push(&h, &token, &[]).await.0, StatusCode::CREATED);
    assert_eq!(h.fcm.sent().len(), 3);
}

#[tokio::test]
async fn un_refus_definitif_n_est_pas_reessaye() {
    let h = harness().await;
    let token = register(&h).await;
    h.fcm.answer(SendError::Rejected);
    assert_eq!(push(&h, &token, &[]).await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(h.fcm.sent().len(), 1);
}

#[tokio::test]
async fn un_retry_after_court_est_attendu_un_long_revient_en_429() {
    let h = harness().await;
    let token = register(&h).await;
    let throttled =
        |seconds| SendError::Unavailable { retry_after: Some(seconds), throttled: true };
    h.fcm.queue([Err(throttled(0))]);
    assert_eq!(push(&h, &token, &[]).await.0, StatusCode::CREATED);
    assert_eq!(h.fcm.sent().len(), 2);

    h.fcm.queue([Err(throttled(120))]);
    let (status, headers, json) = push(&h, &token, &[]).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers["retry-after"], "120");
    assert_eq!(json, json!({ "error": "push provider throttled" }));
    assert_eq!(h.fcm.sent().len(), 3, "two minutes are not waited for");
}

#[tokio::test]
async fn les_envois_sont_limites_par_adresse_par_appareil_et_par_instance() {
    let limits = Limits {
        register_per_minute: 10,
        push_per_instance_per_minute: 3,
        push_per_token_per_minute: 2,
        push_per_device_per_minute: 3,
    };
    let h = harness_with(limits, false).await;
    let a = register(&h).await;
    // Le même appareil par la clé VAPID d'une autre instance : une autre
    // adresse, le même budget d'appareil.
    let other = signing_key(24);
    let over = json!({ "applicationServerKey": public_key(&other) });
    let a2 = register_with(&h, over).await.1["token"].as_str().unwrap().to_string();
    let over = json!({ "deviceToken": format!("{FCM_TOKEN}-2") });
    let b = register_with(&h, over).await.1["token"].as_str().unwrap().to_string();
    assert_eq!(push(&h, &a, &[]).await.0, StatusCode::CREATED);
    assert_eq!(push(&h, &a, &[]).await.0, StatusCode::CREATED);
    let (status, headers, json) = push(&h, &a, &[]).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "the endpoint's 2 are spent");
    assert_eq!(headers["retry-after"], "60");
    assert_eq!(json, json!({ "error": "rate limited" }));
    let other_auth = auth(&other);
    let via_other =
        [("authorization", other_auth.as_str()), ("x-relay-token", OTHER_INSTANCE_TOKEN)];
    assert_eq!(push(&h, &a2, &via_other).await.0, StatusCode::CREATED);
    let status = push(&h, &a2, &via_other).await.0;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "the device's 3 are spent");
    assert_eq!(push(&h, &b, &[]).await.0, StatusCode::CREATED);
    let status = push(&h, &b, &[]).await.0;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "instance one's 3 are spent");
    assert_eq!(h.fcm.sent().len(), 4);
}

// --- Authentification des instances ----------------------------------------

#[tokio::test]
async fn sans_jeton_d_instance_connu_401_avant_meme_de_regarder_l_adresse() {
    let h = harness().await;
    let token = register(&h).await;
    for relay_token in ["", "short", "instance-zzz-token-0123456789abcdefghij"] {
        for target in [token.as_str(), "nope"] {
            let (status, _, json) = push(&h, target, &[("x-relay-token", relay_token)]).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{relay_token:?} {target}");
            assert_eq!(json, json!({ "error": "instance token required" }));
        }
    }
    let mut missing = push_request(&token, &[], ciphertext(300));
    missing.headers_mut().remove("x-relay-token");
    assert_eq!(call(&h.app, missing).await.0, StatusCode::UNAUTHORIZED);
    assert!(h.fcm.sent().is_empty());
    let other = [("x-relay-token", OTHER_INSTANCE_TOKEN)];
    assert_eq!(push(&h, &token, &other).await.0, StatusCode::CREATED);
}

#[tokio::test]
async fn un_corps_trop_gros_est_refuse_avant_le_jeton_d_instance() {
    let h = harness().await;
    let over = [("x-relay-token", "")];
    let (status, _, json) = push_body(&h, "nope", &over, ciphertext(5000)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json, json!({ "error": "payload larger than 3000 bytes" }));
}
