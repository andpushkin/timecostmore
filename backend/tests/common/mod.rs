//! Shared helpers for HTTP-level tests.
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sieve::api::{AppState, router};
use sieve::auth::{AuthService, GoogleAuth};
use sieve::classifier::{Decision, Fixed};
use sieve::model::{Policy, Settings};
use sieve::networks::Networks;
use sieve::pipeline::Pipeline;
use sieve::store::Db;
use std::sync::Arc;
use tower::ServiceExt;

pub type MakeNetworks = Box<dyn FnOnce(&Db, &Arc<Pipeline>) -> Networks>;

pub struct Opts {
    pub registration: bool,
    /// (client_id, token_url) of a fake Google.
    pub google: Option<(String, String)>,
    pub networks: Option<MakeNetworks>,
    /// Firebase settings for the Android app (push on).
    pub push: Option<sieve::push::AndroidApp>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { registration: true, google: None, networks: None, push: None }
    }
}

pub struct TestApp {
    pub app: axum::Router,
    pub db: Db,
    pub pipeline: Arc<Pipeline>,
}

pub const PUBLIC_URL: &str = "https://sieve.test";

pub fn app(opts: Opts) -> TestApp {
    let db = Db::open_memory().unwrap();
    let ai = Arc::new(Fixed::new(Ok(Decision { show: false, reason: "promo".into(), ..Default::default() })));
    let pipeline = Arc::new(Pipeline::new(ai));
    let google = opts.google.map(|(id, token_url)| {
        GoogleAuth::new(id, "google-secret".into(), "https://accounts.google.test/auth".into(), token_url, PUBLIC_URL)
    });
    let auth = Arc::new(AuthService::new(opts.registration, Some(PUBLIC_URL.into()), google));
    let networks = match opts.networks {
        Some(make) => make(&db, &pipeline),
        None => Networks::disabled(),
    };
    let state = AppState { db: db.clone(), pipeline: pipeline.clone(), auth, networks: Arc::new(networks), push: opts.push.map(Arc::new) };
    TestApp { app: router(state), db, pipeline }
}

pub fn req(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    match body {
        Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

pub async fn call(app: &axum::Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap_or(Value::Null) };
    (status, v)
}

/// Like [call], for answers that aren't JSON: status, content type and the bytes.
pub async fn call_raw(app: &axum::Router, r: Request<Body>) -> (StatusCode, String, Vec<u8>) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let ct = resp.headers().get(header::CONTENT_TYPE).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
    (status, ct, resp.into_body().collect().await.unwrap().to_bytes().to_vec())
}

/// Registers `email` and returns its session token.
pub async fn register(app: &axum::Router, email: &str) -> String {
    let (s, v) = call(app, req("POST", "/v1/auth/register", None, Some(json!({"email": email, "password": "password-123", "name": "Test"})))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v["token"].as_str().unwrap().to_owned()
}

/// An account with a session, a forwarder token and the given default policy.
pub struct User {
    pub id: i64,
    pub token: String,
    pub ingest: String,
}

pub async fn user(t: &TestApp, email: &str, default: Policy) -> User {
    let token = register(&t.app, email).await;
    let (_, me) = call(&t.app, req("GET", "/v1/me", Some(&token), None)).await;
    let (s, v) = call(&t.app, req("POST", "/v1/ingest-token", Some(&token), None)).await;
    assert_eq!(s, StatusCode::OK);
    let id = me["id"].as_i64().unwrap();
    t.db.account(id).put_settings(&Settings { default_policy: default, ..Settings::default() }).unwrap();
    User { id, token, ingest: v["token"].as_str().unwrap().to_owned() }
}

pub fn incoming(ext: &str, sender: &str, text: &str) -> Value {
    json!({"network": "whatsapp", "external_id": ext, "chat_id": "chat1", "sender_id": sender,
           "sender_name": "Alice", "text": text, "sent_at": 1_700_000_000_000i64})
}
