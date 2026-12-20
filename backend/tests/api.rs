mod common;

use axum::http::{StatusCode, header};
use common::{call, incoming, req};
use http_body_util::BodyExt;
use serde_json::json;
use sieve::model::Policy;
use tower::ServiceExt;

#[tokio::test]
async fn health_no_auth() {
    let app = common::app(common::Opts::default()).app;
    assert_eq!(call(&app, req("GET", "/healthz", None, None)).await.0, StatusCode::OK);
}

#[tokio::test]
async fn auth_required() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let app = t.app.clone();
    for uri in ["/v1/messages", "/v1/senders", "/v1/rules", "/v1/settings", "/v1/stream"] {
        assert_eq!(call(&app, req("GET", uri, None, None)).await.0, StatusCode::UNAUTHORIZED, "{uri} no token");
        assert_eq!(call(&app, req("GET", uri, Some(&u.ingest), None)).await.0, StatusCode::UNAUTHORIZED, "{uri} ingest token");
        assert_eq!(call(&app, req("GET", uri, Some("wrong"), None)).await.0, StatusCode::UNAUTHORIZED, "{uri} wrong token");
    }
    let body = Some(incoming("e1", "a", "hi"));
    assert_eq!(call(&app, req("POST", "/v1/ingest", Some(&u.token), body.clone())).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, req("POST", "/v1/ingest", None, body)).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ingest_then_list() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let app = t.app.clone();
    let (s, v) = call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "a", "hello")))).await;
    assert_eq!((s, v["outcome"].as_str()), (StatusCode::ACCEPTED, Some("stored")));
    let (_, v) = call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "a", "hello")))).await;
    assert_eq!(v["outcome"], "duplicate");

    let (s, v) = call(&app, req("GET", "/v1/messages", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK);
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["text"], "hello");
    assert_eq!(list[0]["verdict"], "shown");
    assert_eq!(list[0]["network"], "whatsapp");
}

#[tokio::test]
async fn conversations_group_messages_by_chat() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    let other = common::user(&t, "b@x.io", Policy::Allow).await;
    for (ext, chat, text) in [("1", "fam", "dinner?"), ("2", "work", "deploy?"), ("3", "fam", "at 7")] {
        let mut m = incoming(ext, "mom", text);
        m["chat_id"] = json!(chat);
        m["chat_name"] = json!(chat.to_uppercase());
        assert_eq!(call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(m))).await.0, StatusCode::ACCEPTED);
    }
    let (s, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v.as_array().unwrap().len(), 2);
    let fam = &v[0];
    assert_eq!((fam["network"].as_str(), fam["chat_id"].as_str(), fam["chat_name"].as_str()), (Some("whatsapp"), Some("fam"), Some("FAM")));
    assert_eq!((fam["count"].as_i64(), fam["unread"].as_i64(), fam["last"]["text"].as_str()), (Some(2), Some(2), Some("at 7")));

    let (s, msgs) = call(&t.app, req("GET", "/v1/messages?network=whatsapp&chat_id=fam", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK);
    let texts: Vec<_> = msgs.as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["at 7", "dinner?"]);
    assert_eq!(call(&t.app, req("GET", "/v1/messages?chat_id=fam", Some(&u.token), None)).await.0, StatusCode::BAD_REQUEST, "chat without network");

    let last = fam["last"]["id"].as_i64().unwrap();
    let read = json!({"network": "whatsapp", "chat_id": "fam", "last_id": last});
    assert_eq!(call(&t.app, req("POST", "/v1/conversations/read", Some(&u.token), Some(read))).await.0, StatusCode::NO_CONTENT);
    let (_, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    assert_eq!(v[0]["unread"], 0);

    let view = json!({"network": "whatsapp", "chat_id": "fam"});
    let (s, v) = call(&t.app, req("POST", "/v1/conversations/view", Some(&u.token), Some(view.clone()))).await;
    assert_eq!((s, &v["views"]), (StatusCode::OK, &json!(1)), "{v}");
    assert_eq!(call(&t.app, req("POST", "/v1/conversations/view", Some(&u.token), Some(view))).await.1["views"], 1, "the same visit");
    let (_, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    assert_eq!(v[0]["views"], 1);

    assert_eq!(call(&t.app, req("GET", "/v1/conversations?view=hidden", Some(&u.token), None)).await.1, json!([]));
    assert_eq!(call(&t.app, req("GET", "/v1/conversations?view=junk", Some(&u.token), None)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&t.app, req("GET", "/v1/conversations", Some(&other.token), None)).await.1, json!([]), "per account");
}

#[tokio::test]
async fn the_all_view_has_every_chat_and_message_with_hidden_ones_counted() {
    use sieve::model::{AiStatus, Commit, IncomingMessage, Verdict};
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("1", "mom", "dinner?")))).await;
    let store = t.db.account(u.id);
    let promo: IncomingMessage = serde_json::from_value(incoming("2", "mom", "buy now")).unwrap();
    let hide = Commit::Message { verdict: Verdict::Hidden, policy: Policy::Ai, ai_status: AiStatus::Ok, ai_reason: Some("ad".into()), urgency: None };
    store.commit(&promo, hide).unwrap();

    let (s, v) = call(&t.app, req("GET", "/v1/conversations?view=all", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let chat = &v[0];
    assert_eq!((chat["count"].as_i64(), chat["hidden"].as_i64(), chat["last"]["text"].as_str()), (Some(2), Some(1), Some("dinner?")));
    let (_, msgs) = call(&t.app, req("GET", "/v1/messages?view=all&network=whatsapp&chat_id=chat1", Some(&u.token), None)).await;
    let texts: Vec<_> = msgs.as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["buy now", "dinner?"]);
    assert_eq!(msgs[0]["ai_reason"], "ad");
    assert_eq!(call(&t.app, req("GET", "/v1/messages?view=all", Some(&u.token), None)).await.0, StatusCode::BAD_REQUEST, "only per chat");
}

#[tokio::test]
async fn chats_carry_their_settings_and_summary_and_settings_can_change() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    let mut m = incoming("1", "anna", "party?");
    m["chat_id"] = json!("grp");
    m["chat_name"] = json!("Friends");
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(m))).await;
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("2", "bob", "hi")))).await;
    let (_, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    let find = |v: &serde_json::Value, chat: &str| v.as_array().unwrap().iter().find(|c| c["chat_id"] == chat).unwrap().clone();
    let (grp, dm) = (find(&v, "grp"), find(&v, "chat1"));
    assert_eq!((grp["group"].as_bool(), grp["digest_hours"].as_u64(), grp["notify"].as_str()), (Some(true), Some(4), Some("high")));
    assert_eq!((dm["group"].as_bool(), dm["digest_hours"].as_u64(), dm["notify"].as_str()), (Some(false), Some(0), Some("all")));
    assert!(grp["digest"].is_null());

    let put = |body: serde_json::Value| req("PUT", "/v1/chat-settings", Some(&u.token), Some(body));
    let ok = json!({"network": "whatsapp", "chat_id": "grp", "digest_hours": 1, "notify": "medium"});
    assert_eq!(call(&t.app, put(ok)).await.0, StatusCode::NO_CONTENT);
    let (_, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    let grp = find(&v, "grp");
    assert_eq!((grp["digest_hours"].as_u64(), grp["notify"].as_str()), (Some(1), Some("medium")));
    let bad = json!({"network": "whatsapp", "chat_id": "grp", "digest_hours": 3, "notify": "medium"});
    assert_eq!(call(&t.app, put(bad)).await.0, StatusCode::BAD_REQUEST, "1, 2 or 4 hours, or 0 for each message");

    // A due summary shows on the chat.
    t.pipeline.run_digests(&t.db, sieve::model::now_ms() + 2 * 3_600_000).await;
    let (_, v) = call(&t.app, req("GET", "/v1/conversations", Some(&u.token), None)).await;
    let grp = find(&v, "grp");
    assert_eq!(grp["digest"]["summary"], "Nothing important", "{grp}");
    assert_eq!(grp["digest"]["urgency"], "low");
    assert_eq!((grp["digest"]["count"].as_i64(), grp["digest"]["from_id"].clone(), grp["digest"]["to_id"].clone()), (Some(1), grp["last"]["id"].clone(), grp["last"]["id"].clone()));

    // A chat's summaries, newest first.
    let (s, list) = call(&t.app, req("GET", "/v1/digests?network=whatsapp&chat_id=grp", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list, json!([grp["digest"]]));
    let before = format!("/v1/digests?network=whatsapp&chat_id=grp&before={}", grp["digest"]["id"]);
    assert_eq!(call(&t.app, req("GET", &before, Some(&u.token), None)).await.1, json!([]));
    assert_eq!(call(&t.app, req("GET", "/v1/digests?network=whatsapp", Some(&u.token), None)).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_live_stream_says_what_deserves_a_notification() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let resp = t.app.clone().oneshot(req("GET", "/v1/stream", Some(&u.token), None)).await.unwrap();
    let mut body = resp.into_body();
    let mut next = async || {
        let f = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
        String::from_utf8(f.into_data().unwrap().to_vec()).unwrap()
    };
    let store = t.db.account(u.id);
    let direct: sieve::model::IncomingMessage = serde_json::from_value(incoming("e1", "mom", "call me")).unwrap();
    t.pipeline.process(&store, direct).await.unwrap();
    let text = next().await;
    assert!(text.starts_with("event: message\n") && text.contains("\"notify\":true"), "a direct chat notifies: {text}");

    let mut g = incoming("e2", "anna", "party?");
    g["chat_id"] = json!("grp");
    g["chat_name"] = json!("Friends");
    t.pipeline.process(&store, serde_json::from_value(g).unwrap()).await.unwrap();
    let text = next().await;
    assert!(text.contains("\"notify\":false"), "a group message waits for its summary: {text}");

    store
        .put_chat_settings(&sieve::model::ChatSettings {
            network: "whatsapp".into(),
            chat_id: "grp".into(),
            group: true,
            digest_hours: 4,
            notify: sieve::model::Notify::All,
        })
        .unwrap();
    t.pipeline.run_digests(&t.db, sieve::model::now_ms() + 5 * 3_600_000).await;
    let text = next().await;
    assert!(text.starts_with("event: digest\n") && text.contains("\"notify\":true") && text.contains("Nothing important"), "{text}");
}

#[tokio::test]
async fn hidden_view_and_paging() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Ai).await;
    let app = t.app.clone(); // Fixed classifier hides everything
    for i in 1..=3 {
        call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming(&format!("e{i}"), "shop", "SALE")))).await;
    }
    let (_, v) = call(&app, req("GET", "/v1/messages", Some(&u.token), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 0, "inbox empty");
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden&limit=2", Some(&u.token), None)).await;
    let page = v.as_array().unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0]["ai_reason"], "promo");
    let last = page[1]["id"].as_i64().unwrap();
    let (_, v) = call(&app, req("GET", &format!("/v1/messages?view=hidden&before={last}"), Some(&u.token), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    let (s, _) = call(&app, req("GET", "/v1/messages?view=bogus", Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn rules_crud() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let app = t.app.clone();
    let rule = json!({"scope": "sender", "network": "whatsapp", "key": "spammer", "policy": "block", "label": "spam guy"});
    assert_eq!(call(&app, req("PUT", "/v1/rules", Some(&u.token), Some(rule))).await.0, StatusCode::NO_CONTENT);
    let (_, v) = call(&app, req("GET", "/v1/rules", Some(&u.token), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["policy"], "block");

    // rule takes effect
    let (_, v) = call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e9", "spammer", "buy")))).await;
    assert_eq!(v["outcome"], "blocked");

    let key = json!({"scope": "sender", "network": "whatsapp", "key": "spammer"});
    assert_eq!(call(&app, req("DELETE", "/v1/rules", Some(&u.token), Some(key.clone()))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("DELETE", "/v1/rules", Some(&u.token), Some(key))).await.0, StatusCode::NOT_FOUND);

    let bad = json!({"scope": "sender", "network": "whatsapp", "key": "x", "policy": "maybe"});
    assert!(call(&app, req("PUT", "/v1/rules", Some(&u.token), Some(bad))).await.0.is_client_error());
}

#[tokio::test]
async fn settings_roundtrip() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Ai).await;
    let app = t.app.clone();
    let (_, v) = call(&app, req("GET", "/v1/settings", Some(&u.token), None)).await;
    assert_eq!(v["default_policy"], "ai");
    assert_eq!(v["ai_context"], 3);
    let new = json!({"default_policy": "allow", "ai_instructions": "only work stuff", "ai_context": 5});
    assert_eq!(call(&app, req("PUT", "/v1/settings", Some(&u.token), Some(new.clone()))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("GET", "/v1/settings", Some(&u.token), None)).await.1, new);
    let old_app = json!({"default_policy": "allow", "ai_instructions": ""});
    assert_eq!(call(&app, req("PUT", "/v1/settings", Some(&u.token), Some(old_app))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("GET", "/v1/settings", Some(&u.token), None)).await.1["ai_context"], 3, "an older app gets the default");
    let too_many = json!({"default_policy": "allow", "ai_instructions": "", "ai_context": 11});
    assert_eq!(call(&app, req("PUT", "/v1/settings", Some(&u.token), Some(too_many))).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn contact_prompts_roundtrip() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Ai).await;
    let app = t.app.clone();
    let p = json!({"scope": "sender", "network": "whatsapp", "key": "mom", "instructions": "Always show"});
    assert_eq!(call(&app, req("PUT", "/v1/prompts", Some(&u.token), Some(p.clone()))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("GET", "/v1/prompts", Some(&u.token), None)).await.1, json!([p]));
    let other = common::user(&t, "o@x.io", Policy::Ai).await;
    assert_eq!(call(&app, req("GET", "/v1/prompts", Some(&other.token), None)).await.1, json!([]), "per account");
    let clear = json!({"scope": "sender", "network": "whatsapp", "key": "mom", "instructions": ""});
    assert_eq!(call(&app, req("PUT", "/v1/prompts", Some(&u.token), Some(clear))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&app, req("GET", "/v1/prompts", Some(&u.token), None)).await.1, json!([]));
    let long = json!({"scope": "chat", "network": "whatsapp", "key": "c", "instructions": "x".repeat(4001)});
    assert_eq!(call(&app, req("PUT", "/v1/prompts", Some(&u.token), Some(long))).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn senders_listed_after_ingest() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Block).await;
    let app = t.app.clone();
    call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "bob", "x")))).await;
    let (_, v) = call(&app, req("GET", "/v1/senders", Some(&u.token), None)).await;
    assert_eq!(v[0]["sender_id"], "bob");
    assert_eq!(v[0]["blocked_count"], 1);
    assert_eq!(v[0]["display_name"], "Alice");
}

#[tokio::test]
async fn stream_delivers_shown_messages() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let app = t.app.clone();
    let resp = app.clone().oneshot(req("GET", "/v1/stream", Some(&u.token), None)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
    let mut body = resp.into_body();

    let m: sieve::model::IncomingMessage = serde_json::from_value(incoming("e1", "a", "live!")).unwrap();
    t.pipeline.process(&t.db.account(u.id), m).await.unwrap();

    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.starts_with("event: message\n"), "{text}");
    assert!(text.contains("\"text\":\"live!\""), "{text}");
}

/// Signing out ends that session's open live stream (a lost device stops receiving messages).
#[tokio::test]
async fn signing_out_closes_the_sessions_live_stream() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let (_, other) = call(&t.app, req("POST", "/v1/auth/login", None, Some(json!({"email": "u@x.io", "password": "password-123"})))).await;
    let other = other["token"].as_str().unwrap().to_owned();
    let open = |token: String| {
        let app = t.app.clone();
        async move { app.oneshot(req("GET", "/v1/stream", Some(&token), None)).await.unwrap().into_body() }
    };
    let mut mine = open(u.token.clone()).await;
    let mut theirs = open(other.clone()).await;

    assert_eq!(call(&t.app, req("POST", "/v1/auth/logout", Some(&u.token), None)).await.0, StatusCode::NO_CONTENT);
    let end = tokio::time::timeout(std::time::Duration::from_secs(2), mine.frame()).await.expect("stream must end, not hang");
    assert!(end.is_none(), "the signed-out session's stream ends");

    // The other session's stream is untouched.
    let m: sieve::model::IncomingMessage = serde_json::from_value(incoming("e9", "a", "still here")).unwrap();
    t.pipeline.process(&t.db.account(u.id), m).await.unwrap();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), theirs.frame()).await.unwrap().unwrap().unwrap();
    assert!(String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap().contains("still here"));
}

#[tokio::test]
async fn show_moves_hidden_message_to_inbox_and_pushes_it() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Ai).await;
    let app = t.app.clone(); // Fixed classifier hides everything
    call(&app, req("POST", "/v1/ingest", Some(&u.ingest), Some(incoming("e1", "shop", "SALE")))).await;
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden", Some(&u.token), None)).await;
    let id = v[0]["id"].as_i64().unwrap();
    let mut rx = t.pipeline.subscribe();

    let (s, v) = call(&app, req("POST", &format!("/v1/messages/{id}/show"), Some(&u.token), None)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["verdict"], "shown");
    assert_eq!(rx.try_recv().unwrap().1.message().unwrap().id, id, "pushed to live clients");
    let (_, v) = call(&app, req("GET", "/v1/messages", Some(&u.token), None)).await;
    assert_eq!(v[0]["id"], id);
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden", Some(&u.token), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 0);

    assert_eq!(call(&app, req("POST", "/v1/messages/999/show", Some(&u.token), None)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&app, req("POST", &format!("/v1/messages/{id}/show"), None, None)).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn accounts_cannot_see_each_other() {
    let t = common::app(common::Opts::default());
    let a = common::user(&t, "a@x.io", Policy::Ai).await;
    let b = common::user(&t, "b@x.io", Policy::Allow).await;
    let app = t.app.clone();
    call(&app, req("POST", "/v1/ingest", Some(&a.ingest), Some(incoming("e1", "shop", "A's secret")))).await;
    let (_, v) = call(&app, req("GET", "/v1/messages?view=hidden", Some(&a.token), None)).await;
    let a_msg = v[0]["id"].as_i64().unwrap();
    for uri in ["/v1/messages", "/v1/messages?view=hidden", "/v1/senders", "/v1/chats"] {
        let (s, v) = call(&app, req("GET", uri, Some(&b.token), None)).await;
        assert_eq!((s, v.as_array().map(Vec::len)), (StatusCode::OK, Some(0)), "{uri}");
    }
    assert_eq!(call(&app, req("POST", &format!("/v1/messages/{a_msg}/show"), Some(&b.token), None)).await.0, StatusCode::NOT_FOUND);
    // Live stream: B's stream never carries A's messages.
    let resp = app.clone().oneshot(req("GET", "/v1/stream", Some(&b.token), None)).await.unwrap();
    let mut body = resp.into_body();
    call(&app, req("POST", "/v1/ingest", Some(&a.ingest), Some(incoming("e2", "boss", "for A only")))).await;
    t.db.account(a.id).put_settings(&sieve::model::Settings { default_policy: Policy::Allow, ..Default::default() }).unwrap();
    call(&app, req("POST", "/v1/ingest", Some(&a.ingest), Some(incoming("e3", "boss", "for A only")))).await;
    call(&app, req("POST", "/v1/ingest", Some(&b.ingest), Some(incoming("e1", "pal", "for B")))).await;
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.contains("for B") && !text.contains("for A"), "{text}");
}

#[tokio::test]
async fn chats_listed_after_ingest() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "u@x.io", Policy::Allow).await;
    let mut m = incoming("e1", "bob", "x");
    m["chat_name"] = json!("Book club");
    call(&t.app, req("POST", "/v1/ingest", Some(&u.ingest), Some(m))).await;
    let (_, v) = call(&t.app, req("GET", "/v1/chats", Some(&u.token), None)).await;
    assert_eq!(v[0]["chat_id"], "chat1");
    assert_eq!(v[0]["name"], "Book club");
    assert_eq!(v[0]["message_count"], 1);
}

#[tokio::test]
async fn devices_register_for_push_and_the_app_gets_firebases_settings() {
    let app = sieve::push::AndroidApp { api_key: "AIza".into(), app_id: "1:2:android:3".into(), sender_id: "2".into(), project_id: "p".into() };
    let t = common::app(common::Opts { push: Some(app), ..Default::default() });
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    let (s, v) = call(&t.app, req("GET", "/v1/push/config", Some(&u.token), None)).await;
    assert_eq!((s, v["app_id"].as_str(), v["sender_id"].as_str()), (StatusCode::OK, Some("1:2:android:3"), Some("2")));
    assert_eq!(call(&t.app, req("GET", "/v1/push/config", None, None)).await.0, StatusCode::UNAUTHORIZED);

    let add = |token: &str, platform: &str| req("POST", "/v1/push-tokens", Some(&u.token), Some(json!({"token": token, "platform": platform})));
    assert_eq!(call(&t.app, add("phone-1", "android")).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&t.app, add("", "android")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&t.app, add("phone-2", "windows")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(t.db.account(u.id).push_tokens().unwrap(), ["phone-1"]);
    let del = req("DELETE", "/v1/push-tokens", Some(&u.token), Some(json!({"token": "phone-1"})));
    assert_eq!(call(&t.app, del).await.0, StatusCode::NO_CONTENT);
    assert!(t.db.account(u.id).push_tokens().unwrap().is_empty());
}

#[tokio::test]
async fn without_firebase_the_app_is_told_push_is_off() {
    let t = common::app(common::Opts::default());
    let u = common::user(&t, "a@x.io", Policy::Allow).await;
    assert_eq!(call(&t.app, req("GET", "/v1/push/config", Some(&u.token), None)).await.0, StatusCode::NOT_FOUND);
}
