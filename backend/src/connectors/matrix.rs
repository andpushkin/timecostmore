//! Matrix connector: long-polls `/sync` on a homeserver where mautrix bridges
//! (WhatsApp, Telegram, Signal, Meta, …) relay messages into rooms.

use crate::model::IncomingMessage;
use crate::pipeline::Pipeline;
use crate::store::Store;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct MatrixConfig {
    pub homeserver: String,
    pub user_id: String,
    pub access_token: String,
    /// (MXID localpart prefix, network name), e.g. ("whatsapp_", "whatsapp").
    pub prefixes: Vec<(String, String)>,
}

pub fn default_prefixes() -> Vec<(String, String)> {
    [
        ("whatsapp_", "whatsapp"),
        ("telegram_", "telegram"),
        ("signal_", "signal"),
        ("instagram_", "instagram"),
        ("meta_", "meta"),
        ("facebook_", "facebook"),
        ("discord_", "discord"),
        ("slack_", "slack"),
        ("gmessages_", "sms"),
        ("linkedin_", "linkedin"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_owned(), b.to_owned()))
    .collect()
}

/// Display names learned from room state, kept across sync responses.
#[derive(Debug, Default)]
pub struct NameCache {
    rooms: HashMap<String, String>,
    members: HashMap<(String, String), String>,
}

pub fn network_for(sender: &str, prefixes: &[(String, String)]) -> String {
    let localpart = sender.strip_prefix('@').and_then(|r| r.split(':').next()).unwrap_or("");
    prefixes
        .iter()
        .find(|(prefix, _)| !localpart.is_empty() && localpart.starts_with(prefix.as_str()))
        .map(|(_, network)| network.clone())
        .unwrap_or_else(|| "matrix".to_owned())
}

impl NameCache {
    fn learn(&mut self, room: &str, ev: &Value) {
        let (Some(kind), Some(state_key)) = (ev["type"].as_str(), ev["state_key"].as_str()) else { return };
        match kind {
            "m.room.name" => match ev["content"]["name"].as_str().filter(|n| !n.is_empty()) {
                Some(n) => {
                    self.rooms.insert(room.to_owned(), n.to_owned());
                }
                None => {
                    self.rooms.remove(room);
                }
            },
            "m.room.member" => {
                if let Some(n) = ev["content"]["displayname"].as_str().filter(|n| !n.is_empty()) {
                    self.members.insert((room.to_owned(), state_key.to_owned()), n.to_owned());
                }
            }
            _ => {}
        }
    }
}

/// Bridge bots (e.g. `@whatsappbot:hs`) post status chatter; ghosts (`@whatsapp_123:hs`) are real contacts.
pub fn is_bridge_bot(sender: &str, prefixes: &[(String, String)]) -> bool {
    let localpart = sender.strip_prefix('@').and_then(|r| r.split(':').next()).unwrap_or("");
    let Some(stem) = localpart.strip_suffix("bot") else { return false };
    // "whatsappbot" -> stem "whatsapp", matching the ghost prefix "whatsapp_".
    prefixes.iter().any(|(p, _)| p.trim_end_matches('_') == stem)
}

fn is_ghost(sender: &str, prefixes: &[(String, String)]) -> bool {
    network_for(sender, prefixes) != "matrix"
}

/// Rooms we were invited to by a bridge bot or ghost (new chats). Other invites are ignored.
pub fn invites_to_join(sync: &Value, own_user: &str, prefixes: &[(String, String)]) -> Vec<String> {
    let Some(invites) = sync["rooms"]["invite"].as_object() else { return Vec::new() };
    invites
        .iter()
        .filter(|(_, room)| {
            room["invite_state"]["events"].as_array().into_iter().flatten().any(|ev| {
                ev["type"] == "m.room.member"
                    && ev["state_key"] == own_user
                    && ev["content"]["membership"] == "invite"
                    && ev["sender"].as_str().is_some_and(|s| is_bridge_bot(s, prefixes) || is_ghost(s, prefixes))
            })
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Joined rooms whose timeline has a gap: (room_id, prev_batch).
pub fn limited_rooms(sync: &Value) -> Vec<(String, String)> {
    let Some(rooms) = sync["rooms"]["join"].as_object() else { return Vec::new() };
    rooms
        .iter()
        .filter(|(_, r)| r["timeline"]["limited"] == true)
        .filter_map(|(id, r)| Some((id.clone(), r["timeline"]["prev_batch"].as_str()?.to_owned())))
        .collect()
}

const BACKFILL_MAX: usize = 300;
const BACKFILL_PAGE: u32 = 100;

fn room_url(cfg: &MatrixConfig, room: &str, tail: &str) -> anyhow::Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(&cfg.homeserver)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("homeserver URL cannot be a base"))?
        .pop_if_empty()
        .extend(["_matrix", "client", "v3", "rooms", room, tail]);
    Ok(url)
}

/// Fetches events older than `from` (newest first from the server) until an already-processed
/// event, the start of the room, or BACKFILL_MAX. Returns them oldest first.
pub async fn backfill(http: &reqwest::Client, cfg: &MatrixConfig, store: &Store, room: &str, from: &str) -> anyhow::Result<Vec<Value>> {
    let mut newest_first = Vec::new();
    let mut from = from.to_owned();
    'pages: loop {
        let resp = http
            .get(room_url(cfg, room, "messages")?)
            .bearer_auth(&cfg.access_token)
            .query(&[("dir", "b"), ("from", from.as_str()), ("limit", &BACKFILL_PAGE.to_string())])
            .send()
            .await?
            .error_for_status()?;
        let page: Value = resp.json().await?;
        for ev in page["chunk"].as_array().into_iter().flatten() {
            if let (Some(id), Some(sender)) = (ev["event_id"].as_str(), ev["sender"].as_str()) {
                if store.is_seen(&network_for(sender, &cfg.prefixes), id)? {
                    break 'pages;
                }
            }
            newest_first.push(ev.clone());
            if newest_first.len() >= BACKFILL_MAX {
                tracing::warn!(room, "backfill capped at {BACKFILL_MAX} events; older messages skipped");
                break 'pages;
            }
        }
        match page["end"].as_str() {
            Some(end) if end != from => from = end.to_owned(),
            _ => break,
        }
    }
    newest_first.reverse();
    Ok(newest_first)
}

async fn join(http: &reqwest::Client, cfg: &MatrixConfig, room: &str) -> anyhow::Result<()> {
    http.post(room_url(cfg, room, "join")?)
        .bearer_auth(&cfg.access_token)
        .json(&serde_json::json!({}))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// How many messages are classified at once (AI calls are the slow part).
const CONCURRENCY: usize = 4;

/// Handles one sync response: joins bridge invites, fills timeline gaps, processes messages,
/// and persists `next_batch` only if every message was processed (otherwise the batch is retried).
pub async fn handle_sync(
    http: &reqwest::Client,
    cfg: &MatrixConfig,
    store: &Store,
    pipeline: &Pipeline,
    names: &mut NameCache,
    mut sync: Value,
) -> anyhow::Result<()> {
    for room in invites_to_join(&sync, &cfg.user_id, &cfg.prefixes) {
        match join(http, cfg, &room).await {
            Ok(()) => tracing::info!(room = %room, "joined new bridged chat"),
            // Not fatal: the invite stays pending and is retried on the next sync.
            Err(e) => tracing::warn!(room = %room, error = %e, "could not join invited room"),
        }
    }
    for (room, prev_batch) in limited_rooms(&sync) {
        let older = backfill(http, cfg, store, &room, &prev_batch).await?;
        if older.is_empty() {
            continue;
        }
        tracing::info!(room = %room, count = older.len(), "filled sync gap");
        let timeline = &mut sync["rooms"]["join"][room.as_str()]["timeline"]["events"];
        let mut events = older;
        events.extend(timeline.as_array().cloned().unwrap_or_default());
        *timeline = Value::Array(events);
    }

    let msgs = extract(&sync, &cfg.user_id, &cfg.prefixes, names);
    let failures = pipeline.process_many(msgs, CONCURRENCY).await.into_iter().filter_map(Result::err).collect::<Vec<_>>();
    if let Some(e) = failures.into_iter().next() {
        return Err(e.context("processing sync batch; will retry from the previous position"));
    }
    if let Some(next) = sync["next_batch"].as_str() {
        store.kv_set(NEXT_BATCH_KEY, next)?;
    }
    Ok(())
}

/// Text for the inbox, or None for events we deliberately skip.
fn message_text(content: &Value, from_bot: bool) -> Option<String> {
    // Edits (m.replace) would duplicate the original in the inbox; skip in v1.
    if content["m.relates_to"]["rel_type"] == "m.replace" {
        return None;
    }
    let body = content["body"].as_str().unwrap_or("").trim();
    let media = |label: &str| {
        // Matrix ≥1.10 captions: `filename` present and differing from `body` means body is a caption.
        match content["filename"].as_str() {
            Some(f) if !body.is_empty() && body != f => format!("[{label}] {body}"),
            _ => format!("[{label}]"),
        }
    };
    Some(match content["msgtype"].as_str()? {
        "m.text" if !body.is_empty() => body.to_owned(),
        "m.emote" => format!("* {body}"),
        "m.image" => media("image"),
        "m.video" => media("video"),
        "m.audio" => media("audio"),
        "m.file" => media("file"),
        "m.location" => "[location]".to_owned(),
        // Notices from the bridge bot are status chatter; from ghosts they're real (e.g. Telegram bots).
        "m.notice" if !from_bot && !body.is_empty() => body.to_owned(),
        _ => return None,
    })
}

pub fn extract(sync: &Value, own_user: &str, prefixes: &[(String, String)], names: &mut NameCache) -> Vec<IncomingMessage> {
    let mut out = Vec::new();
    let Some(rooms) = sync["rooms"]["join"].as_object() else { return out };
    for (room_id, room) in rooms {
        for ev in room["state"]["events"].as_array().into_iter().flatten() {
            names.learn(room_id, ev);
        }
        for ev in room["timeline"]["events"].as_array().into_iter().flatten() {
            names.learn(room_id, ev);
            match ev["type"].as_str() {
                Some("m.room.message") => {}
                Some("m.room.encrypted") => {
                    tracing::warn!(room = %room_id, "encrypted event skipped; disable Matrix-side encryption in the bridge");
                    continue;
                }
                _ => continue,
            }
            let (Some(sender), Some(event_id)) = (ev["sender"].as_str(), ev["event_id"].as_str()) else { continue };
            if sender == own_user {
                continue;
            }
            let Some(text) = message_text(&ev["content"], is_bridge_bot(sender, prefixes)) else { continue };
            out.push(IncomingMessage {
                network: network_for(sender, prefixes),
                external_id: event_id.to_owned(),
                chat_id: room_id.clone(),
                chat_name: names.rooms.get(room_id).cloned(),
                sender_id: sender.to_owned(),
                sender_name: names.members.get(&(room_id.clone(), sender.to_owned())).cloned(),
                text,
                sent_at: ev["origin_server_ts"].as_i64().unwrap_or(0),
            });
        }
    }
    out
}

const NEXT_BATCH_KEY: &str = "matrix.next_batch";
/// Warm-up sync: full room state for names, but only the latest event per room.
const WARMUP_FILTER: &str = r#"{"room":{"timeline":{"limit":1}}}"#;

async fn sync_once(http: &reqwest::Client, cfg: &MatrixConfig, since: Option<&str>, timeout_ms: u32, filter: Option<&str>) -> anyhow::Result<Value> {
    let mut q: Vec<(&str, String)> = vec![("timeout", timeout_ms.to_string())];
    if let Some(s) = since {
        q.push(("since", s.to_owned()));
    }
    if let Some(f) = filter {
        q.push(("filter", f.to_owned()));
    }
    let resp = http
        .get(format!("{}/_matrix/client/v3/sync", cfg.homeserver.trim_end_matches('/')))
        .bearer_auth(&cfg.access_token)
        .query(&q)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("sync failed: {status}: {}", resp.text().await.unwrap_or_default());
    }
    Ok(resp.json().await?)
}

/// Main loop: generous per-room timeline so gaps (and backfill requests) are rare.
const MAIN_FILTER: &str = r#"{"room":{"timeline":{"limit":100}}}"#;

/// Runs forever. Errors are logged and retried with exponential backoff (1 s → 60 s).
pub async fn run(cfg: MatrixConfig, store: Store, pipeline: Arc<Pipeline>) {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .expect("reqwest client builds");
    let mut names = NameCache::default();
    let mut backoff = 1u64;

    // Warm-up: learn names (lost on restart) and, on first ever run, skip the backlog.
    loop {
        match sync_once(&http, &cfg, None, 0, Some(WARMUP_FILTER)).await {
            Ok(v) => {
                extract(&v, &cfg.user_id, &cfg.prefixes, &mut names);
                if store.kv_get(NEXT_BATCH_KEY).ok().flatten().is_none() {
                    if let Some(fresh) = v["next_batch"].as_str() {
                        if let Err(e) = store.kv_set(NEXT_BATCH_KEY, fresh) {
                            tracing::error!(error = %e, "could not persist matrix sync token");
                        }
                    }
                }
                break;
            }
            Err(e) => {
                tracing::warn!(error = %e, "matrix warm-up sync failed; retrying in {backoff}s");
                tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(60);
            }
        }
    }
    tracing::info!(user = %cfg.user_id, "matrix connector running");

    loop {
        let since = store.kv_get(NEXT_BATCH_KEY).ok().flatten();
        let result = match sync_once(&http, &cfg, since.as_deref(), 30_000, Some(MAIN_FILTER)).await {
            Ok(v) => handle_sync(&http, &cfg, &store, &pipeline, &mut names, v).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => backoff = 1,
            Err(e) => {
                tracing::warn!(error = %e, "matrix sync failed; retrying in {backoff}s");
                tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(60);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<IncomingMessage> {
        let sync: Value = serde_json::from_str(include_str!("../../tests/fixtures/sync.json")).unwrap();
        let mut names = NameCache::default();
        extract(&sync, "@me:hs", &default_prefixes(), &mut names)
    }

    fn by_id<'a>(msgs: &'a [IncomingMessage], id: &str) -> Option<&'a IncomingMessage> {
        msgs.iter().find(|m| m.external_id == id)
    }

    #[test]
    fn network_from_prefix() {
        let p = default_prefixes();
        assert_eq!(network_for("@whatsapp_4915:hs", &p), "whatsapp");
        assert_eq!(network_for("@telegram_1:example.org", &p), "telegram");
        assert_eq!(network_for("@friend:matrix.org", &p), "matrix");
        assert_eq!(network_for("not-an-mxid", &p), "matrix");
    }

    #[test]
    fn text_message_with_names() {
        let msgs = fixture();
        let m = by_id(&msgs, "$t1").expect("text extracted");
        assert_eq!(m.network, "whatsapp");
        assert_eq!(m.text, "Dinner at 7?");
        assert_eq!(m.sender_id, "@whatsapp_4915:hs");
        assert_eq!(m.sender_name.as_deref(), Some("Mom (WA)"));
        assert_eq!(m.chat_id, "!wa:hs");
        assert_eq!(m.chat_name.as_deref(), Some("Family"));
        assert_eq!(m.sent_at, 1_700_000_000_001);
    }

    #[test]
    fn skips_own_notice_encrypted_and_edits() {
        let msgs = fixture();
        for id in ["$own", "$notice", "$enc", "$edit"] {
            assert!(by_id(&msgs, id).is_none(), "{id} should be skipped");
        }
    }

    #[test]
    fn media_placeholders() {
        let msgs = fixture();
        assert_eq!(by_id(&msgs, "$img").unwrap().text, "[image]");
        assert_eq!(by_id(&msgs, "$cap").unwrap().text, "[image] look at this");
    }

    #[test]
    fn member_learned_from_timeline_state() {
        let msgs = fixture();
        assert_eq!(by_id(&msgs, "$bob").unwrap().sender_name.as_deref(), Some("Uncle Bob"));
    }

    #[test]
    fn other_rooms_and_fallbacks() {
        let msgs = fixture();
        let tg = by_id(&msgs, "$tg1").unwrap();
        assert_eq!((tg.network.as_str(), tg.chat_name.as_deref(), tg.sender_name.as_deref()), ("telegram", None, None));
        let emote = by_id(&msgs, "$m1").unwrap();
        assert_eq!((emote.network.as_str(), emote.text.as_str()), ("matrix", "* waves"));
        assert_eq!(msgs.len(), 7, "t1, img, cap, bob, tg1, m1, botmsg");
    }

    #[test]
    fn names_persist_across_syncs() {
        let sync: Value = serde_json::from_str(include_str!("../../tests/fixtures/sync.json")).unwrap();
        let mut names = NameCache::default();
        extract(&sync, "@me:hs", &default_prefixes(), &mut names);
        let next = serde_json::json!({"rooms": {"join": {"!wa:hs": {"timeline": {"events": [
            {"type": "m.room.message", "event_id": "$later", "sender": "@whatsapp_4915:hs", "origin_server_ts": 1, "content": {"msgtype": "m.text", "body": "ok"}}
        ]}}}}});
        let msgs = extract(&next, "@me:hs", &default_prefixes(), &mut names);
        assert_eq!(msgs[0].sender_name.as_deref(), Some("Mom (WA)"));
        assert_eq!(msgs[0].chat_name.as_deref(), Some("Family"));
    }
    // ---------- review fixes ----------

    #[test]
    fn notice_from_ghost_kept_bot_notice_skipped() {
        let msgs = fixture();
        assert_eq!(by_id(&msgs, "$botmsg").unwrap().text, "Your parcel arrives today");
        assert!(by_id(&msgs, "$notice").is_none());
        let p = default_prefixes();
        assert!(is_bridge_bot("@whatsappbot:hs", &p));
        assert!(is_bridge_bot("@telegrambot:example.org", &p));
        assert!(!is_bridge_bot("@whatsapp_4915:hs", &p));
        assert!(!is_bridge_bot("@me:hs", &p));
    }

    #[test]
    fn invites_from_bridges_only() {
        let invite = |inviter: &str| serde_json::json!({"invite_state": {"events": [
            {"type": "m.room.member", "state_key": "@me:hs", "sender": inviter, "content": {"membership": "invite"}}
        ]}});
        let sync = serde_json::json!({"rooms": {"invite": {
            "!a:hs": invite("@whatsappbot:hs"),
            "!b:hs": invite("@telegram_555:hs"),
            "!c:hs": invite("@stranger:matrix.org"),
        }}});
        let mut rooms = invites_to_join(&sync, "@me:hs", &default_prefixes());
        rooms.sort();
        assert_eq!(rooms, ["!a:hs", "!b:hs"]);
    }

    #[test]
    fn limited_rooms_detected() {
        let sync = serde_json::json!({"rooms": {"join": {
            "!gap:hs": {"timeline": {"limited": true, "prev_batch": "p1", "events": []}},
            "!ok:hs": {"timeline": {"limited": false, "prev_batch": "x", "events": []}},
        }}});
        assert_eq!(limited_rooms(&sync), vec![("!gap:hs".to_owned(), "p1".to_owned())]);
    }

    fn wa_event(id: &str, ts: i64) -> Value {
        serde_json::json!({"type": "m.room.message", "event_id": id, "sender": "@whatsapp_1:hs",
                           "origin_server_ts": ts, "content": {"msgtype": "m.text", "body": format!("msg {id}")}})
    }

    struct FakeHs {
        url: String,
        message_requests: Arc<std::sync::atomic::AtomicUsize>,
        joins: Arc<std::sync::Mutex<Vec<String>>>,
    }

    /// Room "!gap:hs" history, newest first: from=p1 -> [$e3, $e2] end=p2; from=p2 -> [$e1], no end.
    async fn fake_hs() -> FakeHs {
        use axum::extract::{Path, Query};
        use axum::routing::{get, post};
        let message_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mr = message_requests.clone();
        let j = joins.clone();
        let app = axum::Router::new()
            .route(
                "/_matrix/client/v3/rooms/{room}/messages",
                get(move |Path(room): Path<String>, Query(q): Query<HashMap<String, String>>| {
                    let mr = mr.clone();
                    async move {
                        mr.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        assert_eq!(room, "!gap:hs");
                        assert_eq!(q.get("dir").map(String::as_str), Some("b"));
                        axum::Json(match q.get("from").map(String::as_str) {
                            Some("p1") => serde_json::json!({"chunk": [wa_event("$e3", 3), wa_event("$e2", 2)], "end": "p2"}),
                            _ => serde_json::json!({"chunk": [wa_event("$e1", 1)]}),
                        })
                    }
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/join",
                post(move |Path(room): Path<String>| {
                    let j = j.clone();
                    async move {
                        j.lock().unwrap().push(room.clone());
                        axum::Json(serde_json::json!({"room_id": room}))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        FakeHs { url, message_requests, joins }
    }

    fn cfg(url: &str) -> MatrixConfig {
        MatrixConfig { homeserver: url.into(), user_id: "@me:hs".into(), access_token: "t".into(), prefixes: default_prefixes() }
    }

    #[tokio::test]
    async fn backfill_fetches_older_events_in_order() {
        let hs = fake_hs().await;
        let store = Store::open_memory().unwrap();
        let evs = backfill(&reqwest::Client::new(), &cfg(&hs.url), &store, "!gap:hs", "p1").await.unwrap();
        let ids: Vec<&str> = evs.iter().map(|e| e["event_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["$e1", "$e2", "$e3"]);
        assert_eq!(hs.message_requests.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn backfill_stops_at_known_event() {
        let hs = fake_hs().await;
        let store = Store::open_memory().unwrap();
        store.commit(&crate::store::msg("whatsapp", "$e2", "!gap:hs", "x", "old"), crate::model::Commit::Blocked).unwrap();
        let evs = backfill(&reqwest::Client::new(), &cfg(&hs.url), &store, "!gap:hs", "p1").await.unwrap();
        let ids: Vec<&str> = evs.iter().map(|e| e["event_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["$e3"]);
        assert_eq!(hs.message_requests.load(std::sync::atomic::Ordering::SeqCst), 1, "no need to page further");
    }

    fn pipeline_for(store: &Store) -> Pipeline {
        let mut s = crate::model::Settings::default();
        s.default_policy = crate::model::Policy::Allow;
        store.put_settings(&s).unwrap();
        Pipeline::new(store.clone(), Arc::new(crate::classifier::Fixed::new(Err(crate::classifier::ClassifyError::Disabled("x".into())))))
    }

    #[tokio::test]
    async fn handle_sync_backfills_joins_and_advances() {
        let hs = fake_hs().await;
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        let sync = serde_json::json!({
            "next_batch": "nb2",
            "rooms": {
                "join": {"!gap:hs": {"timeline": {"limited": true, "prev_batch": "p1", "events": [wa_event("$e4", 4)]}}},
                "invite": {"!new:hs": {"invite_state": {"events": [
                    {"type": "m.room.member", "state_key": "@me:hs", "sender": "@whatsappbot:hs", "content": {"membership": "invite"}}
                ]}}}
            }
        });
        handle_sync(&reqwest::Client::new(), &cfg(&hs.url), &store, &pipeline, &mut NameCache::default(), sync).await.unwrap();
        let texts: Vec<String> = store
            .list_messages(crate::model::Verdict::Shown, None, 50)
            .unwrap()
            .into_iter()
            .rev()
            .map(|m| m.msg.text)
            .collect();
        assert_eq!(texts, ["msg $e1", "msg $e2", "msg $e3", "msg $e4"], "gap filled, oldest first");
        assert_eq!(store.kv_get("matrix.next_batch").unwrap().as_deref(), Some("nb2"));
        assert_eq!(*hs.joins.lock().unwrap(), ["!new:hs"]);
    }

    #[tokio::test]
    async fn handle_sync_does_not_advance_when_processing_fails() {
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        store.kv_set("matrix.next_batch", "nb1").unwrap();
        store.exec_for_test("DROP TABLE messages");
        let sync = serde_json::json!({"next_batch": "nb2", "rooms": {"join": {"!r:hs": {"timeline": {"events": [wa_event("$x", 1)]}}}}});
        let r = handle_sync(&reqwest::Client::new(), &cfg("http://127.0.0.1:1"), &store, &pipeline, &mut NameCache::default(), sync).await;
        assert!(r.is_err());
        assert_eq!(store.kv_get("matrix.next_batch").unwrap().as_deref(), Some("nb1"), "batch must be retried");
        assert!(!store.is_seen("whatsapp", "$x").unwrap());
    }

}
