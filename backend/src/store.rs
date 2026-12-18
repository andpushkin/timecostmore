//! SQLite persistence. Single owner, low write rate: one connection behind a mutex.

use crate::model::*;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS seen (
    network TEXT NOT NULL, external_id TEXT NOT NULL,
    PRIMARY KEY (network, external_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    network TEXT NOT NULL, external_id TEXT NOT NULL,
    chat_id TEXT NOT NULL, chat_name TEXT,
    sender_id TEXT NOT NULL, sender_name TEXT,
    text TEXT NOT NULL, sent_at INTEGER NOT NULL,
    verdict TEXT NOT NULL, policy TEXT NOT NULL,
    ai_status TEXT NOT NULL, ai_reason TEXT,
    received_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_verdict_id ON messages (verdict, id DESC);
CREATE TABLE IF NOT EXISTS senders (
    network TEXT NOT NULL, sender_id TEXT NOT NULL,
    display_name TEXT, last_seen INTEGER NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    blocked_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (network, sender_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS rules (
    scope TEXT NOT NULL, network TEXT NOT NULL, key TEXT NOT NULL,
    policy TEXT NOT NULL, label TEXT,
    PRIMARY KEY (scope, network, key)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
"#;

const SETTINGS_KEY: &str = "settings";

fn parse<T: std::str::FromStr<Err = String>>(idx: usize, s: String) -> rusqlite::Result<T> {
    s.parse().map_err(|e: String| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.into())
    })
}

fn row_to_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessage> {
    Ok(StoredMessage {
        id: r.get(0)?,
        msg: IncomingMessage {
            network: r.get(1)?,
            external_id: r.get(2)?,
            chat_id: r.get(3)?,
            chat_name: r.get(4)?,
            sender_id: r.get(5)?,
            sender_name: r.get(6)?,
            text: r.get(7)?,
            sent_at: r.get(8)?,
        },
        verdict: parse(9, r.get(9)?)?,
        policy: parse(10, r.get(10)?)?,
        ai_status: parse(11, r.get(11)?)?,
        ai_reason: r.get(12)?,
        received_at: r.get(13)?,
    })
}

const MESSAGE_COLS: &str = "id, network, external_id, chat_id, chat_name, sender_id, sender_name, text, sent_at, verdict, policy, ai_status, ai_reason, received_at";

fn insert_message(
    conn: &Connection,
    m: &IncomingMessage,
    verdict: Verdict,
    policy: Policy,
    ai_status: AiStatus,
    ai_reason: Option<&str>,
) -> anyhow::Result<StoredMessage> {
    let received_at = now_ms();
    conn.execute(
        "INSERT INTO messages (network, external_id, chat_id, chat_name, sender_id, sender_name, text, sent_at, verdict, policy, ai_status, ai_reason, received_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        rusqlite::params![
            m.network, m.external_id, m.chat_id, m.chat_name, m.sender_id, m.sender_name, m.text, m.sent_at,
            verdict.as_str(), policy.as_str(), ai_status.as_str(), ai_reason, received_at
        ],
    )?;
    Ok(StoredMessage {
        id: conn.last_insert_rowid(),
        msg: m.clone(),
        verdict,
        policy,
        ai_status,
        ai_reason: ai_reason.map(str::to_owned),
        received_at,
    })
}

fn touch_sender(conn: &Connection, m: &IncomingMessage, blocked: bool) -> anyhow::Result<()> {
    let (msg_inc, blk_inc) = if blocked { (0, 1) } else { (1, 0) };
    conn.execute(
        "INSERT INTO senders (network, sender_id, display_name, last_seen, message_count, blocked_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (network, sender_id) DO UPDATE SET
           display_name = COALESCE(excluded.display_name, senders.display_name),
           last_seen = excluded.last_seen,
           message_count = senders.message_count + excluded.message_count,
           blocked_count = senders.blocked_count + excluded.blocked_count",
        rusqlite::params![m.network, m.sender_id, m.sender_name, now_ms(), msg_inc, blk_inc],
    )?;
    Ok(())
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock can't leave SQLite inconsistent; keep serving.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_seen(&self, network: &str, external_id: &str) -> anyhow::Result<bool> {
        use rusqlite::OptionalExtension;
        let hit: Option<i64> = self
            .lock()
            .query_row("SELECT 1 FROM seen WHERE network = ?1 AND external_id = ?2", (network, external_id), |r| r.get(0))
            .optional()?;
        Ok(hit.is_some())
    }

    /// Atomically: mark seen, update sender counters, store the message (unless blocked).
    /// Returns `Duplicate` without changing anything if the message was already committed.
    pub fn commit(&self, m: &IncomingMessage, c: Commit) -> anyhow::Result<Outcome> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let fresh = tx.execute(
            "INSERT OR IGNORE INTO seen (network, external_id) VALUES (?1, ?2)",
            (&m.network, &m.external_id),
        )?;
        if fresh == 0 {
            return Ok(Outcome::Duplicate); // tx dropped = rolled back (nothing written)
        }
        let out = match c {
            Commit::Blocked => {
                touch_sender(&tx, m, true)?;
                Outcome::Blocked
            }
            Commit::Message { verdict, policy, ai_status, ai_reason } => {
                touch_sender(&tx, m, false)?;
                Outcome::Stored(insert_message(&tx, m, verdict, policy, ai_status, ai_reason.as_deref())?)
            }
        };
        tx.commit()?;
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn insert_message(
        &self,
        m: &IncomingMessage,
        verdict: Verdict,
        policy: Policy,
        ai_status: AiStatus,
        ai_reason: Option<&str>,
    ) -> anyhow::Result<StoredMessage> {
        insert_message(&self.lock(), m, verdict, policy, ai_status, ai_reason)
    }

    #[cfg(test)]
    pub(crate) fn exec_for_test(&self, sql: &str) {
        self.lock().execute_batch(sql).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn touch_sender(&self, m: &IncomingMessage, blocked: bool) -> anyhow::Result<()> {
        touch_sender(&self.lock(), m, blocked)
    }

    /// Moves a message to the inbox (owner overrode the AI). None if no such message.
    pub fn show_message(&self, id: i64) -> anyhow::Result<Option<StoredMessage>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        conn.execute("UPDATE messages SET verdict = 'shown' WHERE id = ?1", [id])?;
        Ok(conn
            .query_row(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE id = ?1"), [id], row_to_message)
            .optional()?)
    }

    /// Newest first; `before` is an exclusive upper bound on id.
    pub fn list_messages(&self, view: Verdict, before: Option<i64>, limit: u32) -> anyhow::Result<Vec<StoredMessage>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {MESSAGE_COLS} FROM messages WHERE verdict = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map((view.as_str(), before.unwrap_or(i64::MAX), limit), row_to_message)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn list_senders(&self) -> anyhow::Result<Vec<Sender>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT network, sender_id, display_name, last_seen, message_count, blocked_count FROM senders ORDER BY last_seen DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Sender {
                network: r.get(0)?,
                sender_id: r.get(1)?,
                display_name: r.get(2)?,
                last_seen: r.get(3)?,
                message_count: r.get(4)?,
                blocked_count: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_rule(&self, r: &Rule) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO rules (scope, network, key, policy, label) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (scope, network, key) DO UPDATE SET policy = excluded.policy, label = excluded.label",
            (r.scope.as_str(), &r.network, &r.key, r.policy.as_str(), &r.label),
        )?;
        Ok(())
    }

    pub fn delete_rule(&self, scope: Scope, network: &str, key: &str) -> anyhow::Result<bool> {
        let n = self.lock().execute(
            "DELETE FROM rules WHERE scope = ?1 AND network = ?2 AND key = ?3",
            (scope.as_str(), network, key),
        )?;
        Ok(n > 0)
    }

    pub fn list_rules(&self) -> anyhow::Result<Vec<Rule>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached("SELECT scope, network, key, policy, label FROM rules ORDER BY network, scope, key")?;
        let rows = stmt.query_map([], |r| {
            Ok(Rule {
                scope: parse(0, r.get(0)?)?,
                network: r.get(1)?,
                key: r.get(2)?,
                policy: parse(3, r.get(3)?)?,
                label: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn rule_policy(&self, scope: Scope, network: &str, key: &str) -> anyhow::Result<Option<Policy>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        let p: Option<String> = conn
            .query_row(
                "SELECT policy FROM rules WHERE scope = ?1 AND network = ?2 AND key = ?3",
                (scope.as_str(), network, key),
                |r| r.get(0),
            )
            .optional()?;
        p.map(|s| s.parse().map_err(anyhow::Error::msg)).transpose()
    }

    pub fn settings(&self) -> anyhow::Result<Settings> {
        match self.kv_get(SETTINGS_KEY)? {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(Settings::default()),
        }
    }

    pub fn put_settings(&self, s: &Settings) -> anyhow::Result<()> {
        self.kv_set(SETTINGS_KEY, &serde_json::to_string(s)?)
    }

    pub fn kv_get(&self, key: &str) -> anyhow::Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.lock().query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn kv_set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (key, value),
        )?;
        Ok(())
    }

    /// Deletes hidden messages received before `cutoff_ms`. Shown messages are kept.
    pub fn purge_hidden_older_than(&self, cutoff_ms: i64) -> anyhow::Result<usize> {
        Ok(self.lock().execute(
            "DELETE FROM messages WHERE verdict = 'hidden' AND received_at < ?1",
            [cutoff_ms],
        )?)
    }
}

#[cfg(test)]
pub(crate) fn msg(network: &str, ext: &str, chat: &str, sender: &str, text: &str) -> IncomingMessage {
    IncomingMessage {
        network: network.into(),
        external_id: ext.into(),
        chat_id: chat.into(),
        chat_name: None,
        sender_id: sender.into(),
        sender_name: Some(format!("Name {sender}")),
        text: text.into(),
        sent_at: 1_700_000_000_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(scope: Scope, key: &str, policy: Policy) -> Rule {
        Rule { scope, network: "whatsapp".into(), key: key.into(), policy, label: None }
    }

    #[test]
    fn commit_dedupes_and_counts_once() {
        let s = Store::open_memory().unwrap();
        let m = msg("whatsapp", "e1", "c", "a", "hi");
        assert!(!s.is_seen("whatsapp", "e1").unwrap());
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None };
        assert!(matches!(s.commit(&m, c.clone()).unwrap(), Outcome::Stored(_)));
        assert!(s.is_seen("whatsapp", "e1").unwrap());
        assert!(!s.is_seen("telegram", "e1").unwrap(), "dedupe is per network");
        assert_eq!(s.commit(&m, c).unwrap(), Outcome::Duplicate);
        assert_eq!(s.commit(&m, Commit::Blocked).unwrap(), Outcome::Duplicate);
        assert_eq!(s.list_senders().unwrap()[0].message_count, 1);
        assert_eq!(s.list_messages(Verdict::Shown, None, 50).unwrap().len(), 1);
        let b = msg("whatsapp", "e2", "c", "spam", "x");
        assert_eq!(s.commit(&b, Commit::Blocked).unwrap(), Outcome::Blocked);
        assert!(s.is_seen("whatsapp", "e2").unwrap());
    }

    #[test]
    fn failed_commit_leaves_no_seen_marker() {
        let s = Store::open_memory().unwrap();
        s.lock().execute_batch("DROP TABLE messages").unwrap();
        let m = msg("whatsapp", "e1", "c", "a", "hi");
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None };
        assert!(s.commit(&m, c).is_err());
        assert!(!s.is_seen("whatsapp", "e1").unwrap(), "retry must not be treated as duplicate");
        assert!(s.list_senders().unwrap().is_empty(), "sender count rolled back too");
    }

    #[test]
    fn rules_roundtrip_and_override() {
        let s = Store::open_memory().unwrap();
        s.upsert_rule(&rule(Scope::Sender, "alice", Policy::Block)).unwrap();
        s.upsert_rule(&rule(Scope::Sender, "alice", Policy::Allow)).unwrap();
        assert_eq!(s.list_rules().unwrap().len(), 1);
        assert_eq!(s.rule_policy(Scope::Sender, "whatsapp", "alice").unwrap(), Some(Policy::Allow));
        assert_eq!(s.rule_policy(Scope::Chat, "whatsapp", "alice").unwrap(), None, "scope is part of key");
        assert!(s.delete_rule(Scope::Sender, "whatsapp", "alice").unwrap());
        assert!(!s.delete_rule(Scope::Sender, "whatsapp", "alice").unwrap());
        assert_eq!(s.rule_policy(Scope::Sender, "whatsapp", "alice").unwrap(), None);
    }

    #[test]
    fn settings_default_is_ai() {
        let s = Store::open_memory().unwrap();
        assert_eq!(s.settings().unwrap(), Settings { default_policy: Policy::Ai, ai_instructions: String::new() });
        let new = Settings { default_policy: Policy::Allow, ai_instructions: "only urgent".into() };
        s.put_settings(&new).unwrap();
        assert_eq!(s.settings().unwrap(), new);
    }

    #[test]
    fn messages_paged_newest_first() {
        let s = Store::open_memory().unwrap();
        for i in 1..=3 {
            s.insert_message(&msg("whatsapp", &format!("e{i}"), "c", "a", "hi"), Verdict::Shown, Policy::Allow, AiStatus::None, None)
                .unwrap();
        }
        let h = s
            .insert_message(&msg("whatsapp", "e4", "c", "a", "promo"), Verdict::Hidden, Policy::Ai, AiStatus::Ok, Some("promo"))
            .unwrap();
        assert_eq!(h.ai_reason.as_deref(), Some("promo"));
        let ids: Vec<i64> = s.list_messages(Verdict::Shown, None, 2).unwrap().iter().map(|m| m.id).collect();
        assert_eq!(ids, vec![3, 2]);
        let ids: Vec<i64> = s.list_messages(Verdict::Shown, Some(2), 50).unwrap().iter().map(|m| m.id).collect();
        assert_eq!(ids, vec![1]);
        let hidden = s.list_messages(Verdict::Hidden, None, 50).unwrap();
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].msg.text, "promo");
        assert_eq!(hidden[0].ai_status, AiStatus::Ok);
    }

    #[test]
    fn blocked_sender_counted() {
        let s = Store::open_memory().unwrap();
        let m = msg("telegram", "e1", "c", "spam", "buy");
        s.touch_sender(&m, true).unwrap();
        s.touch_sender(&m, true).unwrap();
        s.touch_sender(&msg("telegram", "e2", "c", "bob", "hey"), false).unwrap();
        let senders = s.list_senders().unwrap();
        let spam = senders.iter().find(|x| x.sender_id == "spam").unwrap();
        assert_eq!((spam.blocked_count, spam.message_count), (2, 0));
        assert_eq!(spam.display_name.as_deref(), Some("Name spam"));
        let bob = senders.iter().find(|x| x.sender_id == "bob").unwrap();
        assert_eq!((bob.blocked_count, bob.message_count), (0, 1));
    }

    #[test]
    fn purge_hidden() {
        let s = Store::open_memory().unwrap();
        s.insert_message(&msg("w", "1", "c", "a", "x"), Verdict::Hidden, Policy::Ai, AiStatus::Ok, None).unwrap();
        s.insert_message(&msg("w", "2", "c", "a", "y"), Verdict::Shown, Policy::Ai, AiStatus::Ok, None).unwrap();
        assert_eq!(s.purge_hidden_older_than(now_ms() + 1000).unwrap(), 1);
        assert_eq!(s.list_messages(Verdict::Shown, None, 50).unwrap().len(), 1);
        assert_eq!(s.list_messages(Verdict::Hidden, None, 50).unwrap().len(), 0);
    }

    #[test]
    fn kv_roundtrip() {
        let s = Store::open_memory().unwrap();
        assert_eq!(s.kv_get("k").unwrap(), None);
        s.kv_set("k", "v1").unwrap();
        s.kv_set("k", "v2").unwrap();
        assert_eq!(s.kv_get("k").unwrap().as_deref(), Some("v2"));
    }
}
