//! Connecting WhatsApp/Telegram: per-account Matrix users and the bridges' provisioning API, proxied.
mod common;

use axum::http::StatusCode;
use common::{Opts, call, call_raw, req};
use serde_json::{Value, json};
use sieve::model::Policy;
use sieve::networks::{Bridge, Networks};
use std::sync::{Arc, Mutex};

const SECRET: &str = "bridge-secret-0123456789";
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// What the fake homeserver saw: registered users, their passwords, and successful logins.
#[derive(Default)]
struct Matrix {
    registrations: Vec<String>,
    passwords: std::collections::HashMap<String, String>,
    logins: Vec<String>,
    /// Registration hangs this long (a stuck homeserver).
    register_delay_ms: u64,
    /// Every /sync answers 401 (a homeserver that keeps rejecting tokens).
    reject_sync: bool,
    /// Messages sent: (room, authorization, content).
    sent: Vec<(String, String, Value)>,
    /// Event contents by event id (GET /rooms/{room}/event/{id}).
    events: std::collections::HashMap<String, Value>,
    /// Media by "server/id": (content type, bytes); thumbnails under "thumb:server/id".
    media: std::collections::HashMap<String, (String, Vec<u8>)>,
    /// Authorization headers of media and event requests.
    media_auth: Vec<String>,
}

/// Requests a fake server received: (method, path-and-query, authorization, body).
type Log = Arc<Mutex<Vec<(String, String, String, Value)>>>;

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Homeserver: registers anyone with token "regtok", logs in with the registered password; /sync returns nothing, slowly.
async fn fake_homeserver(mx: Arc<Mutex<Matrix>>) -> String {
    use axum::routing::{get, post};
    let (mx2, mx3, mx4, mx5, mx6, mx7) = (mx.clone(), mx.clone(), mx.clone(), mx.clone(), mx.clone(), mx.clone());
    let auth_of = |h: &axum::http::HeaderMap| h.get("authorization").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
    let media = move |mx: Arc<Mutex<Matrix>>, key: String, h: axum::http::HeaderMap| async move {
        use axum::response::IntoResponse;
        let mut m = mx.lock().unwrap();
        m.media_auth.push(auth_of(&h));
        match m.media.get(&key) {
            Some((ct, b)) => ([(axum::http::header::CONTENT_TYPE, ct.clone())], b.clone()).into_response(),
            None => (StatusCode::NOT_FOUND, axum::Json(json!({"errcode": "M_NOT_FOUND"}))).into_response(),
        }
    };
    let app = axum::Router::new()
        .route(
            "/_matrix/client/v3/login",
            post(move |axum::Json(b): axum::Json<Value>| {
                let mx = mx2.clone();
                async move {
                    use axum::response::IntoResponse;
                    let user = b["identifier"]["user"].as_str().unwrap_or("").to_owned();
                    let mut m = mx.lock().unwrap();
                    if m.passwords.get(&user).map(String::as_str) == b["password"].as_str() {
                        m.logins.push(user.clone());
                        axum::Json(json!({"user_id": user, "access_token": "at2", "device_id": "SIEVE"})).into_response()
                    } else {
                        (StatusCode::FORBIDDEN, axum::Json(json!({"errcode": "M_FORBIDDEN", "error": "Invalid password"}))).into_response()
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/register",
            post(move |axum::Json(b): axum::Json<Value>| {
                let mx = mx.clone();
                async move {
                    use axum::response::IntoResponse;
                    let delay = mx.lock().unwrap().register_delay_ms;
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    if b["auth"]["token"] == "regtok" {
                        let user = format!("@{}:hs", b["username"].as_str().unwrap());
                        let mut m = mx.lock().unwrap();
                        m.registrations.push(user.clone());
                        m.passwords.insert(user.clone(), b["password"].as_str().unwrap().to_owned());
                        axum::Json(json!({"user_id": user, "access_token": "at", "device_id": "D"})).into_response()
                    } else {
                        (StatusCode::UNAUTHORIZED, axum::Json(json!({"session": "s", "flows": [{"stages": ["m.login.registration_token"]}]}))).into_response()
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/send/m.room.message/{txn}",
            axum::routing::put(
                move |axum::extract::Path((room, _txn)): axum::extract::Path<(String, String)>,
                      headers: axum::http::HeaderMap,
                      axum::Json(b): axum::Json<Value>| {
                    let mx = mx4.clone();
                    async move {
                        let auth = headers.get("authorization").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
                        mx.lock().unwrap().sent.push((room, auth, b));
                        axum::Json(json!({"event_id": "$sent"}))
                    }
                },
            ),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/event/{event}",
            get(move |axum::extract::Path((_room, event)): axum::extract::Path<(String, String)>, h: axum::http::HeaderMap| {
                let mx = mx5.clone();
                async move {
                    use axum::response::IntoResponse;
                    let mut m = mx.lock().unwrap();
                    m.media_auth.push(auth_of(&h));
                    match m.events.get(&event) {
                        Some(c) => axum::Json(json!({"type": "m.room.message", "event_id": event, "content": c})).into_response(),
                        None => (StatusCode::NOT_FOUND, axum::Json(json!({"errcode": "M_NOT_FOUND"}))).into_response(),
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v1/media/download/{server}/{id}",
            get(move |axum::extract::Path((server, id)): axum::extract::Path<(String, String)>, h: axum::http::HeaderMap| {
                media(mx6.clone(), format!("{server}/{id}"), h)
            }),
        )
        .route(
            "/_matrix/client/v1/media/thumbnail/{server}/{id}",
            get(move |axum::extract::Path((server, id)): axum::extract::Path<(String, String)>, h: axum::http::HeaderMap| {
                media(mx7.clone(), format!("thumb:{server}/{id}"), h)
            }),
        )
        .route(
            "/_matrix/client/v3/sync",
            get(move || {
                let mx = mx3.clone();
                async move {
                    use axum::response::IntoResponse;
                    if mx.lock().unwrap().reject_sync {
                        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"errcode": "M_UNKNOWN_TOKEN"}))).into_response();
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    axum::Json(json!({"next_batch": "n1", "rooms": {}})).into_response()
                }
            }),
        );
    serve(app).await
}

/// Bridge provisioning API: canned answers by path; logs every request.
async fn fake_bridge(log: Log) -> String {
    let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let log = log.clone();
        async move {
            let (parts, body) = req.into_parts();
            let bytes = axum::body::to_bytes(body, 1 << 16).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let auth = parts.headers.get("authorization").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
            let pq = parts.uri.path_and_query().unwrap().to_string();
            log.lock().unwrap().push((parts.method.to_string(), pq, auth, body.clone()));
            let path = parts.uri.path().strip_prefix("/_matrix/provision/v3").unwrap_or("").to_owned();
            let (status, v) = match (parts.method.as_str(), path.as_str()) {
                ("GET", "/logins") => (200, json!({"login_ids": ["4915"]})),
                ("GET", "/login/flows") => (200, json!({"flows": [{"id": "qr", "name": "QR code", "description": "Scan with WhatsApp"}]})),
                ("POST", "/login/start/qr") => (200, json!({"login_id": "proc1", "type": "display_and_wait", "step_id": "fi.mau.whatsapp.login.qr",
                    "instructions": "Scan", "display_and_wait": {"type": "qr", "data": "QRDATA"}})),
                ("POST", "/login/start/bad") => (400, json!({"errcode": "M_BAD_STATE", "error": "nope"})),
                ("POST", "/login/start/boom") => (500, json!({"errcode": "M_UNKNOWN", "error": "internal"})),
                ("POST", p) if p.ends_with("/display_and_wait") => (200, json!({"login_id": "proc1", "type": "complete",
                    "step_id": "fi.mau.whatsapp.login.complete", "complete": {"user_login_id": "4915"}})),
                ("POST", p) if p.ends_with("/user_input") => (200, json!({"echo": body})),
                ("POST", p) if p.starts_with("/login/cancel/") || p.starts_with("/logout/") || p.ends_with("/cancel") => (200, json!({})),
                _ => (404, json!({"errcode": "M_UNRECOGNIZED", "error": "Unrecognized endpoint"})),
            };
            (StatusCode::from_u16(status).unwrap(), axum::Json(v))
        }
    });
    serve(app).await
}

struct World {
    t: common::TestApp,
    log: Log,
    mx: Arc<Mutex<Matrix>>,
    hs: String,
}

impl World {
    fn registrations(&self) -> Vec<String> {
        self.mx.lock().unwrap().registrations.clone()
    }
}

fn hub(db: &sieve::store::Db, pipeline: &Arc<sieve::pipeline::Pipeline>, hs: &str) -> Arc<sieve::hub::Hub> {
    Arc::new(sieve::hub::Hub::new(
        db.clone(),
        pipeline.clone(),
        hs.into(),
        "regtok".into(),
        KEY.into(),
        sieve::connectors::matrix::default_prefixes(),
    ))
}

async fn world() -> World {
    let log: Log = Arc::default();
    let mx = Arc::new(Mutex::new(Matrix::default()));
    let hs = fake_homeserver(mx.clone()).await;
    let bridge = fake_bridge(log.clone()).await;
    let hs2 = hs.clone();
    let make: common::MakeNetworks = Box::new(move |db, pipeline| {
        Networks::new(Some(hub(db, pipeline, &hs2)), vec![Bridge { network: "whatsapp".into(), name: "WhatsApp".into(), url: bridge }], SECRET.into())
    });
    let t = common::app(Opts { networks: Some(make), ..Opts::default() });
    World { t, log, mx, hs }
}

fn query(pq: &str, key: &str) -> Option<String> {
    reqwest::Url::parse(&format!("http://x{pq}")).unwrap().query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

#[tokio::test]
async fn after_a_restart_the_matrix_user_signs_in_again_with_its_derived_password() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let mxid = w.t.db.get_account(u.id).unwrap().unwrap().matrix_user_id.unwrap();
    assert!(w.mx.lock().unwrap().logins.is_empty(), "registering already gave a token");

    // A restarted server: a new hub over the same database. No token was stored, so it signs in.
    let restarted = hub(&w.t.db, &w.t.pipeline, &w.hs);
    assert_eq!(restarted.start_all().unwrap(), 1);
    for _ in 0..50 {
        if !w.mx.lock().unwrap().logins.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(w.mx.lock().unwrap().logins, [mxid]);
    assert_eq!(w.registrations().len(), 1, "no second Matrix user");
}

/// One account's stuck Matrix registration must not hold up everyone else's /v1/networks.
#[tokio::test]
async fn a_stuck_registration_does_not_block_other_accounts() {
    let w = world().await;
    let a = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&a.token), None)).await;
    w.mx.lock().unwrap().register_delay_ms = 5_000;
    let b = common::user(&w.t, "b@x.io", Policy::Allow).await;
    let app = w.t.app.clone();
    let stuck = tokio::spawn(async move { call(&app, req("GET", "/v1/networks", Some(&b.token), None)).await });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let t0 = std::time::Instant::now();
    let (s, _) = call(&w.t.app, req("GET", "/v1/networks", Some(&a.token), None)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(t0.elapsed() < std::time::Duration::from_secs(1), "waited {:?} behind another account", t0.elapsed());
    stuck.abort();
}

/// A homeserver that rejects every token must not make sieve sign in again in a tight loop.
#[tokio::test]
async fn rejected_tokens_back_off() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    w.mx.lock().unwrap().reject_sync = true;
    let restarted = hub(&w.t.db, &w.t.pipeline, &w.hs);
    restarted.start_all().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let n = w.mx.lock().unwrap().logins.len();
    assert!((1..=3).contains(&n), "{n} sign-ins in 1.5 s");
}

/// Stores a message for `account` as the Matrix connector would (chat = the bridged room) and returns its id.
fn bridged_message(w: &World, account: i64, chat: &str) -> i64 {
    use sieve::model::Commit;
    let store = w.t.db.account(account);
    let m = sieve::model::IncomingMessage {
        network: "whatsapp".into(),
        external_id: format!("$ev-{chat}"),
        chat_id: chat.into(),
        chat_name: Some("Mom".into()),
        sender_id: "@whatsapp_1:hs".into(),
        sender_name: Some("Mom".into()),
        text: "Dinner at 7?".into(),
        sent_at: 1,
    };
    let shown = Commit::Message {
        verdict: sieve::model::Verdict::Shown,
        policy: Policy::Allow,
        ai_status: sieve::model::AiStatus::None,
        ai_reason: None, urgency: None };
    store.commit(&m, shown).unwrap();
    store.list_messages(sieve::model::Verdict::Shown, None, 1).unwrap()[0].id
}

#[tokio::test]
async fn a_reply_goes_into_the_chats_room_as_the_account() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs");

    let (s, v) = call(&w.t.app, req("POST", &format!("/v1/messages/{id}/reply"), Some(&u.token), Some(json!({"text": " On my way "})))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let sent = w.mx.lock().unwrap().sent.clone();
    assert_eq!(sent, [("!mom:hs".to_owned(), "Bearer at".to_owned(), json!({"msgtype": "m.text", "body": "On my way"}))]);
    assert_eq!((v["verdict"].as_str(), v["text"].as_str(), v["chat_id"].as_str()), (Some("sent"), Some("On my way"), Some("!mom:hs")));
    assert_eq!(v["external_id"], "$sent", "the Matrix event id");
    // The reply is part of the conversation, newest.
    let (_, convs) = call(&w.t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    assert_eq!(convs[0]["last"]["text"], "On my way");
}

#[tokio::test]
async fn a_reply_works_in_a_room_whose_id_has_no_server_part() {
    // Room version 12 (Tuwunel's default) ids are "!" and a hash, without ":server".
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let room = "!Vh3Xq0mTn7c2LwYbS1fKpRz8uE4dGa6jHiNoQ5yWv9A";
    let id = bridged_message(&w, u.id, room);
    let (s, v) = call(&w.t.app, req("POST", &format!("/v1/messages/{id}/reply"), Some(&u.token), Some(json!({"text": "ok"})))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.mx.lock().unwrap().sent[0].0, room);
}

#[tokio::test]
async fn a_photo_in_a_chat_is_fetched_from_the_homeserver_full_size_or_small() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs"); // event "$ev-!mom:hs"
    {
        let mut m = w.mx.lock().unwrap();
        m.events.insert("$ev-!mom:hs".into(), json!({"msgtype": "m.image", "body": "beach.jpg", "url": "mxc://hs/pic1",
            "info": {"mimetype": "image/jpeg", "w": 1200, "h": 800}}));
        m.media.insert("hs/pic1".into(), ("image/jpeg".into(), b"FULL-JPEG".to_vec()));
        m.media.insert("thumb:hs/pic1".into(), ("image/jpeg".into(), b"SMALL".to_vec()));
    }
    let (s, ct, body) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media"), Some(&u.token), None)).await;
    assert_eq!((s, ct.as_str(), body.as_slice()), (StatusCode::OK, "image/jpeg", b"FULL-JPEG".as_slice()));
    let (s, _, body) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media?thumb=1"), Some(&u.token), None)).await;
    assert_eq!((s, body.as_slice()), (StatusCode::OK, b"SMALL".as_slice()));
    assert!(w.mx.lock().unwrap().media_auth.iter().all(|a| a == "Bearer at"), "as the account's own Matrix user");
}

#[tokio::test]
async fn a_video_shows_its_preview_picture_and_plays_in_full() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs");
    {
        let mut m = w.mx.lock().unwrap();
        m.events.insert("$ev-!mom:hs".into(), json!({"msgtype": "m.video", "body": "clip.mp4", "url": "mxc://hs/vid",
            "info": {"mimetype": "video/mp4", "thumbnail_url": "mxc://hs/vidthumb"}}));
        m.media.insert("hs/vid".into(), ("video/mp4".into(), b"MP4".to_vec()));
        m.media.insert("hs/vidthumb".into(), ("image/jpeg".into(), b"FRAME".to_vec()));
    }
    let (_, ct, body) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media?thumb=1"), Some(&u.token), None)).await;
    assert_eq!((ct.as_str(), body.as_slice()), ("image/jpeg", b"FRAME".as_slice()));
    let (_, ct, body) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media"), Some(&u.token), None)).await;
    assert_eq!((ct.as_str(), body.as_slice()), ("video/mp4", b"MP4".as_slice()));
}

#[tokio::test]
async fn files_the_homeserver_stored_without_a_type_get_the_type_the_message_names() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs");
    {
        let mut m = w.mx.lock().unwrap();
        m.events.insert("$ev-!mom:hs".into(), json!({"msgtype": "m.video", "body": "clip.mp4", "url": "mxc://hs/vid",
            "info": {"mimetype": "video/mp4", "thumbnail_url": "mxc://hs/vidthumb", "thumbnail_info": {"mimetype": "image/jpeg"}}}));
        m.media.insert("hs/vid".into(), ("application/octet-stream".into(), b"MP4".to_vec()));
        m.media.insert("hs/vidthumb".into(), ("application/octet-stream".into(), b"FRAME".to_vec()));
    }
    let (_, ct, _) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media"), Some(&u.token), None)).await;
    assert_eq!(ct, "video/mp4");
    let (_, ct, _) = call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media?thumb=1"), Some(&u.token), None)).await;
    assert_eq!(ct, "image/jpeg");
}

#[tokio::test]
async fn only_your_own_messages_with_an_attachment_have_media() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    let other = common::user(&w.t, "b@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs");
    let text_only = bridged_message(&w, u.id, "!dad:hs");
    let forwarded = bridged_message(&w, u.id, "family-group");
    {
        let mut m = w.mx.lock().unwrap();
        m.events.insert("$ev-!mom:hs".into(), json!({"msgtype": "m.image", "body": "a.jpg", "url": "mxc://hs/pic1"}));
        m.events.insert("$ev-!dad:hs".into(), json!({"msgtype": "m.text", "body": "hi"}));
        m.media.insert("hs/pic1".into(), ("image/jpeg".into(), b"X".to_vec()));
    }
    let get = |id: i64, token: &str| req("GET", &format!("/v1/messages/{id}/media"), Some(token), None);
    assert_eq!(call_raw(&w.t.app, get(id, &other.token)).await.0, StatusCode::NOT_FOUND, "someone else's message");
    assert_eq!(call_raw(&w.t.app, get(text_only, &u.token)).await.0, StatusCode::NOT_FOUND, "no attachment");
    assert_eq!(call_raw(&w.t.app, get(forwarded, &u.token)).await.0, StatusCode::NOT_FOUND, "not from a bridge");
    assert_eq!(call_raw(&w.t.app, get(999, &u.token)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call_raw(&w.t.app, req("GET", &format!("/v1/messages/{id}/media"), None, None)).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn replies_that_cannot_be_sent_are_refused() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    let other = common::user(&w.t, "b@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    let id = bridged_message(&w, u.id, "!mom:hs");
    let forwarded = bridged_message(&w, u.id, "family-group");
    let reply = |id: i64, token: &str, text: &str| {
        req("POST", &format!("/v1/messages/{id}/reply"), Some(token), Some(json!({"text": text})))
    };
    assert_eq!(call(&w.t.app, reply(id, &u.token, "  ")).await.0, StatusCode::BAD_REQUEST, "empty");
    assert_eq!(call(&w.t.app, reply(id, &u.token, &"x".repeat(4001))).await.0, StatusCode::BAD_REQUEST, "too long");
    assert_eq!(call(&w.t.app, reply(forwarded, &u.token, "hi")).await.0, StatusCode::BAD_REQUEST, "not from a bridge");
    assert_eq!(call(&w.t.app, reply(id, &other.token, "hi")).await.0, StatusCode::NOT_FOUND, "someone else's message");
    assert_eq!(call(&w.t.app, reply(999, &u.token, "hi")).await.0, StatusCode::NOT_FOUND);
    assert!(w.mx.lock().unwrap().sent.is_empty());
}

#[tokio::test]
async fn networks_list_creates_matrix_user_and_shows_logins() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    let (s, v) = call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v, json!([{"network": "whatsapp", "name": "WhatsApp", "available": true, "logins": ["4915"]}]));

    let account = w.t.db.get_account(u.id).unwrap().unwrap();
    let mxid = account.matrix_user_id.clone().expect("matrix user created on first use");
    assert!(account.matrix_created_at.is_some());
    let (method, pq, auth, _) = w.log.lock().unwrap()[0].clone();
    assert_eq!((method.as_str(), auth.as_str()), ("GET", "Bearer bridge-secret-0123456789"));
    assert!(pq.starts_with("/_matrix/provision/v3/logins?"), "{pq}");
    assert_eq!(query(&pq, "user_id"), Some(mxid.clone()), "bridge acts for this account's Matrix user");

    // Asking again reuses the same Matrix user.
    call(&w.t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    assert_eq!(w.registrations().len(), 1);

    // Another account gets its own Matrix user, and the bridge is called for that user.
    let b = common::user(&w.t, "b@x.io", Policy::Allow).await;
    call(&w.t.app, req("GET", "/v1/networks", Some(&b.token), None)).await;
    let regs = w.registrations();
    assert_eq!(regs.len(), 2);
    assert_ne!(regs[0], regs[1]);
    let last = w.log.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(query(&last, "user_id"), Some(regs[1].clone()));
}

#[tokio::test]
async fn login_steps_are_proxied() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    let app = &w.t.app;
    let tok = Some(u.token.as_str());

    let (s, v) = call(app, req("GET", "/v1/networks/whatsapp/flows", tok, None)).await;
    assert_eq!((s, v["flows"][0]["id"].as_str()), (StatusCode::OK, Some("qr")));

    let (s, step) = call(app, req("POST", "/v1/networks/whatsapp/login/start/qr", tok, None)).await;
    assert_eq!(s, StatusCode::OK, "{step}");
    assert_eq!((step["type"].as_str(), step["display_and_wait"]["data"].as_str()), (Some("display_and_wait"), Some("QRDATA")));

    assert_eq!(w.t.db.account(u.id).connected_since("whatsapp").unwrap(), None);
    let before = sieve::model::now_ms();
    let (_, done) = call(app, req("POST", "/v1/networks/whatsapp/login/proc1/fi.mau.whatsapp.login.qr/display_and_wait", tok, None)).await;
    assert_eq!(done["complete"]["user_login_id"], "4915");
    let since = w.t.db.account(u.id).connected_since("whatsapp").unwrap().expect("connect time recorded");
    assert!(since >= before, "history from before this moment isn't imported");

    let input = json!({"fi.mau.telegram.login.phone_number": "+4915"});
    let (_, echo) = call(app, req("POST", "/v1/networks/whatsapp/login/proc1/fi.mau.telegram.login.phone_number/user_input", tok, Some(input.clone()))).await;
    assert_eq!(echo["echo"], input, "fields reach the bridge unchanged");

    assert_eq!(call(app, req("POST", "/v1/networks/whatsapp/login/proc1/cancel", tok, None)).await.0, StatusCode::OK);
    assert_eq!(call(app, req("DELETE", "/v1/networks/whatsapp/logins/4915", tok, None)).await.0, StatusCode::NO_CONTENT);

    let paths: Vec<(String, String)> = w.log.lock().unwrap().iter().map(|(m, pq, _, _)| (m.clone(), pq.split('?').next().unwrap().to_owned())).collect();
    let expect = [
        ("GET", "/_matrix/provision/v3/login/flows"),
        ("POST", "/_matrix/provision/v3/login/start/qr"),
        ("POST", "/_matrix/provision/v3/login/step/proc1/fi.mau.whatsapp.login.qr/display_and_wait"),
        ("POST", "/_matrix/provision/v3/login/step/proc1/fi.mau.telegram.login.phone_number/user_input"),
        ("POST", "/_matrix/provision/v3/login/cancel/proc1"),
        ("POST", "/_matrix/provision/v3/logout/4915"),
    ];
    for (m, p) in expect {
        assert!(paths.contains(&(m.to_owned(), p.to_owned())), "missing {m} {p} in {paths:?}");
    }
}

#[tokio::test]
async fn proxy_refuses_what_it_should() {
    let w = world().await;
    let u = common::user(&w.t, "a@x.io", Policy::Allow).await;
    let app = &w.t.app;
    let tok = Some(u.token.as_str());
    assert_eq!(call(app, req("GET", "/v1/networks", None, None)).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(app, req("GET", "/v1/networks/signal/flows", tok, None)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(app, req("POST", "/v1/networks/whatsapp/login/proc1/step/webauthn", tok, None)).await.0, StatusCode::BAD_REQUEST);

    let (s, v) = call(app, req("POST", "/v1/networks/whatsapp/login/start/bad", tok, None)).await;
    assert_eq!((s, v["error"].as_str()), (StatusCode::BAD_REQUEST, Some("nope")), "bridge errors are relayed");
    let (s, _) = call(app, req("POST", "/v1/networks/whatsapp/login/start/boom", tok, None)).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);

    // Path segments are re-encoded: a crafted process id can't reach other bridge endpoints.
    w.log.lock().unwrap().clear();
    call(app, req("POST", "/v1/networks/whatsapp/login/a%2F..%2F..%2Flogout%2Fall/s/user_input", tok, Some(json!({})))).await;
    let pq = w.log.lock().unwrap()[0].1.clone();
    assert!(pq.starts_with("/_matrix/provision/v3/login/step/a%2F..%2F..%2Flogout%2Fall/s/user_input?"), "{pq}");
}

#[tokio::test]
async fn without_bridges_there_is_nothing_to_connect() {
    let t = common::app(Opts::default());
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    let (s, v) = call(&t.app, req("GET", "/v1/networks", Some(&u.token), None)).await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    assert_eq!(call(&t.app, req("GET", "/v1/networks/whatsapp/flows", Some(&u.token), None)).await.0, StatusCode::NOT_FOUND);
}
