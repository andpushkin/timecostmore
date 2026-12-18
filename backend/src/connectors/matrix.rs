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

/// Text for the inbox, or None for events we deliberately skip.
fn message_text(content: &Value) -> Option<String> {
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
        // m.notice = bridge bot status chatter.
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
            let Some(text) = message_text(&ev["content"]) else { continue };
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

/// Runs forever. Errors are logged and retried with exponential backoff (1 s → 60 s).
pub async fn run(cfg: MatrixConfig, store: Store, pipeline: Arc<Pipeline>) {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .expect("reqwest client builds");
    let mut names = NameCache::default();
    let mut backoff = 1u64;

    // Warm-up: learn names (lost on restart) and, on first ever run, skip the backlog.
    let mut since = loop {
        match sync_once(&http, &cfg, None, 0, Some(WARMUP_FILTER)).await {
            Ok(v) => {
                extract(&v, &cfg.user_id, &cfg.prefixes, &mut names);
                let fresh = v["next_batch"].as_str().map(str::to_owned);
                let stored = store.kv_get(NEXT_BATCH_KEY).ok().flatten();
                break stored.or(fresh);
            }
            Err(e) => {
                tracing::warn!(error = %e, "matrix warm-up sync failed; retrying in {backoff}s");
                tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(60);
            }
        }
    };
    tracing::info!(user = %cfg.user_id, "matrix connector running");

    loop {
        match sync_once(&http, &cfg, since.as_deref(), 30_000, None).await {
            Ok(v) => {
                backoff = 1;
                for m in extract(&v, &cfg.user_id, &cfg.prefixes, &mut names) {
                    if let Err(e) = pipeline.process(m).await {
                        tracing::error!(error = %e, "pipeline failed for matrix message");
                    }
                }
                if let Some(next) = v["next_batch"].as_str() {
                    if let Err(e) = store.kv_set(NEXT_BATCH_KEY, next) {
                        tracing::error!(error = %e, "could not persist matrix sync token");
                    }
                    since = Some(next.to_owned());
                }
            }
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
        assert_eq!(msgs.len(), 6, "t1, img, cap, bob, tg1, m1");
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
}
