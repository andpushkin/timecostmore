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
    /// Received messages newer than the last one read (always 0 for the hidden folder).
    pub unread: i64,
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
str_enum!(AiStatus { None => "none", Ok => "ok", Unavailable => "unavailable" });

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
    Message { verdict: Verdict, policy: Policy, ai_status: AiStatus, ai_reason: Option<String> },
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
