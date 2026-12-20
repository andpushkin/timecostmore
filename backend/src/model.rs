//! Core data types shared by connectors, pipeline, store and API.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// What happens to messages from a sender or chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// Show immediately.
    Allow,
    /// Let the AI classifier decide show/hide.
    Ai,
    /// Drop; keep only a counter.
    Block,
}

/// Whether a rule targets one sender or a whole chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Sender,
    Chat,
}

/// A conversation (direct chat, group or channel) on a network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub network: String,
    pub chat_id: String,
    pub name: Option<String>,
    pub last_seen: i64,
    pub message_count: i64,
}

/// One chat as a conversation: its latest message, how many messages it has, and how many are unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conversation {
    pub network: String,
    pub chat_id: String,
    pub chat_name: Option<String>,
    pub last: StoredMessage,
    pub count: i64,
    /// Of those, how many the AI or a rule hid.
    pub hidden: i64,
    /// Received messages newer than the last one read (always 0 for the hidden folder).
    pub unread: i64,
    /// How many times the owner looked at the chat in the last week (it ranks the list).
    pub views: i64,
    /// A group or channel (more than one other person writes), not a direct chat.
    pub group: bool,
    /// 0: the AI checks each message; 1, 2 or 4: it summarizes the chat that often instead.
    pub digest_hours: u8,
    pub notify: Notify,
    /// The latest summary, if any.
    pub digest: Option<Digest>,
}

/// How pressing something is, as the AI judges it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    #[default]
    Low,
    Medium,
    High,
}

/// When a chat may notify: every message, from an urgency level up, or never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Notify {
    All,
    Medium,
    High,
    Never,
}

impl Notify {
    /// Whether something of this urgency notifies. Messages the AI didn't rate count as medium.
    pub fn allows(self, urgency: Option<Urgency>) -> bool {
        let u = urgency.unwrap_or(Urgency::Medium);
        match self {
            Notify::All => true,
            Notify::Medium => u >= Urgency::Medium,
            Notify::High => u == Urgency::High,
            Notify::Never => false,
        }
    }
}

/// How the AI treats one chat, and when it may notify. Defaults depend on whether it is a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSettings {
    pub network: String,
    pub chat_id: String,
    /// Set by the server (ignored when saving).
    #[serde(default)]
    pub group: bool,
    /// 0: check each message; 1, 2 or 4: summarize that often.
    pub digest_hours: u8,
    pub notify: Notify,
}

pub const DIGEST_HOURS: [u8; 4] = [0, 1, 2, 4];

impl ChatSettings {
    pub fn defaults(network: &str, chat_id: &str, group: bool) -> Self {
        let (digest_hours, notify) = if group { (4, Notify::High) } else { (0, Notify::All) };
        Self { network: network.into(), chat_id: chat_id.into(), group, digest_hours, notify }
    }
}

/// The AI's summary of a stretch of a group chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Digest {
    pub id: i64,
    pub network: String,
    pub chat_id: String,
    pub summary: String,
    pub urgency: Urgency,
    /// The oldest and newest message it covers, and how many it covers.
    pub from_id: i64,
    pub to_id: i64,
    pub count: i64,
    pub created_at: i64,
}

/// Which messages a list shows: the inbox (shown, plus what the owner sent), the hidden ones, or all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Inbox,
    Hidden,
    All,
}

/// Final placement of a stored message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Shown,
    Hidden,
    /// Written by the owner from Sieve (a reply), not received.
    Sent,
}

/// Whether the AI was consulted and how it went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiStatus {
    None,
    Ok,
    Unavailable,
    /// In a chat the AI summarizes now and then instead of checking each message.
    Digest,
}

macro_rules! str_enum {
    ($t:ty { $($v:ident => $s:literal),+ $(,)? }) => {
        impl $t {
            pub fn as_str(&self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }
        }
        impl FromStr for $t {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s { $($s => Ok(Self::$v),)+ other => Err(format!("invalid {}: {other}", stringify!($t))) }
            }
        }
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

str_enum!(Policy { Allow => "allow", Ai => "ai", Block => "block" });
str_enum!(Scope { Sender => "sender", Chat => "chat" });
str_enum!(Verdict { Shown => "shown", Hidden => "hidden", Sent => "sent" });
str_enum!(AiStatus { None => "none", Ok => "ok", Unavailable => "unavailable", Digest => "digest" });
str_enum!(Urgency { Low => "low", Medium => "medium", High => "high" });
str_enum!(Notify { All => "all", Medium => "medium", High => "high", Never => "never" });

/// A message as produced by any connector, before filtering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingMessage {
    /// e.g. "whatsapp", "telegram", "signal".
    pub network: String,
    /// Network-unique message id (used for de-duplication).
    pub external_id: String,
    pub chat_id: String,
    #[serde(default)]
    pub chat_name: Option<String>,
    pub sender_id: String,
    #[serde(default)]
    pub sender_name: Option<String>,
    pub text: String,
    /// Unix epoch milliseconds.
    pub sent_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub scope: Scope,
    pub network: String,
    /// sender_id or chat_id depending on `scope`.
    pub key: String,
    pub policy: Policy,
    #[serde(default)]
    pub label: Option<String>,
}

/// The owner's own AI prompt for one sender or one chat; the AI gets it after the account's prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    pub scope: Scope,
    pub network: String,
    /// sender_id or chat_id depending on `scope`.
    pub key: String,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: i64,
    #[serde(flatten)]
    pub msg: IncomingMessage,
    pub verdict: Verdict,
    pub policy: Policy,
    pub ai_status: AiStatus,
    pub ai_reason: Option<String>,
    /// Unix epoch milliseconds.
    pub received_at: i64,
    /// How pressing the AI found it (none when the AI didn't decide).
    pub urgency: Option<Urgency>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub network: String,
    pub sender_id: String,
    pub display_name: Option<String>,
    pub last_seen: i64,
    pub message_count: i64,
    pub blocked_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub default_policy: Policy,
    /// Free-text instructions for the AI filter, written by the owner.
    pub ai_instructions: String,
    /// How many earlier messages of the chat the AI sees with a new one (0 = none).
    #[serde(default = "default_ai_context")]
    pub ai_context: u8,
}

pub const MAX_AI_CONTEXT: u8 = 10;

fn default_ai_context() -> u8 {
    3
}

impl Default for Settings {
    fn default() -> Self {
        Self { default_policy: Policy::Ai, ai_instructions: String::new(), ai_context: default_ai_context() }
    }
}

/// Result of processing one incoming message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Duplicate,
    Blocked,
    Stored(StoredMessage),
}

impl Outcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Outcome::Duplicate => "duplicate",
            Outcome::Blocked => "blocked",
            Outcome::Stored(_) => "stored",
        }
    }
}

/// What to persist for a message once its fate is decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commit {
    Blocked,
    Message { verdict: Verdict, policy: Policy, ai_status: AiStatus, ai_reason: Option<String>, urgency: Option<Urgency> },
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A guess from one message: the chat has a name of its own, not its sender's, so it is a group.
pub fn looks_like_group(m: &IncomingMessage) -> bool {
    m.chat_name.as_deref().is_some_and(|c| c != m.sender_name.as_deref().unwrap_or(&m.sender_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_named_apart_from_its_sender_looks_like_a_group() {
        let m = |chat: Option<&str>, sender: Option<&str>| IncomingMessage {
            network: "w".into(), external_id: "e".into(), chat_id: "c".into(), chat_name: chat.map(Into::into),
            sender_id: "s".into(), sender_name: sender.map(Into::into), text: "t".into(), sent_at: 0,
        };
        assert!(looks_like_group(&m(Some("Family"), Some("Mum"))));
        assert!(!looks_like_group(&m(Some("Mum"), Some("Mum"))));
        assert!(!looks_like_group(&m(None, Some("Mum"))));
        assert!(!looks_like_group(&m(Some("s"), None)));
    }

    #[test]
    fn notify_levels() {
        assert!(Notify::All.allows(Some(Urgency::Low)));
        assert!(!Notify::Medium.allows(Some(Urgency::Low)) && Notify::Medium.allows(None));
        assert!(Notify::High.allows(Some(Urgency::High)) && !Notify::High.allows(None));
        assert!(!Notify::Never.allows(Some(Urgency::High)));
    }
}
