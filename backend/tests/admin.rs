//! The super account: an admin (password sign-in only) lists every account and opens any of them read-only.
mod common;

use axum::http::StatusCode;
use common::{call, incoming, req};
use serde_json::json;
use sieve::model::Policy;

async fn admin(t: &common::TestApp, email: &str) -> common::User {
    let a = common::user(t, email, Policy::Allow).await;
    t.db.set_admin(a.id, true).unwrap();
    a
}

#[tokio::test]
async fn an_admin_lists_every_account_and_reads_one() {
    let t = common::app(common::Opts::default());
    let boss = admin(&t, "boss@x.io").await;
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "mom", "hello from u")))).await;

    let (s, v) = call(&t.app, req("GET", "/v1/admin/accounts", Some(&boss.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let list = v.as_array().unwrap();
    let emails: Vec<&str> = list.iter().map(|a| a["email"].as_str().unwrap()).collect();
    assert_eq!(emails, ["boss@x.io", "u@x.io"]);
    assert_eq!((list[0]["admin"].as_bool(), list[1]["admin"].as_bool()), (Some(true), Some(false)));
    assert!(list.iter().all(|a| a.get("password_hash").is_none()), "no secrets in the list: {v}");

    let (s, v) = call(&t.app, req("POST", &format!("/v1/admin/accounts/{}/view", u.id), Some(&boss.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["account"]["email"].as_str(), v["account"]["read_only"].as_bool()), (Some("u@x.io"), Some(true)));
    let view = v["token"].as_str().unwrap().to_owned();
    assert_ne!(view, u.token);

    let (s, v) = call(&t.app, req("GET", "/v1/messages", Some(&view), None)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v[0]["text"], "hello from u", "the admin reads u's messages");
    let (_, me) = call(&t.app, req("GET", "/v1/me", Some(&view), None)).await;
    assert_eq!((me["email"].as_str(), me["read_only"].as_bool()), (Some("u@x.io"), Some(true)));
    for uri in ["/v1/senders", "/v1/chats", "/v1/rules", "/v1/prompts", "/v1/settings", "/v1/networks"] {
        assert_eq!(call(&t.app, req("GET", uri, Some(&view), None)).await.0, StatusCode::OK, "{uri}");
    }
    let (_, own) = call(&t.app, req("GET", "/v1/me", Some(&u.token), None)).await;
    assert_eq!(own["read_only"].as_bool(), Some(false), "u's own session is unchanged");
    let (_, bm) = call(&t.app, req("GET", "/v1/me", Some(&boss.token), None)).await;
    assert_eq!(bm["admin"].as_bool(), Some(true));
}

#[tokio::test]
async fn viewing_another_account_changes_nothing() {
    let t = common::app(common::Opts::default());
    let boss = admin(&t, "boss@x.io").await;
    let u = common::user(&t, "u@x.io", Policy::Ai).await;
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "shop", "SALE")))).await;
    let (_, v) = call(&t.app, req("POST", &format!("/v1/admin/accounts/{}/view", u.id), Some(&boss.token), None)).await;
    let view = v["token"].as_str().unwrap().to_owned();
    let (_, hidden) = call(&t.app, req("GET", "/v1/messages?view=hidden", Some(&view), None)).await;
    let id = hidden[0]["id"].as_i64().unwrap();

    let writes = [
        ("PUT", "/v1/settings".to_owned(), Some(json!({"default_policy": "block", "ai_instructions": ""}))),
        ("PUT", "/v1/rules".to_owned(), Some(json!({"network": "whatsapp", "kind": "sender", "value": "shop", "policy": "allow"}))),
        ("DELETE", "/v1/rules?network=whatsapp&kind=sender&value=shop".to_owned(), None),
        ("PUT", "/v1/prompts".to_owned(), Some(json!({"scope": "sender", "network": "whatsapp", "key": "shop", "instructions": "x"}))),
        ("POST", format!("/v1/messages/{id}/show"), None),
        ("POST", format!("/v1/messages/{id}/reply"), Some(json!({"text": "sent as them"}))),
        ("POST", "/v1/conversations/read".to_owned(), Some(json!({"network": "whatsapp", "chat_id": "c", "last_id": 1}))),
        ("PUT", "/v1/chat-settings".to_owned(), Some(json!({"network": "whatsapp", "chat_id": "c", "digest_hours": 1, "notify": "all"}))),
        ("POST", "/v1/push-tokens".to_owned(), Some(json!({"token": "viewer-phone", "platform": "android"}))),
        ("POST", "/v1/ingest-token".to_owned(), None),
        ("POST", "/v1/networks/whatsapp/login/start/qr".to_owned(), None),
        ("DELETE", "/v1/networks/whatsapp/logins/777".to_owned(), None),
        ("POST", "/v1/admin/accounts/1/view".to_owned(), None),
    ];
    for (m, uri, body) in writes {
        let (s, v) = call(&t.app, req(m, &uri, Some(&view), body)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m} {uri}: {v}");
    }
    let (_, settings) = call(&t.app, req("GET", "/v1/settings", Some(&u.token), None)).await;
    assert_eq!(settings["default_policy"], "ai", "nothing changed");
    let (_, still) = call(&t.app, req("GET", "/v1/messages?view=hidden", Some(&u.token), None)).await;
    assert_eq!(still.as_array().unwrap().len(), 1, "the message is still hidden");

    assert_eq!(call(&t.app, req("POST", "/v1/auth/logout", Some(&view), None)).await.0, StatusCode::NO_CONTENT, "closing the view is allowed");
    assert_eq!(call(&t.app, req("GET", "/v1/messages", Some(&view), None)).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&t.app, req("GET", "/v1/messages", Some(&u.token), None)).await.0, StatusCode::OK, "u stays signed in");
}

#[tokio::test]
async fn only_an_admin_session_may_list_or_open_accounts() {
    let t = common::app(common::Opts::default());
    let boss = admin(&t, "boss@x.io").await;
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let view_of = format!("/v1/admin/accounts/{}/view", boss.id);
    for (token, why) in [(Some(u.token.as_str()), "a normal account"), (None, "no session")] {
        let want = if token.is_some() { StatusCode::FORBIDDEN } else { StatusCode::UNAUTHORIZED };
        assert_eq!(call(&t.app, req("GET", "/v1/admin/accounts", token, None)).await.0, want, "{why}");
        assert_eq!(call(&t.app, req("POST", &view_of, token, None)).await.0, want, "{why}");
    }
    // A view of another admin is still read-only and has no admin powers of its own.
    let other = admin(&t, "other@x.io").await;
    let (_, v) = call(&t.app, req("POST", &format!("/v1/admin/accounts/{}/view", other.id), Some(&boss.token), None)).await;
    let view = v["token"].as_str().unwrap();
    assert_eq!(call(&t.app, req("GET", "/v1/admin/accounts", Some(view), None)).await.0, StatusCode::FORBIDDEN);

    let (s, _) = call(&t.app, req("POST", "/v1/admin/accounts/999/view", Some(&boss.token), None)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // Removing admin takes effect at once, also for sessions already open.
    t.db.set_admin(boss.id, false).unwrap();
    assert_eq!(call(&t.app, req("GET", "/v1/admin/accounts", Some(&boss.token), None)).await.0, StatusCode::FORBIDDEN);
}
