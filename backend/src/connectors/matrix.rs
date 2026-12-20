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
    /// Messages sent before this (ms) are history from before the account connected: not imported.
    pub min_ts: i64,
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
    /// Room -> whether the bridge says it is a group (anything but a direct chat).
    groups: HashMap<String, bool>,
    /// Rooms whose state was fetched to learn their kind.
    asked: std::collections::HashSet<String>,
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
            // mautrix bridges describe the portal; com.beeper.room_type is "dm" for a direct chat.
            "m.bridge" | "uk.half-shot.bridge" if ev["content"].is_object() => {
                self.groups.insert(room.to_owned(), ev["content"]["com.beeper.room_type"] != "dm");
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

/// A plain Matrix user on our own homeserver: its server bot (admin room notices) or another Sieve account.
/// Infrastructure, not a contact; bridged contacts are ghosts and stay.
fn is_local_infrastructure(sender: &str, own_user: &str, prefixes: &[(String, String)]) -> bool {
    let server = |u: &str| u.split_once(':').map(|(_, s)| s.to_owned());
    !is_ghost(sender, prefixes) && !is_bridge_bot(sender, prefixes) && server(sender).is_some() && server(sender) == server(own_user)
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
async fn room_state(http: &reqwest::Client, cfg: &MatrixConfig, room: &str) -> anyhow::Result<Vec<Value>> {
    let resp = http.get(room_url(cfg, room, "state")?).bearer_auth(&cfg.access_token).send().await?.error_for_status()?;
    Ok(resp.json().await?)
}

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

    for (network, room) in bridged_rooms(&sync, &cfg.prefixes) {
        let (name, mut group) = names_room(names, &sync, &room);
        if group.is_none() && store.chat_kind(&network, &room)?.is_none() && names.asked.insert(room.clone()) {
            // Rooms joined before sieve learned room kinds: their bridge state isn't in incremental syncs.
            match room_state(http, cfg, &room).await {
                Ok(events) => {
                    for ev in &events {
                        names.learn(&room, ev);
                    }
                    group = names.groups.get(&room).copied();
                }
                Err(e) => tracing::warn!(room = %room, error = %e, "could not read the room's state"),
            }
        }
        store.note_chat(&network, &room, name.as_deref(), group)?;
    }
    let mut msgs = extract(&sync, &cfg.user_id, &cfg.prefixes, names);
    // History the bridge backfills on connecting (possibly days of it) is not imported: per network, only
    // messages sent after the account connected it (and after its Matrix user existed) are filtered and shown.
    let mut since: HashMap<String, i64> = HashMap::new();
    for m in &msgs {
        if !since.contains_key(&m.network) {
            since.insert(m.network.clone(), store.connected_since(&m.network)?.unwrap_or(0).max(cfg.min_ts));
        }
    }
    msgs.retain(|m| m.sent_at >= since[&m.network]);
    let failures = pipeline.process_many(store, msgs, CONCURRENCY).await.into_iter().filter_map(Result::err).collect::<Vec<_>>();
    if let Some(e) = failures.into_iter().next() {
        return Err(e.context("processing sync batch; will retry from the previous position"));
    }
    for own in own_messages(&sync, &cfg.user_id) {
        let Some(network) = store.chat_network(&own.chat_id)? else { continue };
        if own.sent_at < store.connected_since(&network)?.unwrap_or(0).max(cfg.min_ts) {
            continue;
        }
        let name = names.rooms.get(&own.chat_id).cloned();
        if let Some(m) = store.record_own(&network, &own.chat_id, name.as_deref(), &own.external_id, &own.text, own.sent_at)? {
            pipeline.publish(store.account_id(), &m);
        }
    }
    for (room, event, ts) in own_read_receipts(&sync, &cfg.user_id) {
        store.mark_read_at(&room, &event, ts)?;
    }
    if let Some(next) = sync["next_batch"].as_str() {
        store.kv_set(NEXT_BATCH_KEY, next)?;
    }
    Ok(())
}

/// Joined rooms with at least one bridged contact (a ghost user that isn't the bridge bot), with that network.
pub fn bridged_rooms(sync: &Value, prefixes: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(rooms) = sync["rooms"]["join"].as_object() else { return out };
    for (room_id, room) in rooms {
        let events = room["state"]["events"].as_array().into_iter().flatten().chain(room["timeline"]["events"].as_array().into_iter().flatten());
        let ghost = events
            .flat_map(|ev| {
                let member = (ev["type"] == "m.room.member" && ev["content"]["membership"] == "join").then(|| ev["state_key"].as_str()).flatten();
                [member, ev["sender"].as_str()]
            })
            .flatten()
            .find(|u| network_for(u, prefixes) != "matrix" && !is_bridge_bot(u, prefixes));
        if let Some(g) = ghost {
            out.push((network_for(g, prefixes), room_id.clone()));
        }
    }
    out
}

/// Room name, and whether it is a group, as far as known after learning this sync's state.
fn names_room(names: &mut NameCache, sync: &Value, room: &str) -> (Option<String>, Option<bool>) {
    let r = &sync["rooms"]["join"][room];
    for ev in r["state"]["events"].as_array().into_iter().flatten().chain(r["timeline"]["events"].as_array().into_iter().flatten()) {
        names.learn(room, ev);
    }
    (names.rooms.get(room).cloned(), names.groups.get(room).copied())
}

/// The homeserver refused the access token (expired, logged out): sign in again.
#[derive(Debug, thiserror::Error)]
#[error("the homeserver rejected the access token")]
pub struct TokenRejected;

/// The one device sieve uses per Matrix user, so signing in again doesn't pile up devices.
const DEVICE_ID: &str = "SIEVE";

/// A Matrix user's password, derived from the server's secret key: HMAC-SHA256(key, username), hex.
/// Nothing needs storing, and the password can't be guessed without the key.
pub fn derive_password(secret_key: &str, username: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret_key.as_bytes()).expect("HMAC takes any key length");
    mac.update(b"sieve matrix password\0");
    mac.update(username.as_bytes());
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// Sends a plain-text message into `room` as the token's user; returns the new event id.
/// A bridged room passes it on to the chat network (WhatsApp, Telegram) as that user.
pub async fn send_text(http: &reqwest::Client, homeserver: &str, token: &str, room: &str, text: &str) -> anyhow::Result<String> {
    let mut txn = [0u8; 8];
    getrandom::fill(&mut txn).expect("OS random number generator");
    let txn: String = txn.iter().map(|b| format!("{b:02x}")).collect();
    let mut url = reqwest::Url::parse(homeserver)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("homeserver URL cannot be a base"))?
        .pop_if_empty()
        .extend(["_matrix", "client", "v3", "rooms", room, "send", "m.room.message", &txn]);
    let resp = http.put(url).bearer_auth(token).json(&serde_json::json!({"msgtype": "m.text", "body": text})).send().await?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    match v["event_id"].as_str() {
        Some(id) if status.is_success() => Ok(id.to_owned()),
        _ => anyhow::bail!("sending to {room} failed: {status}: {}", v["error"].as_str().unwrap_or("")),
    }
}

/// A message's file on the homeserver: `mxc://` addresses of the file and of its preview picture (videos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub url: String,
    pub thumbnail: Option<String>,
    pub mimetype: Option<String>,
    pub thumbnail_mimetype: Option<String>,
}

/// The attachment of an image, video, audio or file message (none for text, or for encrypted files, which
/// bridges send only to encrypted rooms).
pub fn attachment(content: &Value) -> Option<Attachment> {
    if !matches!(content["msgtype"].as_str()?, "m.image" | "m.video" | "m.audio" | "m.file") {
        return None;
    }
    let mxc = |v: &Value| v.as_str().filter(|u| u.starts_with("mxc://")).map(str::to_owned);
    Some(Attachment {
        url: mxc(&content["url"])?,
        thumbnail: mxc(&content["info"]["thumbnail_url"]),
        mimetype: content["info"]["mimetype"].as_str().map(str::to_owned),
        thumbnail_mimetype: content["info"]["thumbnail_info"]["mimetype"].as_str().map(str::to_owned),
    })
}

fn client_url(homeserver: &str, segments: &[&str]) -> anyhow::Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(homeserver)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("homeserver URL cannot be a base"))?
        .pop_if_empty()
        .extend(segments);
    Ok(url)
}

/// The content of one event in a room the token's user is in; None if the homeserver doesn't know it.
pub async fn event_content(http: &reqwest::Client, homeserver: &str, token: &str, room: &str, event_id: &str) -> anyhow::Result<Option<Value>> {
    let url = client_url(homeserver, &["_matrix", "client", "v3", "rooms", room, "event", event_id])?;
    let resp = http.get(url).bearer_auth(token).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let resp = resp.error_for_status()?;
    Ok(Some(resp.json::<Value>().await?["content"].clone()))
}

/// Largest file passed on (bigger ones are refused rather than held in memory).
pub const MAX_MEDIA_BYTES: u64 = 50 << 20;

/// Downloads an `mxc://` file (or, with `thumb`, a picture scaled to fit that box), as the token's user.
/// Returns its content type and bytes; None if the homeserver has no such file (or can't scale it).
pub async fn download(
    http: &reqwest::Client,
    homeserver: &str,
    token: &str,
    mxc: &str,
    thumb: Option<u32>,
) -> anyhow::Result<Option<(String, axum::body::Bytes)>> {
    let (server, id) = mxc.strip_prefix("mxc://").and_then(|r| r.split_once('/')).ok_or_else(|| anyhow::anyhow!("not an mxc URL"))?;
    let mut url = match thumb {
        Some(_) => client_url(homeserver, &["_matrix", "client", "v1", "media", "thumbnail", server, id])?,
        None => client_url(homeserver, &["_matrix", "client", "v1", "media", "download", server, id])?,
    };
    if let Some(size) = thumb {
        url.query_pairs_mut()
            .append_pair("width", &size.to_string())
            .append_pair("height", &size.to_string())
            .append_pair("method", "scale");
    }
    let resp = http.get(url).bearer_auth(token).send().await?;
    if matches!(resp.status().as_u16(), 400 | 404) {
        return Ok(None);
    }
    let resp = resp.error_for_status()?;
    if resp.content_length().is_some_and(|n| n > MAX_MEDIA_BYTES) {
        anyhow::bail!("file larger than {MAX_MEDIA_BYTES} bytes");
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let bytes = resp.bytes().await?;
    if bytes.len() as u64 > MAX_MEDIA_BYTES {
        anyhow::bail!("file larger than {MAX_MEDIA_BYTES} bytes");
    }
    Ok(Some((ct, bytes)))
}

/// Signs a Matrix user in with its password, returning a fresh access token (always on the same device).
pub async fn login_user(http: &reqwest::Client, homeserver: &str, user_id: &str, password: &str) -> anyhow::Result<String> {
    let url = format!("{}/_matrix/client/v3/login", homeserver.trim_end_matches('/'));
    let body = serde_json::json!({
        "type": "m.login.password",
        "identifier": {"type": "m.id.user", "user": user_id},
        "password": password,
        "device_id": DEVICE_ID,
        "initial_device_display_name": "sieve",
    });
    let resp = http.post(&url).json(&body).send().await?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    match v["access_token"].as_str() {
        Some(t) if status.is_success() => Ok(t.to_owned()),
        _ => anyhow::bail!("matrix login for {user_id} failed: {status}: {}", v["error"].as_str().unwrap_or("")),
    }
}

/// Creates a Matrix user with a registration token (user-interactive auth), returning (user id, access token).
pub async fn register_user(
    http: &reqwest::Client,
    homeserver: &str,
    registration_token: &str,
    username: &str,
    password: &str,
) -> anyhow::Result<(String, String)> {
    let url = format!("{}/_matrix/client/v3/register", homeserver.trim_end_matches('/'));
    let mut body = serde_json::json!({
        "username": username, "password": password, "inhibit_login": false,
        "device_id": DEVICE_ID, "initial_device_display_name": "sieve",
    });
    // Up to three rounds: the initial probe, the registration token, and a dummy stage if the server asks for one.
    for _ in 0..3 {
        let resp = http.post(&url).json(&body).send().await?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            let (Some(user), Some(token)) = (v["user_id"].as_str(), v["access_token"].as_str()) else {
                anyhow::bail!("register response without user_id/access_token");
            };
            return Ok((user.to_owned(), token.to_owned()));
        }
        if status != reqwest::StatusCode::UNAUTHORIZED || v["session"].as_str().is_none() {
            anyhow::bail!("matrix registration failed: {status}: {}", v["error"].as_str().unwrap_or(""));
        }
        if let Some(err) = v["error"].as_str() {
            anyhow::bail!("matrix registration refused: {err}");
        }
        let done: Vec<&str> = v["completed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let session = v["session"].clone();
        body["auth"] = if !done.contains(&"m.login.registration_token") {
            serde_json::json!({"type": "m.login.registration_token", "token": registration_token, "session": session})
        } else {
            serde_json::json!({"type": "m.login.dummy", "session": session})
        };
    }
    anyhow::bail!("matrix registration did not complete")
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
            if sender == own_user || is_local_infrastructure(sender, own_user, prefixes) {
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

/// Messages the owner's own Matrix user sent in joined rooms: with double puppeting, what they typed on the phone
/// (and the replies sent from Sieve, which are stored already). Only `chat_id`, `external_id`, `text` and `sent_at`
/// are meaningful.
pub fn own_messages(sync: &Value, own_user: &str) -> Vec<IncomingMessage> {
    let mut out = Vec::new();
    let Some(rooms) = sync["rooms"]["join"].as_object() else { return out };
    for (room_id, room) in rooms {
        for ev in room["timeline"]["events"].as_array().into_iter().flatten() {
            if ev["type"] != "m.room.message" || ev["sender"] != own_user {
                continue;
            }
            let (Some(event_id), Some(text)) = (ev["event_id"].as_str(), message_text(&ev["content"], false)) else { continue };
            out.push(IncomingMessage {
                network: String::new(),
                external_id: event_id.to_owned(),
                chat_id: room_id.clone(),
                chat_name: None,
                sender_id: own_user.to_owned(),
                sender_name: None,
                text,
                sent_at: ev["origin_server_ts"].as_i64().unwrap_or(0),
            });
        }
    }
    out
}

/// The owner's own read receipts (public or private) in joined rooms: (room, event read up to, when, in ms). With
/// double puppeting the bridges send these when the owner reads a chat on the phone.
pub fn own_read_receipts(sync: &Value, own_user: &str) -> Vec<(String, String, i64)> {
    let mut out = Vec::new();
    let Some(rooms) = sync["rooms"]["join"].as_object() else { return out };
    for (room_id, room) in rooms {
        for ev in room["ephemeral"]["events"].as_array().into_iter().flatten().filter(|e| e["type"] == "m.receipt") {
            for (event_id, kinds) in ev["content"].as_object().into_iter().flatten() {
                for kind in ["m.read", "m.read.private"] {
                    if let Some(r) = kinds[kind].get(own_user) {
                        out.push((room_id.clone(), event_id.clone(), r["ts"].as_i64().unwrap_or(0)));
                    }
                }
            }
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
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(TokenRejected.into());
    }
    if !status.is_success() {
        anyhow::bail!("sync failed: {status}: {}", resp.text().await.unwrap_or_default());
    }
    Ok(resp.json().await?)
}

/// Main loop: generous per-room timeline so gaps (and backfill requests) are rare.
const MAIN_FILTER: &str = r#"{"room":{"timeline":{"limit":100}}}"#;

/// Runs until the homeserver rejects the access token (the caller signs in again and restarts it).
/// Other errors are logged and retried with exponential backoff (1 s → 60 s).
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
            Err(e) if e.downcast_ref::<TokenRejected>().is_some() => return,
            Err(e) => {
                tracing::warn!(error = %e, "matrix warm-up sync failed; retrying in {backoff}s");
                tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(60);
            }
        }
    }
    tracing::info!(user = %cfg.user_id, "matrix connector running");
    match store.forget_hub_notices(&cfg.user_id) {
        Ok(0) => {}
        Ok(n) => tracing::info!(removed = n, "removed notices from the hub's own users stored earlier"),
        Err(e) => tracing::warn!(error = %e, "could not remove the hub's old notices"),
    }

    loop {
        let since = store.kv_get(NEXT_BATCH_KEY).ok().flatten();
        let result = match sync_once(&http, &cfg, since.as_deref(), 30_000, Some(MAIN_FILTER)).await {
            Ok(v) => handle_sync(&http, &cfg, &store, &pipeline, &mut names, v).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => backoff = 1,
            Err(e) if e.downcast_ref::<TokenRejected>().is_some() => return,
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
    #[test]
    fn only_unencrypted_files_have_an_attachment() {
        let a = attachment(&serde_json::json!({"msgtype": "m.video", "body": "v.mp4", "url": "mxc://hs/v",
            "info": {"mimetype": "video/mp4", "thumbnail_url": "mxc://hs/t"}})).unwrap();
        assert_eq!((a.url.as_str(), a.thumbnail.as_deref(), a.mimetype.as_deref()), ("mxc://hs/v", Some("mxc://hs/t"), Some("video/mp4")));
        assert_eq!(attachment(&serde_json::json!({"msgtype": "m.image", "body": "a.jpg", "file": {"url": "mxc://hs/e"}})), None, "encrypted");
        assert_eq!(attachment(&serde_json::json!({"msgtype": "m.text", "body": "hi", "url": "mxc://hs/x"})), None);
        assert_eq!(attachment(&serde_json::json!({"msgtype": "m.image", "body": "a.jpg", "url": "https://evil.example/a.jpg"})), None);
    }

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
    fn the_homeservers_own_users_are_not_messages() {
        // Tuwunel's server bot announces new users in its admin room; other Sieve accounts live on the same server.
        let sync = serde_json::json!({"rooms": {"join": {"!admin:hs": {"timeline": {"events": [
            {"type": "m.room.message", "event_id": "$srv", "sender": "@conduit:hs", "origin_server_ts": 1, "content": {"msgtype": "m.text", "body": "New user registered"}},
            {"type": "m.room.message", "event_id": "$peer", "sender": "@sieve_2_x:hs", "origin_server_ts": 2, "content": {"msgtype": "m.text", "body": "hi"}},
            {"type": "m.room.message", "event_id": "$ghost", "sender": "@whatsapp_1:hs", "origin_server_ts": 3, "content": {"msgtype": "m.text", "body": "real"}},
            {"type": "m.room.message", "event_id": "$remote", "sender": "@friend:matrix.org", "origin_server_ts": 4, "content": {"msgtype": "m.text", "body": "also real"}}
        ]}}}}});
        let msgs = extract(&sync, "@me:hs", &default_prefixes(), &mut NameCache::default());
        let ids: Vec<_> = msgs.iter().map(|m| m.external_id.as_str()).collect();
        assert_eq!(ids, ["$ghost", "$remote"]);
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
        state_requests: Arc<std::sync::atomic::AtomicUsize>,
    }

    /// Room "!gap:hs" history, newest first: from=p1 -> [$e3, $e2] end=p2; from=p2 -> [$e1], no end.
    async fn fake_hs() -> FakeHs {
        use axum::extract::{Path, Query};
        use axum::routing::{get, post};
        let message_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let state_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mr = message_requests.clone();
        let j = joins.clone();
        let sr = state_requests.clone();
        let app = axum::Router::new()
            .route(
                "/_matrix/client/v3/rooms/{room}/state",
                get(move |Path(room): Path<String>| {
                    let sr = sr.clone();
                    async move {
                        sr.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        axum::Json(serde_json::json!([
                            {"type": "m.room.create", "state_key": "", "content": {}},
                            {"type": "m.bridge", "state_key": room, "content": {"com.beeper.room_type": "dm"}}
                        ]))
                    }
                }),
            )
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
        FakeHs { url, message_requests, joins, state_requests }
    }

    fn cfg(url: &str) -> MatrixConfig {
        MatrixConfig { homeserver: url.into(), user_id: "@me:hs".into(), access_token: "t".into(), prefixes: default_prefixes(), min_ts: 0 }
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
        Pipeline::new(Arc::new(crate::classifier::Fixed::new(Err(crate::classifier::ClassifyError::Disabled("x".into())))))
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

    /// Connecting backfills history (sometimes days of it). Only messages sent after the network was connected
    /// are filtered and shown; a later chat's first message is kept.
    #[tokio::test]
    async fn history_from_before_connecting_is_not_imported() {
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        store.note_connected("whatsapp", 5_000).unwrap();
        let sync = serde_json::json!({"next_batch": "nb", "rooms": {"join": {"!wa:hs": {"timeline": {"events": [
            wa_event("$old", 4_000), wa_event("$new", 6_000)
        ]}}}}});
        handle_sync(&reqwest::Client::new(), &cfg("http://127.0.0.1:1"), &store, &pipeline, &mut NameCache::default(), sync).await.unwrap();
        let texts: Vec<String> =
            store.list_messages(crate::model::Verdict::Shown, None, 50).unwrap().into_iter().map(|m| m.msg.text).collect();
        assert_eq!(texts, ["msg $new"]);
    }

    /// With double puppeting the bridges act as the owner's own Matrix user: reading a chat on the phone sends
    /// its read receipt, and messages typed on the phone come from the owner.
    #[tokio::test]
    async fn reading_on_the_phone_marks_the_chat_read_and_messages_typed_there_show_as_yours() {
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        let unread = || store.conversations(crate::model::View::Inbox, 10).unwrap()[0].unread;
        let mut names = NameCache::default();
        macro_rules! sync {
            ($v:expr) => {
                handle_sync(&reqwest::Client::new(), &cfg("http://127.0.0.1:1"), &store, &pipeline, &mut names, $v)
            };
        }
        let receipt = |event: &str, user: &str, kind: &str| {
            serde_json::json!({"type": "m.receipt", "content": {event: {kind: {user: {"ts": crate::model::now_ms()}}}}})
        };
        let mine = |id: &str, ts: i64| serde_json::json!({"type": "m.room.message", "event_id": id, "sender": "@me:hs",
            "origin_server_ts": ts, "content": {"msgtype": "m.text", "body": format!("mine {id}")}});

        sync!(serde_json::json!({"next_batch": "1", "rooms": {"join": {"!wa:hs": {"timeline": {"events": [
            wa_event("$a", 1), wa_event("$b", 2)]}}}}})).await.unwrap();
        assert_eq!(unread(), 2);

        sync!(serde_json::json!({"next_batch": "2", "rooms": {"join": {"!wa:hs": {
            "timeline": {"events": [mine("$phone", 3)]},
            "ephemeral": {"events": [receipt("$a", "@me:hs", "m.read"), receipt("$b", "@whatsapp_1:hs", "m.read")]}}}}}))
        .await
        .unwrap();
        assert_eq!(unread(), 1, "read up to $a on the phone; the contact's receipt is not the owner's");
        let last = store.conversations(crate::model::View::Inbox, 10).unwrap()[0].last.clone();
        assert_eq!((last.msg.text.as_str(), last.verdict), ("mine $phone", crate::model::Verdict::Sent), "typed on the phone");

        sync!(serde_json::json!({"next_batch": "3", "rooms": {"join": {"!wa:hs": {
            "ephemeral": {"events": [receipt("$phone", "@me:hs", "m.read.private")]}}}}}))
        .await
        .unwrap();
        assert_eq!(unread(), 0, "a receipt on the owner's own message reads everything before it");
        assert_eq!(store.conversations(crate::model::View::Inbox, 10).unwrap()[0].views, 1, "reading on the phone is a look at the chat (one visit)");

        store.record_sent("whatsapp", "!wa:hs", None, "$reply", "mine $reply").unwrap();
        sync!(serde_json::json!({"next_batch": "4", "rooms": {"join": {"!wa:hs": {"timeline": {"events": [mine("$reply", 4)]}}}}}))
            .await
            .unwrap();
        let sent = store.list_messages(crate::model::Verdict::Sent, None, 10).unwrap();
        assert_eq!(sent.iter().map(|m| m.msg.text.as_str()).collect::<Vec<_>>(), ["mine $reply", "mine $phone"], "a reply sent from Sieve is stored once");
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


    #[tokio::test]
    async fn history_from_before_connecting_is_skipped() {
        let hs = fake_hs().await;
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        let sync = serde_json::json!({"next_batch": "nb2", "rooms": {"join": {"!gap:hs": {"timeline": {
            "limited": true, "prev_batch": "p1", "events": [wa_event("$e4", 4)]}}}}});
        let c = MatrixConfig { min_ts: 3, ..cfg(&hs.url) };
        handle_sync(&reqwest::Client::new(), &c, &store, &pipeline, &mut NameCache::default(), sync).await.unwrap();
        let texts: Vec<String> =
            store.list_messages(crate::model::Verdict::Shown, None, 50).unwrap().into_iter().rev().map(|m| m.msg.text).collect();
        assert_eq!(texts, ["msg $e3", "msg $e4"], "messages sent before the account connected stay out");
        assert_eq!(store.kv_get("matrix.next_batch").unwrap().as_deref(), Some("nb2"));
    }

    #[tokio::test]
    async fn a_rooms_kind_is_asked_for_once_when_the_sync_did_not_say() {
        let hs = fake_hs().await;
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        let sync = || serde_json::json!({"next_batch": "nb", "rooms": {"join": {"!old:hs": {"timeline": {"events": [
            {"type": "m.room.name", "state_key": "", "sender": "@whatsappbot:hs", "content": {"name": "Mama"}},
            {"type": "m.room.member", "state_key": "@whatsapp_1:hs", "sender": "@whatsapp_1:hs", "content": {"membership": "join", "displayname": "Mum"}},
            wa_event("$k1", 1)]}}}}});
        let mut names = NameCache::default();
        handle_sync(&reqwest::Client::new(), &cfg(&hs.url), &store, &pipeline, &mut names, sync()).await.unwrap();
        assert!(!store.is_group("whatsapp", "!old:hs").unwrap(), "named apart from its sender, but the bridge says direct");
        handle_sync(&reqwest::Client::new(), &cfg(&hs.url), &store, &pipeline, &mut names, sync()).await.unwrap();
        assert_eq!(hs.state_requests.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn bridged_rooms_become_chats() {
        let store = Store::open_memory().unwrap();
        let pipeline = pipeline_for(&store);
        let member = |who: &str, name: &str| serde_json::json!({"type": "m.room.member", "state_key": who, "sender": who,
            "content": {"membership": "join", "displayname": name}});
        let sync = serde_json::json!({"next_batch": "nb", "rooms": {"join": {
            "!fam:hs": {"state": {"events": [
                {"type": "m.room.name", "state_key": "", "sender": "@whatsappbot:hs", "content": {"name": "Family"}},
                {"type": "m.bridge", "state_key": "x", "sender": "@whatsappbot:hs", "content": {"protocol": {"id": "whatsapp"}}},
                member("@whatsapp_49:hs", "Mum"), member("@me:hs", "me")]}},
            "!tg:hs": {"timeline": {"events": [member("@telegram_7:hs", "Ann"),
                {"type": "uk.half-shot.bridge", "state_key": "y", "sender": "@telegrambot:hs", "content": {"com.beeper.room_type": "dm"}}]}},
            "!mgmt:hs": {"state": {"events": [member("@whatsappbot:hs", "WhatsApp bridge bot")]}},
            "!plain:hs": {"state": {"events": [member("@friend:matrix.org", "Friend")]}}
        }}});
        handle_sync(&reqwest::Client::new(), &cfg("http://127.0.0.1:1"), &store, &pipeline, &mut NameCache::default(), sync).await.unwrap();
        let mut chats: Vec<(String, String, Option<String>)> =
            store.list_chats().unwrap().into_iter().map(|c| (c.network, c.chat_id, c.name)).collect();
        chats.sort();
        assert_eq!(chats, [
            ("telegram".to_owned(), "!tg:hs".to_owned(), None),
            ("whatsapp".to_owned(), "!fam:hs".to_owned(), Some("Family".to_owned())),
        ], "only rooms with a bridged contact are chats");
        assert!(store.is_group("whatsapp", "!fam:hs").unwrap(), "the bridge says it is not a direct chat");
        assert!(!store.is_group("telegram", "!tg:hs").unwrap(), "the bridge says it is a direct chat");
    }

    #[tokio::test]
    async fn register_user_completes_token_flow() {
        use axum::routing::post;
        let app = axum::Router::new().route(
            "/_matrix/client/v3/register",
            post(|axum::Json(body): axum::Json<Value>| async move {
                use axum::response::IntoResponse;
                assert_eq!((body["username"].as_str(), body["password"].as_str()), (Some("sieve_1_ab"), Some("pw")));
                match body["auth"]["type"].as_str() {
                    None => (axum::http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({
                        "session": "s1", "flows": [{"stages": ["m.login.registration_token"]}], "params": {}}))).into_response(),
                    Some("m.login.registration_token") if body["auth"]["token"] == "regtok" && body["auth"]["session"] == "s1" =>
                        axum::Json(serde_json::json!({"user_id": "@sieve_1_ab:hs", "access_token": "at", "device_id": "D"})).into_response(),
                    _ => (axum::http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({
                        "errcode": "M_FORBIDDEN", "error": "bad token", "session": "s1",
                        "flows": [{"stages": ["m.login.registration_token"]}]}))).into_response(),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let (user, token) = register_user(&http, &url, "regtok", "sieve_1_ab", "pw").await.unwrap();
        assert_eq!((user.as_str(), token.as_str()), ("@sieve_1_ab:hs", "at"));
        let err = register_user(&http, &url, "wrong", "sieve_1_ab", "pw").await.unwrap_err().to_string();
        assert!(err.contains("bad token"), "{err}");
    }

    #[test]
    fn matrix_password_is_derived_from_the_key_and_user() {
        const K: &str = "0123456789abcdef0123456789abcdef";
        let p = derive_password(K, "sieve_1_ab");
        assert_eq!(p, derive_password(K, "sieve_1_ab"), "same input, same password (nothing to store)");
        assert_eq!((p.len(), p.chars().all(|c| c.is_ascii_hexdigit())), (64, true));
        assert_ne!(p, derive_password(K, "sieve_2_ab"));
        assert_ne!(p, derive_password("fedcba9876543210fedcba9876543210", "sieve_1_ab"));
    }

    async fn serve_router(app: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn login_user_signs_in_with_the_password_on_one_device() {
        use axum::response::IntoResponse;
        let app = axum::Router::new().route(
            "/_matrix/client/v3/login",
            axum::routing::post(|axum::Json(b): axum::Json<Value>| async move {
                let ok = b["type"] == "m.login.password"
                    && b["identifier"]["type"] == "m.id.user"
                    && b["identifier"]["user"] == "@sieve_1_ab:hs"
                    && b["device_id"] == "SIEVE";
                if ok && b["password"] == "pw" {
                    axum::Json(serde_json::json!({"user_id": "@sieve_1_ab:hs", "access_token": "fresh", "device_id": "SIEVE"})).into_response()
                } else {
                    (axum::http::StatusCode::FORBIDDEN, axum::Json(serde_json::json!({"errcode": "M_FORBIDDEN", "error": "Invalid password"})))
                        .into_response()
                }
            }),
        );
        let url = serve_router(app).await;
        let http = reqwest::Client::new();
        assert_eq!(login_user(&http, &url, "@sieve_1_ab:hs", "pw").await.unwrap(), "fresh");
        let err = login_user(&http, &url, "@sieve_1_ab:hs", "nope").await.unwrap_err().to_string();
        assert!(err.contains("Invalid password"), "{err}");
    }

    #[tokio::test]
    async fn rejected_access_token_is_reported_as_such() {
        let app = axum::Router::new().route(
            "/_matrix/client/v3/sync",
            axum::routing::get(|| async {
                (axum::http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({"errcode": "M_UNKNOWN_TOKEN", "error": "gone"})))
            }),
        );
        let url = serve_router(app).await;
        let err = sync_once(&reqwest::Client::new(), &cfg(&url), None, 0, None).await.unwrap_err();
        assert!(err.downcast_ref::<TokenRejected>().is_some(), "{err}");
    }
}
