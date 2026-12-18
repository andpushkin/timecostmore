use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sieve::api::{AppState, router};
use sieve::classifier::{Decision, Fixed};
use sieve::model::{Policy, Settings};
use sieve::pipeline::Pipeline;
use sieve::store::Store;
use std::sync::Arc;
use tower::ServiceExt;

const API: &str = "api-secret";
const INGEST: &str = "ingest-secret";

fn app_with(default: Policy) -> (axum::Router, Store, Arc<Pipeline>) {
    let store = Store::open_memory().unwrap();
    store.put_settings(&Settings { default_policy: default, ai_instructions: String::new() }).unwrap();
    let ai = Arc::new(Fixed::new(Ok(Decision { show: false, reason: "promo".into() })));
    let pipeline = Arc::new(Pipeline::new(store.clone(), ai));
    let state = AppState { store: store.clone(), pipeline: pipeline.clone(), api_token: API.into(), ingest_token: INGEST.into() };
    (router(state), store, pipeline)
}

fn req(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    match body {
        Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

async fn call(app: &axum::Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap_or(Value::Null) };
    (status, v)
}

fn incoming(ext: &str, sender: &str, text: &str) -> Value {
    json!({"network": "whatsapp", "external_id": ext, "chat_id": "chat1", "sender_id": sender,
           "sender_name": "Alice", "text": text, "sent_at": 1_700_000_000_000i64})
}

#[tokio::test]
async fn health_no_auth() {
    let (app, ..) = app_with(Policy::Allow);
    assert_eq!(call(&app, req("GET", "/healthz", None, None)).await.0, StatusCode::OK);
}

#[tokio::test]
async fn auth_required() {
    let (app, ..) = app_with(Policy::Allow);
    for uri in ["/v1/messages", "/v1/senders", "/v1/rules", "/v1/settings", "/v1/stream"] {
        assert_eq!(call(&app, req("GET", uri, None, None)).await.0, StatusCode::UNAUTHORIZED, "{uri} no token");
        assert_eq!(call(&app, req("GET", uri, Some(INGEST), None)).await.0, StatusCode::UNAUTHORIZED, "{uri} ingest token");
        assert_eq!(call(&app, req("GET", uri, Some("wrong"), None)).await.0, StatusCode::UNAUTHORIZED, "{uri} wrong token");
    }
    let body = Some(incoming("e1", "a", "hi"));
    assert_eq!(call(&app, req("POST", "/v1/ingest", Some(API), body.clone())).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, req("POST", "/v1/ingest", None, body)).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ingest_then_list() {
    let (app, ..) = app_with(Policy::Allow);
    let (s, v) = call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming("e1", "a", "hello")))).await;
    assert_eq!((s, v["outcome"].as_str()), (StatusCode::ACCEPTED, Some("stored")));
    let (_, v) = call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming("e1", "a", "hello")))).await;
    assert_eq!(v["outcome"], "duplicate");

    let (s, v) = call(&app, req("GET", "/v1/messages", Some(API), None)).await;
    assert_eq!(s, StatusCode::OK);
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["text"], "hello");
    assert_eq!(list[0]["verdict"], "shown");
    assert_eq!(list[0]["network"], "whatsapp");
}

#[tokio::test]
async fn hidden_view_and_paging() {
    let (app, ..) = app_with(Policy::Ai); // Fixed classifier hides everything
    for i in 1..=3 {
        call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming(&format!("e{i}"), "shop", "SALE")))).await;
    }
    let (_, v) = call(&app, req("GET", "/v1/messages", Some(API), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 0, "inbox empty");
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden&limit=2", Some(API), None)).await;
    let page = v.as_array().unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0]["ai_reason"], "promo");
    let last = page[1]["id"].as_i64().unwrap();
    let (_, v) = call(&app, req("GET", &format!("/v1/messages?view=hidden&before={last}"), Some(API), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    let (s, _) = call(&app, req("GET", "/v1/messages?view=bogus", Some(API), None)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn rules_crud() {
    let (app, ..) = app_with(Policy::Allow);
    let rule = json!({"scope": "sender", "network": "whatsapp", "key": "spammer", "policy": "block", "label": "spam guy"});
    assert_eq!(call(&app, req("PUT", "/v1/rules", Some(API), Some(rule))).await.0, StatusCode::NO_CONTENT);
    let (_, v) = call(&app, req("GET", "/v1/rules", Some(API), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["policy"], "block");

    // rule takes effect
    let (_, v) = call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming("e9", "spammer", "buy")))).await;
    assert_eq!(v["outcome"], "blocked");

    let key = json!({"scope": "sender", "network": "whatsapp", "key": "spammer"});
    assert_eq!(call(&app, req("DELETE", "/v1/rules", Some(API), Some(key.clone()))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("DELETE", "/v1/rules", Some(API), Some(key))).await.0, StatusCode::NOT_FOUND);

    let bad = json!({"scope": "sender", "network": "whatsapp", "key": "x", "policy": "maybe"});
    assert!(call(&app, req("PUT", "/v1/rules", Some(API), Some(bad))).await.0.is_client_error());
}

#[tokio::test]
async fn settings_roundtrip() {
    let (app, ..) = app_with(Policy::Ai);
    let (_, v) = call(&app, req("GET", "/v1/settings", Some(API), None)).await;
    assert_eq!(v["default_policy"], "ai");
    let new = json!({"default_policy": "allow", "ai_instructions": "only work stuff"});
    assert_eq!(call(&app, req("PUT", "/v1/settings", Some(API), Some(new.clone()))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("GET", "/v1/settings", Some(API), None)).await.1, new);
}

#[tokio::test]
async fn senders_listed_after_ingest() {
    let (app, ..) = app_with(Policy::Block);
    call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming("e1", "bob", "x")))).await;
    let (_, v) = call(&app, req("GET", "/v1/senders", Some(API), None)).await;
    assert_eq!(v[0]["sender_id"], "bob");
    assert_eq!(v[0]["blocked_count"], 1);
    assert_eq!(v[0]["display_name"], "Alice");
}

#[tokio::test]
async fn stream_delivers_shown_messages() {
    let (app, _, pipeline) = app_with(Policy::Allow);
    let resp = app.clone().oneshot(req("GET", "/v1/stream", Some(API), None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
    let mut body = resp.into_body();

    let m: sieve::model::IncomingMessage = serde_json::from_value(incoming("e1", "a", "live!")).unwrap();
    pipeline.process(m).await.unwrap();

    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.starts_with("event: message\n"), "{text}");
    assert!(text.contains("\"text\":\"live!\""), "{text}");
}

#[tokio::test]
async fn show_moves_hidden_message_to_inbox_and_pushes_it() {
    let (app, _, pipeline) = app_with(Policy::Ai); // Fixed classifier hides everything
    call(&app, req("POST", "/v1/ingest", Some(INGEST), Some(incoming("e1", "shop", "SALE")))).await;
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden", Some(API), None)).await;
    let id = v[0]["id"].as_i64().unwrap();
    let mut rx = pipeline.subscribe();

    let (s, v) = call(&app, req("POST", &format!("/v1/messages/{id}/show"), Some(API), None)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["verdict"], "shown");
    assert_eq!(rx.try_recv().unwrap().id, id, "pushed to live clients");
    let (_, v) = call(&app, req("GET", "/v1/messages", Some(API), None)).await;
    assert_eq!(v[0]["id"], id);
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden", Some(API), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 0);

    assert_eq!(call(&app, req("POST", "/v1/messages/999/show", Some(API), None)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&app, req("POST", &format!("/v1/messages/{id}/show"), None, None)).await.0, StatusCode::UNAUTHORIZED);
}
