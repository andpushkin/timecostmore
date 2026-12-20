//! SQLite persistence. Many accounts, low write rate: one connection behind a mutex.
//!
//! [`Db`] is the shared database; [`Store`] is a handle scoped to one account, and every
//! query it runs is restricted to that account.

use crate::model::*;
use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

/// One account's view of the database.
#[derive(Clone)]
pub struct Store {
    db: Db,
    account: i64,
}

const SCHEMA_VERSION: i64 = 3;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS accounts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    email TEXT UNIQUE COLLATE NOCASE,
    password_hash TEXT,
    google_sub TEXT UNIQUE,
    name TEXT,
    created_at INTEGER NOT NULL,
    -- No Matrix password or access token is stored: the password is derived from SIEVE_SECRET_KEY,
    -- the access token lives in memory only.
    matrix_user_id TEXT,
    matrix_created_at INTEGER,
    -- The super account (schema v3).
    admin INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY, account_id INTEGER NOT NULL,
    created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
    -- Set when the super account opened this account read-only (schema v3).
    viewer_id INTEGER
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS sessions_account ON sessions (account_id);
CREATE TABLE IF NOT EXISTS ingest_tokens (
    token_hash TEXT PRIMARY KEY, account_id INTEGER NOT NULL UNIQUE, created_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS seen (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, external_id TEXT NOT NULL,
    PRIMARY KEY (account_id, network, external_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL,
    network TEXT NOT NULL, external_id TEXT NOT NULL,
    chat_id TEXT NOT NULL, chat_name TEXT,
    sender_id TEXT NOT NULL, sender_name TEXT,
    text TEXT NOT NULL, sent_at INTEGER NOT NULL,
    verdict TEXT NOT NULL, policy TEXT NOT NULL,
    ai_status TEXT NOT NULL, ai_reason TEXT,
    received_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_account_verdict_id ON messages (account_id, verdict, id DESC);
CREATE INDEX IF NOT EXISTS messages_verdict_received ON messages (verdict, received_at);
CREATE INDEX IF NOT EXISTS messages_chat ON messages (account_id, network, chat_id, id DESC);
CREATE TABLE IF NOT EXISTS senders (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, sender_id TEXT NOT NULL,
    display_name TEXT, last_seen INTEGER NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    blocked_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, network, sender_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_reads (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, chat_id TEXT NOT NULL,
    last_read_id INTEGER NOT NULL,
    PRIMARY KEY (account_id, network, chat_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_views (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, chat_id TEXT NOT NULL, at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS chat_views_chat ON chat_views (account_id, network, chat_id, at);
CREATE TABLE IF NOT EXISTS chats (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, chat_id TEXT NOT NULL,
    name TEXT, last_seen INTEGER NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, network, chat_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS rules (
    account_id INTEGER NOT NULL, scope TEXT NOT NULL, network TEXT NOT NULL, key TEXT NOT NULL,
    policy TEXT NOT NULL, label TEXT,
    PRIMARY KEY (account_id, scope, network, key)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS prompts (
    account_id INTEGER NOT NULL, scope TEXT NOT NULL, network TEXT NOT NULL, key TEXT NOT NULL,
    instructions TEXT NOT NULL,
    PRIMARY KEY (account_id, scope, network, key)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_settings (
    account_id INTEGER NOT NULL, network TEXT NOT NULL, chat_id TEXT NOT NULL,
    digest_hours INTEGER NOT NULL, notify TEXT NOT NULL,
    PRIMARY KEY (account_id, network, chat_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS digests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL, network TEXT NOT NULL, chat_id TEXT NOT NULL,
    from_id INTEGER NOT NULL DEFAULT 0, to_id INTEGER NOT NULL, count INTEGER NOT NULL DEFAULT 0, summary TEXT NOT NULL, urgency TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS digests_chat ON digests (account_id, network, chat_id, id DESC);
CREATE TABLE IF NOT EXISTS push_tokens (
    token TEXT PRIMARY KEY, account_id INTEGER NOT NULL, platform TEXT NOT NULL, updated_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS push_tokens_account ON push_tokens (account_id);
"#;

const SETTINGS_KEY: &str = "settings";

pub(crate) fn parse<T: std::str::FromStr<Err = String>>(idx: usize, s: String) -> rusqlite::Result<T> {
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
        urgency: r.get::<_, Option<String>>(14)?.map(|u| parse(14, u)).transpose()?,
    })
}

/// The sender id of messages the owner sent from Sieve.
pub const OWNER: &str = "owner";

/// The verdicts a view shows: the inbox is received-and-shown plus what the owner sent.
fn verdicts_of(view: View) -> [&'static str; 3] {
    match view {
        View::Inbox => ["shown", "sent", "sent"],
        View::Hidden => ["hidden", "hidden", "hidden"],
        View::All => ["shown", "sent", "hidden"],
    }
}

const MESSAGE_COLS: &str = "id, network, external_id, chat_id, chat_name, sender_id, sender_name, text, sent_at, verdict, policy, ai_status, ai_reason, received_at, urgency";

#[allow(clippy::too_many_arguments)]
fn insert_message(
    conn: &Connection,
    account: i64,
    m: &IncomingMessage,
    verdict: Verdict,
    policy: Policy,
    ai_status: AiStatus,
    ai_reason: Option<&str>,
    urgency: Option<Urgency>,
) -> anyhow::Result<StoredMessage> {
    let received_at = now_ms();
    conn.execute(
        "INSERT INTO messages (account_id, network, external_id, chat_id, chat_name, sender_id, sender_name, text, sent_at, verdict, policy, ai_status, ai_reason, received_at, urgency)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        rusqlite::params![
            account, m.network, m.external_id, m.chat_id, m.chat_name, m.sender_id, m.sender_name, m.text, m.sent_at,
            verdict.as_str(), policy.as_str(), ai_status.as_str(), ai_reason, received_at, urgency.map(|u| u.as_str())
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
        urgency,
    })
}

fn touch_sender(conn: &Connection, account: i64, m: &IncomingMessage, blocked: bool) -> anyhow::Result<()> {
    let (msg_inc, blk_inc) = if blocked { (0, 1) } else { (1, 0) };
    conn.execute(
        "INSERT INTO senders (account_id, network, sender_id, display_name, last_seen, message_count, blocked_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (account_id, network, sender_id) DO UPDATE SET
           display_name = COALESCE(excluded.display_name, senders.display_name),
           last_seen = excluded.last_seen,
           message_count = senders.message_count + excluded.message_count,
           blocked_count = senders.blocked_count + excluded.blocked_count",
        rusqlite::params![account, m.network, m.sender_id, m.sender_name, now_ms(), msg_inc, blk_inc],
    )?;
    Ok(())
}

fn touch_chat(conn: &Connection, account: i64, network: &str, chat_id: &str, name: Option<&str>, counted: i64) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO chats (account_id, network, chat_id, name, last_seen, message_count) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (account_id, network, chat_id) DO UPDATE SET
           name = COALESCE(excluded.name, chats.name),
           last_seen = MAX(chats.last_seen, excluded.last_seen),
           message_count = chats.message_count + excluded.message_count",
        rusqlite::params![account, network, chat_id, name, now_ms(), counted],
    )?;
    Ok(())
}

fn add_column(conn: &Connection, table: &str, column: &str, decl: &str) -> anyhow::Result<()> {
    let exists: bool = conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1)"),
        [column],
        |r| r.get(0),
    )?;
    if !exists {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
    }
    Ok(())
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let has_tables: bool =
            conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'messages')", [], |r| r.get(0))?;
        if version == 0 && has_tables {
            anyhow::bail!(
                "this database was created by an older single-owner version of sieve; move it aside (sieve will create a new one)"
            );
        }
        if version > SCHEMA_VERSION {
            anyhow::bail!("database schema v{version} is newer than this sieve (v{SCHEMA_VERSION})");
        }
        conn.execute_batch(SCHEMA)?;
        // v2 -> v3: columns that CREATE TABLE IF NOT EXISTS doesn't add to existing tables.
        add_column(&conn, "accounts", "admin", "INTEGER NOT NULL DEFAULT 0")?;
        add_column(&conn, "sessions", "viewer_id", "INTEGER")?;
        add_column(&conn, "messages", "urgency", "TEXT")?;
        add_column(&conn, "chats", "kind", "TEXT")?;
        add_column(&conn, "digests", "from_id", "INTEGER NOT NULL DEFAULT 0")?;
        add_column(&conn, "digests", "count", "INTEGER NOT NULL DEFAULT 0")?;
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_digest ON messages (ai_status, verdict, account_id, network, chat_id, id)",
        )?;
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock can't leave SQLite inconsistent; keep serving.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A handle that only sees `account`'s data.
    pub fn account(&self, account: i64) -> Store {
        Store { db: self.clone(), account }
    }

    /// A server-wide value (not tied to an account), e.g. the server settings.
    pub fn server_value(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self.lock().query_row("SELECT value FROM kv WHERE key = ?1", [format!("server:{key}")], |r| r.get(0)).optional()?)
    }

    pub fn set_server_value(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (format!("server:{key}"), value),
        )?;
        Ok(())
    }

    /// Chats (account, network, chat) whose summary is due at `now` (ms). See [`digest_due`].
    pub fn due_digests(&self, now: i64) -> anyhow::Result<Vec<(i64, String, String)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT p.account_id, p.network, p.chat_id, p.first, p.last, p.hours,
                    (SELECT COUNT(*) FROM digests d
                     WHERE d.account_id = p.account_id AND d.network = p.network AND d.chat_id = p.chat_id
                       AND d.to_id > COALESCE((SELECT r.last_read_id FROM chat_reads r
                                               WHERE r.account_id = p.account_id AND r.network = p.network AND r.chat_id = p.chat_id), 0))
             FROM (SELECT m.account_id, m.network, m.chat_id, MIN(m.received_at) AS first, MAX(m.received_at) AS last,
                          COALESCE(MAX(cs.digest_hours), 4) AS hours
                   FROM messages m
                   LEFT JOIN chat_settings cs ON cs.account_id = m.account_id AND cs.network = m.network AND cs.chat_id = m.chat_id
                   WHERE m.ai_status = 'digest' AND m.verdict = 'shown'
                     AND m.id > (SELECT COALESCE(MAX(d.to_id), 0) FROM digests d
                                 WHERE d.account_id = m.account_id AND d.network = m.network AND d.chat_id = m.chat_id)
                   GROUP BY m.account_id, m.network, m.chat_id) p",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(((r.get(0)?, r.get(1)?, r.get(2)?), digest_due(now, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        })?;
        let mut due = Vec::new();
        for row in rows {
            let (chat, is_due) = row?;
            if is_due {
                due.push(chat);
            }
        }
        Ok(due)
    }

    /// Forgets a device Firebase says is gone.
    pub fn forget_push_token(&self, token: &str) -> anyhow::Result<()> {
        self.lock().execute("DELETE FROM push_tokens WHERE token = ?1", [token])?;
        Ok(())
    }

    /// Forgets views (of every account) older than the window that counts ([`VIEW_WINDOW_MS`]).
    pub fn purge_old_views(&self, now: i64) -> anyhow::Result<usize> {
        Ok(self.lock().execute("DELETE FROM chat_views WHERE at <= ?1", [now - VIEW_WINDOW_MS])?)
    }

    /// Deletes hidden messages (of every account) received before `cutoff_ms`. Shown messages are kept.
    pub fn purge_hidden_older_than(&self, cutoff_ms: i64) -> anyhow::Result<usize> {
        Ok(self.lock().execute("DELETE FROM messages WHERE verdict = 'hidden' AND received_at < ?1", [cutoff_ms])?)
    }
}

/// Chats are listed by how often the owner looked at them and how recent their last message is: each look in the
/// last week ([`VIEW_WINDOW_MS`]) counts as [`VIEW_BOOST_MS`] (3 h) of recency, up to [`VIEW_BOOST_MAX`] looks.
pub const VIEW_WINDOW_MS: i64 = 7 * 24 * 3_600_000;
pub const VIEW_BOOST_MS: i64 = 3 * 3_600_000;
pub const VIEW_BOOST_MAX: i64 = 24;
/// Looks at a chat this close together are one visit.
pub const VIEW_VISIT_MS: i64 = 30 * 60_000;

/// Hours a chat's summary waits while the owner hasn't opened the chat since its last 1, 2, 3, 4, or 5 and more
/// summaries.
pub const UNSEEN_SUMMARY_WAIT_HOURS: [i64; 5] = [8, 16, 24, 48, 168];

/// Whether a chat's summary is due at `now` (ms), given its first and last message waiting for one (`received_at`),
/// its setting (`hours`: 1, 2 or 4; 0 = checking each message now, so leftovers go at once) and how many of its
/// summaries the owner hasn't seen (written after the last message read). With every summary seen: once the chat
/// has been quiet for an hour, or `hours` after the first message waiting. Otherwise the wait grows with each
/// unseen summary, up to a week, and opening the chat starts over.
pub fn digest_due(now: i64, first: i64, last: i64, hours: i64, unseen: i64) -> bool {
    const HOUR: i64 = 3_600_000;
    if hours == 0 {
        return true;
    }
    if unseen == 0 {
        return last + HOUR <= now || first + hours * HOUR <= now;
    }
    let step = (unseen as usize).min(UNSEEN_SUMMARY_WAIT_HOURS.len()) - 1;
    first + UNSEEN_SUMMARY_WAIT_HOURS[step] * HOUR <= now
}

impl Store {
    /// Test/dev helper: a fresh in-memory database, viewed as account 1.
    pub fn open_memory() -> anyhow::Result<Self> {
        Ok(Db::open_memory()?.account(1))
    }

    pub fn account_id(&self) -> i64 {
        self.account
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock()
    }

    pub fn is_seen(&self, network: &str, external_id: &str) -> anyhow::Result<bool> {
        let hit: Option<i64> = self
            .lock()
            .query_row(
                "SELECT 1 FROM seen WHERE account_id = ?1 AND network = ?2 AND external_id = ?3",
                (self.account, network, external_id),
                |r| r.get(0),
            )
            .optional()?;
        Ok(hit.is_some())
    }

    /// Atomically: mark seen, update sender/chat counters, store the message (unless blocked).
    /// Returns `Duplicate` without changing anything if the message was already committed.
    pub fn commit(&self, m: &IncomingMessage, c: Commit) -> anyhow::Result<Outcome> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let fresh = tx.execute(
            "INSERT OR IGNORE INTO seen (account_id, network, external_id) VALUES (?1, ?2, ?3)",
            (self.account, &m.network, &m.external_id),
        )?;
        if fresh == 0 {
            return Ok(Outcome::Duplicate); // tx dropped = rolled back (nothing written)
        }
        let out = match c {
            Commit::Blocked => {
                touch_sender(&tx, self.account, m, true)?;
                touch_chat(&tx, self.account, &m.network, &m.chat_id, m.chat_name.as_deref(), 0)?;
                Outcome::Blocked
            }
            Commit::Message { verdict, policy, ai_status, ai_reason, urgency } => {
                touch_sender(&tx, self.account, m, false)?;
                touch_chat(&tx, self.account, &m.network, &m.chat_id, m.chat_name.as_deref(), 1)?;
                Outcome::Stored(insert_message(&tx, self.account, m, verdict, policy, ai_status, ai_reason.as_deref(), urgency)?)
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
        insert_message(&self.lock(), self.account, m, verdict, policy, ai_status, ai_reason, None)
    }

    #[cfg(test)]
    pub(crate) fn exec_for_test(&self, sql: &str) {
        self.lock().execute_batch(sql).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn touch_sender(&self, m: &IncomingMessage, blocked: bool) -> anyhow::Result<()> {
        touch_sender(&self.lock(), self.account, m, blocked)
    }

    /// One of this account's messages; None if it has no such message.
    pub fn message(&self, id: i64) -> anyhow::Result<Option<StoredMessage>> {
        Ok(self
            .lock()
            .query_row(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE id = ?1 AND account_id = ?2"), (id, self.account), row_to_message)
            .optional()?)
    }

    /// Moves one of this account's messages to the inbox. None if it has no such message.
    pub fn show_message(&self, id: i64) -> anyhow::Result<Option<StoredMessage>> {
        let conn = self.lock();
        conn.execute("UPDATE messages SET verdict = 'shown' WHERE id = ?1 AND account_id = ?2 AND verdict = 'hidden'", (id, self.account))?;
        Ok(conn
            .query_row(
                &format!("SELECT {MESSAGE_COLS} FROM messages WHERE id = ?1 AND account_id = ?2"),
                (id, self.account),
                row_to_message,
            )
            .optional()?)
    }

    /// Newest first; `before` is an exclusive upper bound on id.
    pub fn list_messages(&self, view: Verdict, before: Option<i64>, limit: u32) -> anyhow::Result<Vec<StoredMessage>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {MESSAGE_COLS} FROM messages WHERE account_id = ?1 AND verdict = ?2 AND id < ?3 ORDER BY id DESC LIMIT ?4"
        ))?;
        let rows = stmt.query_map((self.account, view.as_str(), before.unwrap_or(i64::MAX), limit), row_to_message)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The latest `limit` stored messages of one chat, oldest first (shown and hidden alike).
    pub fn recent_in_chat(&self, network: &str, chat_id: &str, limit: u8) -> anyhow::Result<Vec<IncomingMessage>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {MESSAGE_COLS} FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 ORDER BY id DESC LIMIT ?4"
        ))?;
        let rows = stmt.query_map((self.account, network, chat_id, limit), row_to_message)?;
        let mut out = rows.map(|r| r.map(|s| s.msg)).collect::<Result<Vec<_>, _>>()?;
        out.reverse();
        Ok(out)
    }

    /// Chats with messages in `view`, those with something visible first, then the most recently active.
    /// A chat's preview is its latest visible message, else its latest hidden one.
    pub fn conversations(&self, view: View, limit: u32) -> anyhow::Result<Vec<Conversation>> {
        let verdicts = verdicts_of(view);
        let conn = self.lock();
        let cols = MESSAGE_COLS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", ");
        let mut stmt = conn.prepare_cached(&format!(
            "WITH g AS (
               SELECT network, chat_id, MAX(CASE WHEN verdict <> 'hidden' THEN id END) AS seen_id, MAX(id) AS max_id,
                 COUNT(*) AS n, SUM(verdict = 'hidden') AS hid
               FROM messages WHERE account_id = ?1 AND verdict IN (?2, ?3, ?4) GROUP BY network, chat_id
             )
             SELECT {cols}, g.n, COALESCE(c.name, m.chat_name),
               CASE WHEN ?2 = 'shown' THEN (
                 SELECT COUNT(*) FROM messages u
                 WHERE u.account_id = ?1 AND u.network = g.network AND u.chat_id = g.chat_id AND u.verdict = 'shown'
                   AND u.id > COALESCE((SELECT last_read_id FROM chat_reads r
                     WHERE r.account_id = ?1 AND r.network = g.network AND r.chat_id = g.chat_id), 0)
               ) ELSE 0 END,
               g.hid,
               (SELECT COUNT(*) FROM chat_views v
                WHERE v.account_id = ?1 AND v.network = g.network AND v.chat_id = g.chat_id AND v.at > ?6) AS views
             FROM g JOIN messages m ON m.id = COALESCE(g.seen_id, g.max_id)
             LEFT JOIN chats c ON c.account_id = ?1 AND c.network = g.network AND c.chat_id = g.chat_id
             ORDER BY g.seen_id IS NULL, m.received_at + MIN(views, {VIEW_BOOST_MAX}) * {VIEW_BOOST_MS} DESC, m.id DESC LIMIT ?5"
        ))?;
        let since = now_ms() - VIEW_WINDOW_MS;
        let rows = stmt.query_map((self.account, verdicts[0], verdicts[1], verdicts[2], limit, since), |r| {
            let last = row_to_message(r)?;
            Ok((last, r.get(15)?, r.get(16)?, r.get(17)?, r.get(18)?, r.get(19)?))
        })?;
        let rows: Vec<(StoredMessage, i64, Option<String>, i64, i64, i64)> = rows.collect::<Result<_, _>>()?;
        drop(stmt);
        drop(conn);
        rows.into_iter()
            .map(|(last, count, chat_name, unread, hidden, views)| {
                let settings = self.chat_settings(&last.msg.network, &last.msg.chat_id)?;
                Ok(Conversation {
                    network: last.msg.network.clone(),
                    chat_id: last.msg.chat_id.clone(),
                    digest: self.latest_digest(&last.msg.network, &last.msg.chat_id)?,
                    group: settings.group,
                    digest_hours: settings.digest_hours,
                    notify: settings.notify,
                    chat_name,
                    count,
                    hidden,
                    unread,
                    views,
                    last,
                })
            })
            .collect()
    }

    /// Whether a chat is a group: as the bridge said, else guessed from its messages
    /// (the chat is named apart from its sender, or two people wrote in it).
    pub fn is_group(&self, network: &str, chat_id: &str) -> anyhow::Result<bool> {
        Ok(self.chat_kind(network, chat_id)?.unwrap_or(self.lock().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 AND sender_id <> ?4
               AND chat_name IS NOT NULL AND chat_name <> COALESCE(sender_name, sender_id))
             OR (SELECT COUNT(DISTINCT sender_id) FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 AND sender_id <> ?4) >= 2",
            (self.account, network, chat_id, OWNER),
            |r| r.get(0),
        )?))
    }

    /// What the bridge said the chat is (true: a group), if it said.
    pub fn chat_kind(&self, network: &str, chat_id: &str) -> anyhow::Result<Option<bool>> {
        let kind: Option<Option<String>> = self
            .lock()
            .query_row("SELECT kind FROM chats WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3", (self.account, network, chat_id), |r| r.get(0))
            .optional()?;
        Ok(kind.flatten().map(|k| k == "group"))
    }

    /// The chat's settings: the owner's, else the defaults for its kind.
    pub fn chat_settings(&self, network: &str, chat_id: &str) -> anyhow::Result<ChatSettings> {
        self.chat_settings_hint(network, chat_id, false)
    }

    /// Like [`Store::chat_settings`], for a message about to be stored: `looks_group` says the message
    /// itself looks like it is from a group (used unless the bridge said what the chat is).
    pub fn chat_settings_hint(&self, network: &str, chat_id: &str, looks_group: bool) -> anyhow::Result<ChatSettings> {
        let group = match self.chat_kind(network, chat_id)? {
            Some(g) => g,
            None => looks_group || self.is_group(network, chat_id)?,
        };
        let saved: Option<(u8, String)> = self
            .lock()
            .query_row(
                "SELECT digest_hours, notify FROM chat_settings WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3",
                (self.account, network, chat_id),
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut s = ChatSettings::defaults(network, chat_id, group);
        if let Some((hours, notify)) = saved {
            s.digest_hours = hours;
            s.notify = parse(1, notify)?;
        }
        Ok(s)
    }

    pub fn put_chat_settings(&self, s: &ChatSettings) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO chat_settings (account_id, network, chat_id, digest_hours, notify) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (account_id, network, chat_id) DO UPDATE SET digest_hours = excluded.digest_hours, notify = excluded.notify",
            (self.account, &s.network, &s.chat_id, s.digest_hours, s.notify.as_str()),
        )?;
        Ok(())
    }

    /// Messages of a chat still waiting for a summary: the newest `limit`, oldest first; how many older
    /// ones were left out; and the id of the newest (0 if none).
    pub fn digest_pending(&self, network: &str, chat_id: &str, limit: u32) -> anyhow::Result<(Vec<IncomingMessage>, usize, i64)> {
        let conn = self.lock();
        let after = "SELECT COALESCE(MAX(to_id), 0) FROM digests WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3";
        let (total, last_id): (usize, i64) = conn.query_row(
            &format!(
                "SELECT COUNT(*), COALESCE(MAX(id), 0) FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3
                 AND ai_status = 'digest' AND verdict = 'shown' AND id > ({after})"
            ),
            (self.account, network, chat_id),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {MESSAGE_COLS} FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3
             AND ai_status = 'digest' AND verdict = 'shown' AND id > ({after}) ORDER BY id DESC LIMIT ?4"
        ))?;
        let rows = stmt.query_map((self.account, network, chat_id, limit), row_to_message)?;
        let mut msgs = rows.map(|r| r.map(|s| s.msg)).collect::<Result<Vec<_>, _>>()?;
        msgs.reverse();
        Ok((msgs.clone(), total - msgs.len(), last_id))
    }

    /// The chat's name as last known (from the network), if any.
    pub fn chat_label(&self, network: &str, chat_id: &str) -> anyhow::Result<Option<String>> {
        let name: Option<Option<String>> = self
            .lock()
            .query_row("SELECT name FROM chats WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3", (self.account, network, chat_id), |r| r.get(0))
            .optional()?;
        Ok(name.flatten())
    }

    /// Registers a device for push notifications. A device belongs to the account that registered it last.
    pub fn add_push_token(&self, token: &str, platform: &str) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO push_tokens (token, account_id, platform, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (token) DO UPDATE SET account_id = excluded.account_id, platform = excluded.platform, updated_at = excluded.updated_at",
            (token, self.account, platform, now_ms()),
        )?;
        Ok(())
    }

    /// Stops pushing to one of this account's devices (e.g. it signed out).
    pub fn remove_push_token(&self, token: &str) -> anyhow::Result<()> {
        self.lock().execute("DELETE FROM push_tokens WHERE token = ?1 AND account_id = ?2", (token, self.account))?;
        Ok(())
    }

    pub fn push_tokens(&self) -> anyhow::Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached("SELECT token FROM push_tokens WHERE account_id = ?1 ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([self.account], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Chats with messages waiting for a summary, the longest-waiting first.
    pub fn digest_chats(&self) -> anyhow::Result<Vec<(String, String)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT m.network, m.chat_id FROM messages m
             WHERE m.account_id = ?1 AND m.ai_status = 'digest' AND m.verdict = 'shown'
               AND m.id > (SELECT COALESCE(MAX(d.to_id), 0) FROM digests d
                           WHERE d.account_id = m.account_id AND d.network = m.network AND d.chat_id = m.chat_id)
             GROUP BY m.network, m.chat_id ORDER BY MIN(m.id)",
        )?;
        let rows = stmt.query_map([self.account], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Stores a chat's summary covering its messages waiting for one, up to `to_id`.
    pub fn record_digest(&self, network: &str, chat_id: &str, to_id: i64, s: &crate::classifier::Summary) -> anyhow::Result<Digest> {
        let conn = self.lock();
        let created_at = now_ms();
        let (from_id, count): (i64, i64) = conn.query_row(
            "SELECT COALESCE(MIN(id), ?4), COUNT(*) FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3
             AND ai_status = 'digest' AND id <= ?4
             AND id > (SELECT COALESCE(MAX(to_id), 0) FROM digests WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3)",
            (self.account, network, chat_id, to_id),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        conn.execute(
            "INSERT INTO digests (account_id, network, chat_id, from_id, to_id, count, summary, urgency, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            (self.account, network, chat_id, from_id, to_id, count, &s.summary, s.urgency.as_str(), created_at),
        )?;
        Ok(Digest {
            id: conn.last_insert_rowid(),
            network: network.into(),
            chat_id: chat_id.into(),
            summary: s.summary.clone(),
            urgency: s.urgency,
            from_id,
            to_id,
            count,
            created_at,
        })
    }

    pub fn latest_digest(&self, network: &str, chat_id: &str) -> anyhow::Result<Option<Digest>> {
        Ok(self.digests(network, chat_id, None, 1)?.pop())
    }

    /// A chat's summaries, newest first, older than summary `before` if given.
    pub fn digests(&self, network: &str, chat_id: &str, before: Option<i64>, limit: u32) -> anyhow::Result<Vec<Digest>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, network, chat_id, summary, urgency, from_id, to_id, count, created_at FROM digests
             WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 AND id < ?4 ORDER BY id DESC LIMIT ?5",
        )?;
        let rows = stmt.query_map((self.account, network, chat_id, before.unwrap_or(i64::MAX), limit), |r| {
            Ok(Digest {
                id: r.get(0)?,
                network: r.get(1)?,
                chat_id: r.get(2)?,
                summary: r.get(3)?,
                urgency: parse(4, r.get(4)?)?,
                from_id: r.get(5)?,
                to_id: r.get(6)?,
                count: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One chat's messages in `view`, newest first; the inbox includes what the owner sent.
    pub fn chat_messages(
        &self,
        view: View,
        network: &str,
        chat_id: &str,
        before: Option<i64>,
        limit: u32,
    ) -> anyhow::Result<Vec<StoredMessage>> {
        let verdicts = verdicts_of(view);
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {MESSAGE_COLS} FROM messages WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3
             AND verdict IN (?4, ?5, ?6) AND id < ?7 ORDER BY id DESC LIMIT ?8"
        ))?;
        let rows = stmt.query_map(
            (self.account, network, chat_id, verdicts[0], verdicts[1], verdicts[2], before.unwrap_or(i64::MAX), limit),
            row_to_message,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The owner has read the chat up to message `last_id` (never moves backwards).
    pub fn mark_read(&self, network: &str, chat_id: &str, last_id: i64) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO chat_reads (account_id, network, chat_id, last_read_id) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (account_id, network, chat_id) DO UPDATE SET last_read_id = MAX(last_read_id, excluded.last_read_id)",
            (self.account, network, chat_id, last_id),
        )?;
        Ok(())
    }

    /// The owner looked at the chat at `at` (ms): opened it in Sieve, or read it on the phone. Another look within
    /// [`VIEW_VISIT_MS`] of a counted one is the same visit and isn't counted; returns whether this one was.
    pub fn note_view(&self, network: &str, chat_id: &str, at: i64) -> anyhow::Result<bool> {
        let conn = self.lock();
        let recent: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM chat_views WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 AND at > ?4 AND at < ?5)",
            (self.account, network, chat_id, at - VIEW_VISIT_MS, at + VIEW_VISIT_MS),
            |r| r.get(0),
        )?;
        if recent {
            return Ok(false);
        }
        conn.execute("INSERT INTO chat_views (account_id, network, chat_id, at) VALUES (?1, ?2, ?3, ?4)", (self.account, network, chat_id, at))?;
        Ok(true)
    }

    /// How many times the owner looked at the chat in the last [`VIEW_WINDOW_MS`].
    pub fn views(&self, network: &str, chat_id: &str) -> anyhow::Result<i64> {
        Ok(self.lock().query_row(
            "SELECT COUNT(*) FROM chat_views WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3 AND at > ?4",
            (self.account, network, chat_id, now_ms() - VIEW_WINDOW_MS),
            |r| r.get(0),
        )?)
    }

    /// Stores a reply the owner sent from Sieve (`event_id`: the network's id for it), so it shows in the
    /// conversation and the AI sees the owner's side. Not a contact, not counted as received. If the sync already
    /// brought it back (see [`Store::record_own`]), that copy is returned.
    pub fn record_sent(&self, network: &str, chat_id: &str, chat_name: Option<&str>, event_id: &str, text: &str) -> anyhow::Result<StoredMessage> {
        match self.record_own(network, chat_id, chat_name, event_id, text, now_ms())? {
            Some(m) => Ok(m),
            None => Ok(self.lock().query_row(
                &format!("SELECT {MESSAGE_COLS} FROM messages WHERE account_id = ?1 AND network = ?2 AND external_id = ?3"),
                (self.account, network, event_id),
                row_to_message,
            )?),
        }
    }

    /// Stores a message the owner wrote (from Sieve, or on the phone: the bridges' double puppeting sends those as
    /// the owner's own Matrix user), sent at `sent_at` (ms). None if it was stored already.
    pub fn record_own(&self, network: &str, chat_id: &str, chat_name: Option<&str>, event_id: &str, text: &str, sent_at: i64) -> anyhow::Result<Option<StoredMessage>> {
        let m = IncomingMessage {
            network: network.into(),
            external_id: event_id.into(),
            chat_id: chat_id.into(),
            chat_name: chat_name.map(str::to_owned),
            sender_id: OWNER.into(),
            sender_name: Some("Owner".into()),
            text: text.into(),
            sent_at,
        };
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        if tx.execute("INSERT OR IGNORE INTO seen (account_id, network, external_id) VALUES (?1, ?2, ?3)", (self.account, network, event_id))? == 0 {
            return Ok(None);
        }
        let stored = insert_message(&tx, self.account, &m, Verdict::Sent, Policy::Allow, AiStatus::None, None, None)?;
        tx.commit()?;
        Ok(Some(stored))
    }

    /// The owner read the chat on the network itself (a read receipt from their phone) up to `event_id`, at `ts`
    /// (ms): the chat is read up to that message, or, for an event Sieve didn't store, up to the last message
    /// sent by then.
    pub fn mark_read_at(&self, chat_id: &str, event_id: &str, ts: i64) -> anyhow::Result<()> {
        let upto: Option<(String, i64)> = {
            let conn = self.lock();
            let at_event = conn
                .query_row(
                    "SELECT network, id FROM messages WHERE account_id = ?1 AND chat_id = ?2 AND external_id = ?3",
                    (self.account, chat_id, event_id),
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match at_event {
                Some(m) => Some(m),
                None => conn
                    .query_row(
                        "SELECT network, id FROM messages WHERE account_id = ?1 AND chat_id = ?2 AND sent_at <= ?3 ORDER BY id DESC LIMIT 1",
                        (self.account, chat_id, ts),
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?,
            }
        };
        if let Some((network, id)) = upto {
            self.mark_read(&network, chat_id, id)?;
            self.note_view(&network, chat_id, ts)?;
        }
        Ok(())
    }

    /// Removes what plain users of the account's own hub (`own_user`'s server: its server bot, other Sieve accounts)
    /// left before they were skipped: their messages, the chats only they wrote in, and their sender entries. They are
    /// infrastructure, not contacts (bridged contacts are ghosts, on other networks). Returns the messages removed.
    pub fn forget_hub_notices(&self, own_user: &str) -> anyhow::Result<usize> {
        let Some((_, server)) = own_user.split_once(':') else { return Ok(0) };
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let on_hub = "network = 'matrix' AND substr(sender_id, length(sender_id) - length(?2)) = ':' || ?2";
        let n = tx.execute(&format!("DELETE FROM messages WHERE account_id = ?1 AND {on_hub}"), (self.account, server))?;
        tx.execute(&format!("DELETE FROM senders WHERE account_id = ?1 AND {on_hub}"), (self.account, server))?;
        tx.execute(
            "DELETE FROM chats WHERE account_id = ?1 AND network = 'matrix' AND NOT EXISTS
               (SELECT 1 FROM messages m WHERE m.account_id = chats.account_id AND m.network = chats.network AND m.chat_id = chats.chat_id)",
            [self.account],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// The network of a chat Sieve knows.
    pub fn chat_network(&self, chat_id: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .lock()
            .query_row("SELECT network FROM chats WHERE account_id = ?1 AND chat_id = ?2", (self.account, chat_id), |r| r.get(0))
            .optional()?)
    }

    pub fn list_senders(&self) -> anyhow::Result<Vec<Sender>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT network, sender_id, display_name, last_seen, message_count, blocked_count FROM senders
             WHERE account_id = ?1 ORDER BY last_seen DESC",
        )?;
        let rows = stmt.query_map([self.account], |r| {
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

    /// Records a chat seen on a network (e.g. a bridged room), without counting a message.
    /// `group`: what the network says the chat is, if it says.
    pub fn note_chat(&self, network: &str, chat_id: &str, name: Option<&str>, group: Option<bool>) -> anyhow::Result<()> {
        let conn = self.lock();
        touch_chat(&conn, self.account, network, chat_id, name, 0)?;
        if let Some(g) = group {
            conn.execute(
                "UPDATE chats SET kind = ?4 WHERE account_id = ?1 AND network = ?2 AND chat_id = ?3",
                (self.account, network, chat_id, if g { "group" } else { "direct" }),
            )?;
        }
        Ok(())
    }

    pub fn list_chats(&self) -> anyhow::Result<Vec<Chat>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT network, chat_id, name, last_seen, message_count FROM chats WHERE account_id = ?1 ORDER BY last_seen DESC",
        )?;
        let rows = stmt.query_map([self.account], |r| {
            Ok(Chat { network: r.get(0)?, chat_id: r.get(1)?, name: r.get(2)?, last_seen: r.get(3)?, message_count: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_rule(&self, r: &Rule) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO rules (account_id, scope, network, key, policy, label) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (account_id, scope, network, key) DO UPDATE SET policy = excluded.policy, label = excluded.label",
            (self.account, r.scope.as_str(), &r.network, &r.key, r.policy.as_str(), &r.label),
        )?;
        Ok(())
    }

    pub fn delete_rule(&self, scope: Scope, network: &str, key: &str) -> anyhow::Result<bool> {
        let n = self.lock().execute(
            "DELETE FROM rules WHERE account_id = ?1 AND scope = ?2 AND network = ?3 AND key = ?4",
            (self.account, scope.as_str(), network, key),
        )?;
        Ok(n > 0)
    }

    /// Sets the AI prompt for one sender or chat; an empty one removes it.
    pub fn set_prompt(&self, scope: Scope, network: &str, key: &str, instructions: &str) -> anyhow::Result<()> {
        let instructions = instructions.trim();
        let conn = self.lock();
        if instructions.is_empty() {
            conn.execute(
                "DELETE FROM prompts WHERE account_id = ?1 AND scope = ?2 AND network = ?3 AND key = ?4",
                (self.account, scope.as_str(), network, key),
            )?;
        } else {
            conn.execute(
                "INSERT INTO prompts (account_id, scope, network, key, instructions) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (account_id, scope, network, key) DO UPDATE SET instructions = excluded.instructions",
                (self.account, scope.as_str(), network, key, instructions),
            )?;
        }
        Ok(())
    }

    pub fn prompt(&self, scope: Scope, network: &str, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .lock()
            .query_row(
                "SELECT instructions FROM prompts WHERE account_id = ?1 AND scope = ?2 AND network = ?3 AND key = ?4",
                (self.account, scope.as_str(), network, key),
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn list_prompts(&self) -> anyhow::Result<Vec<Prompt>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT scope, network, key, instructions FROM prompts WHERE account_id = ?1 ORDER BY network, scope, key",
        )?;
        let rows = stmt.query_map([self.account], |r| {
            Ok(Prompt { scope: parse(0, r.get(0)?)?, network: r.get(1)?, key: r.get(2)?, instructions: r.get(3)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn list_rules(&self) -> anyhow::Result<Vec<Rule>> {
        let conn = self.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT scope, network, key, policy, label FROM rules WHERE account_id = ?1 ORDER BY network, scope, key",
        )?;
        let rows = stmt.query_map([self.account], |r| {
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
        let conn = self.lock();
        let p: Option<String> = conn
            .query_row(
                "SELECT policy FROM rules WHERE account_id = ?1 AND scope = ?2 AND network = ?3 AND key = ?4",
                (self.account, scope.as_str(), network, key),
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

    /// Records that this account just connected `network` (a bridge login completed).
    pub fn note_connected(&self, network: &str, at_ms: i64) -> anyhow::Result<()> {
        self.kv_set(&format!("connected:{network}"), &at_ms.to_string())
    }

    /// When this account last connected `network`; older messages from it are history, not imported.
    pub fn connected_since(&self, network: &str) -> anyhow::Result<Option<i64>> {
        Ok(self.kv_get(&format!("connected:{network}"))?.and_then(|v| v.parse().ok()))
    }

    fn kv_key(&self, key: &str) -> String {
        format!("acct:{}:{key}", self.account)
    }

    pub fn kv_get(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self.lock().query_row("SELECT value FROM kv WHERE key = ?1", [self.kv_key(key)], |r| r.get(0)).optional()?)
    }

    pub fn kv_set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (self.kv_key(key), value),
        )?;
        Ok(())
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
    use crate::classifier::Summary;

    /// A database from before the super account (schema v2) gets the new columns; nobody becomes an admin.
    #[test]
    fn a_v2_database_gains_admin_and_viewer_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE accounts (id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT UNIQUE COLLATE NOCASE,
                 password_hash TEXT, google_sub TEXT UNIQUE, name TEXT, created_at INTEGER NOT NULL,
                 matrix_user_id TEXT, matrix_created_at INTEGER);
             CREATE TABLE sessions (token_hash TEXT PRIMARY KEY, account_id INTEGER NOT NULL,
                 created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL) WITHOUT ROWID;
             INSERT INTO accounts (email, password_hash, created_at) VALUES ('old@x.io', 'h', 1);
             INSERT INTO sessions VALUES ('t', 1, 1, 9999999999999);
             PRAGMA user_version = 2;",
        )
        .unwrap();
        let db = Db::init(conn).unwrap();
        let a = db.account_by_email("old@x.io").unwrap().unwrap();
        assert!(!a.admin);
        let viewer: Option<i64> = db.lock().query_row("SELECT viewer_id FROM sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(viewer, None);
        let v: i64 = db.lock().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        db.set_admin(a.id, true).unwrap();
    }

    use super::*;

    fn rule(scope: Scope, key: &str, policy: Policy) -> Rule {
        Rule { scope, network: "whatsapp".into(), key: key.into(), policy, label: None }
    }

    #[test]
    fn recent_messages_of_one_chat_oldest_first() {
        let s = Store::open_memory().unwrap();
        let shown = || Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None };
        for (ext, chat, text) in [("1", "c", "one"), ("2", "other", "elsewhere"), ("3", "c", "two"), ("4", "c", "three")] {
            s.commit(&msg("whatsapp", ext, chat, "a", text), shown()).unwrap();
        }
        let texts = |n| s.recent_in_chat("whatsapp", "c", n).unwrap().into_iter().map(|m| m.text).collect::<Vec<_>>();
        assert_eq!(texts(2), ["two", "three"]);
        assert_eq!(texts(10), ["one", "two", "three"]);
        assert!(texts(0).is_empty());
        assert!(s.recent_in_chat("telegram", "c", 5).unwrap().is_empty(), "network is part of the chat");
    }

    #[test]
    fn contact_prompts_roundtrip() {
        let s = Store::open_memory().unwrap();
        s.set_prompt(Scope::Sender, "whatsapp", "mom", "  Always show, she rarely writes  ").unwrap();
        s.set_prompt(Scope::Chat, "whatsapp", "!family", "Only plans for the weekend").unwrap();
        assert_eq!(s.prompt(Scope::Sender, "whatsapp", "mom").unwrap().as_deref(), Some("Always show, she rarely writes"));
        assert_eq!(s.prompt(Scope::Chat, "whatsapp", "mom").unwrap(), None, "scope is part of key");
        s.set_prompt(Scope::Sender, "whatsapp", "mom", "Show everything").unwrap();
        let all = s.list_prompts().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.contains(&Prompt { scope: Scope::Sender, network: "whatsapp".into(), key: "mom".into(), instructions: "Show everything".into() }));
        s.set_prompt(Scope::Sender, "whatsapp", "mom", "   ").unwrap();
        assert_eq!(s.prompt(Scope::Sender, "whatsapp", "mom").unwrap(), None, "an empty prompt removes it");
        assert_eq!(s.list_prompts().unwrap().len(), 1);
    }

    #[test]
    fn commit_dedupes_and_counts_once() {
        let s = Store::open_memory().unwrap();
        let m = msg("whatsapp", "e1", "c", "a", "hi");
        assert!(!s.is_seen("whatsapp", "e1").unwrap());
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None };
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
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None };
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
        assert_eq!(s.settings().unwrap(), Settings { default_policy: Policy::Ai, ai_instructions: String::new(), ai_context: 3 });
        let new = Settings { default_policy: Policy::Allow, ai_instructions: "only urgent".into(), ai_context: 0 };
        s.put_settings(&new).unwrap();
        assert_eq!(s.settings().unwrap(), new);
    }

    fn put(s: &Store, ext: &str, chat: &str, text: &str, verdict: Verdict) -> i64 {
        let c = Commit::Message { verdict, policy: Policy::Ai, ai_status: AiStatus::Ok, ai_reason: None, urgency: None };
        match s.commit(&msg("whatsapp", ext, chat, "a", text), c).unwrap() {
            Outcome::Stored(m) => m.id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn chats_you_look_at_often_rank_above_newer_ones_you_never_open() {
        let s = Store::open_memory().unwrap();
        let (min, hour, now) = (60_000, 3_600_000, now_ms());
        let at = |id: i64, t: i64| {
            s.lock().execute("UPDATE messages SET received_at = ?1 WHERE id = ?2", (t, id)).unwrap();
        };
        at(put(&s, "1", "mom", "dinner?", Verdict::Shown), now - 20 * hour);
        at(put(&s, "2", "news", "breaking", Verdict::Shown), now - hour);
        at(put(&s, "3", "old", "hello", Verdict::Shown), now - 30 * hour);
        let order = || s.conversations(View::Inbox, 50).unwrap().iter().map(|c| (c.chat_id.clone(), c.views)).collect::<Vec<_>>();
        assert_eq!(order(), [("news".into(), 0), ("mom".into(), 0), ("old".into(), 0)], "no views: newest first");

        for day in 0..7 {
            assert!(s.note_view("whatsapp", "mom", now - day * 24 * hour).unwrap(), "one view a day");
        }
        assert!(!s.note_view("whatsapp", "mom", now - 10 * min).unwrap(), "within 30 min of the last view: the same visit");
        assert!(s.note_view("whatsapp", "old", now - 8 * 24 * hour).unwrap(), "counted, but more than a week ago");
        // 7 views count as 21 h: mom's 20 h old message ranks above news from an hour ago.
        assert_eq!(order(), [("mom".into(), 7), ("news".into(), 0), ("old".into(), 0)], "seen often beats newer");

        at(1, now - 72 * hour);
        assert_eq!(order().iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["news", "old", "mom"], "quiet for 3 days, views don't make up for it");
    }

    #[test]
    fn conversations_are_chats_newest_first_with_unread_counts() {
        let s = Store::open_memory().unwrap();
        let a1 = put(&s, "1", "!a:hs", "a one", Verdict::Shown);
        put(&s, "2", "!b:hs", "b one", Verdict::Shown);
        put(&s, "3", "!a:hs", "a two", Verdict::Shown);
        put(&s, "4", "!c:hs", "promo", Verdict::Hidden);
        let mine = s.record_sent("whatsapp", "!a:hs", Some("Chat A"), "$me1", "my answer").unwrap();
        assert_eq!(mine.verdict, Verdict::Sent);

        let inbox = s.conversations(View::Inbox, 50).unwrap();
        let ids: Vec<_> = inbox.iter().map(|c| c.chat_id.as_str()).collect();
        assert_eq!(ids, ["!a:hs", "!b:hs"], "newest first; hidden-only chats are not in the inbox");
        assert_eq!((inbox[0].last.msg.text.as_str(), inbox[0].count, inbox[0].unread), ("my answer", 3, 2));
        assert_eq!((inbox[1].count, inbox[1].unread), (1, 1));

        s.mark_read("whatsapp", "!a:hs", a1).unwrap();
        assert_eq!(s.conversations(View::Inbox, 50).unwrap()[0].unread, 1, "read up to the first message");
        s.mark_read("whatsapp", "!a:hs", mine.id).unwrap();
        s.mark_read("whatsapp", "!a:hs", a1).unwrap();
        assert_eq!(s.conversations(View::Inbox, 50).unwrap()[0].unread, 0, "reading never goes backwards");

        let hidden = s.conversations(View::Hidden, 50).unwrap();
        assert_eq!((hidden.len(), hidden[0].chat_id.as_str(), hidden[0].last.msg.text.as_str()), (1, "!c:hs", "promo"));
        assert_eq!(s.conversations(View::Inbox, 1).unwrap().len(), 1, "limit");
        let other = Db::open_memory().unwrap();
        assert!(other.account(2).conversations(View::Inbox, 50).unwrap().is_empty());
    }

    #[test]
    fn all_view_shows_every_message_and_counts_hidden() {
        let s = Store::open_memory().unwrap();
        put(&s, "1", "h", "promo", Verdict::Hidden);
        let shown = put(&s, "2", "c", "hello", Verdict::Shown);
        put(&s, "3", "c", "spam one", Verdict::Hidden);
        put(&s, "4", "c", "spam two", Verdict::Hidden);
        put(&s, "5", "h", "promo two", Verdict::Hidden);
        let all = s.conversations(View::All, 50).unwrap();
        let ids: Vec<_> = all.iter().map(|c| c.chat_id.as_str()).collect();
        assert_eq!(ids, ["c", "h"], "chats with something to read come first");
        assert_eq!((all[0].last.id, all[0].count, all[0].hidden, all[0].unread), (shown, 3, 2, 1), "the preview is the latest visible message");
        assert_eq!((all[1].last.msg.text.as_str(), all[1].count, all[1].hidden), ("promo two", 2, 2));
        assert_eq!(s.conversations(View::Inbox, 50).unwrap()[0].hidden, 0);
        let texts: Vec<_> = s.chat_messages(View::All, "whatsapp", "c", None, 10).unwrap().into_iter().map(|m| m.msg.text).collect();
        assert_eq!(texts, ["spam two", "spam one", "hello"]);
    }

    #[test]
    fn a_summary_knows_the_messages_it_covers() {
        let s = Store::open_memory().unwrap();
        let a = put_digest_pending(&s, &group_msg("1", "grp", "anna", "party?"));
        let b = put_digest_pending(&s, &group_msg("2", "grp", "ben", "yes!"));
        let first = s.record_digest("whatsapp", "grp", b, &Summary { summary: "A party".into(), urgency: Urgency::Low }).unwrap();
        assert_eq!((first.from_id, first.to_id, first.count), (a, b, 2));
        let c = put_digest_pending(&s, &group_msg("3", "grp", "anna", "at 8"));
        let second = s.record_digest("whatsapp", "grp", c, &Summary { summary: "At 8".into(), urgency: Urgency::Low }).unwrap();
        assert_eq!((second.from_id, second.count), (c, 1));
        assert_eq!(s.digests("whatsapp", "grp", None, 10).unwrap(), [second.clone(), first.clone()], "newest first");
        assert_eq!(s.digests("whatsapp", "grp", Some(second.id), 10).unwrap(), [first]);
        assert!(s.digests("whatsapp", "other", None, 10).unwrap().is_empty());
    }

    #[test]
    fn one_chats_messages_include_my_replies_and_page() {
        let s = Store::open_memory().unwrap();
        put(&s, "1", "!a:hs", "one", Verdict::Shown);
        put(&s, "2", "!b:hs", "elsewhere", Verdict::Shown);
        put(&s, "3", "!a:hs", "hidden one", Verdict::Hidden);
        s.record_sent("whatsapp", "!a:hs", None, "$me1", "mine").unwrap();
        put(&s, "4", "!a:hs", "two", Verdict::Shown);
        let texts = |v, before, limit| -> Vec<String> {
            s.chat_messages(v, "whatsapp", "!a:hs", before, limit).unwrap().into_iter().map(|m| m.msg.text).collect()
        };
        assert_eq!(texts(View::Inbox, None, 10), ["two", "mine", "one"], "newest first, with what I sent");
        assert_eq!(texts(View::Hidden, None, 10), ["hidden one"]);
        let page = s.chat_messages(View::Inbox, "whatsapp", "!a:hs", None, 2).unwrap();
        assert_eq!(texts(View::Inbox, Some(page[1].id), 10), ["one"]);
    }

    #[test]
    fn a_sent_reply_is_the_owners_side_of_the_chat() {
        let s = Store::open_memory().unwrap();
        put(&s, "1", "!a:hs", "Dinner at 7?", Verdict::Shown);
        let mine = s.record_sent("whatsapp", "!a:hs", Some("Mom"), "$me1", "On my way").unwrap();
        assert!(s.is_seen("whatsapp", "$me1").unwrap(), "the bridge echo would be a duplicate");
        assert_eq!(s.show_message(mine.id).unwrap().unwrap().verdict, Verdict::Sent, "showing only moves hidden messages");
        let ctx = s.recent_in_chat("whatsapp", "!a:hs", 5).unwrap();
        assert_eq!(ctx[1].sender_name.as_deref(), Some("Owner"));
        assert!(s.list_senders().unwrap().iter().all(|x| x.sender_id != OWNER), "the owner is not a contact");
        assert_eq!(s.list_messages(Verdict::Shown, None, 10).unwrap().len(), 1, "the flat inbox lists received messages");
    }

    fn group_msg(ext: &str, chat: &str, sender: &str, text: &str) -> IncomingMessage {
        IncomingMessage { chat_name: Some(format!("Group {chat}")), ..msg("whatsapp", ext, chat, sender, text) }
    }

    fn put_digest_pending(s: &Store, m: &IncomingMessage) -> i64 {
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Ai, ai_status: AiStatus::Digest, ai_reason: None, urgency: None };
        match s.commit(m, c).unwrap() {
            Outcome::Stored(m) => m.id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn chats_settings_default_by_kind_and_can_be_set() {
        let s = Store::open_memory().unwrap();
        put(&s, "1", "dm", "hi", Verdict::Shown);
        put_digest_pending(&s, &group_msg("2", "grp", "anna", "party?"));
        assert!(!s.is_group("whatsapp", "dm").unwrap());
        assert!(s.is_group("whatsapp", "grp").unwrap(), "the chat's name is not the sender's");
        let dm = s.chat_settings("whatsapp", "dm").unwrap();
        assert_eq!((dm.group, dm.digest_hours, dm.notify), (false, 0, Notify::All));
        let grp = s.chat_settings("whatsapp", "grp").unwrap();
        assert_eq!((grp.group, grp.digest_hours, grp.notify), (true, 4, Notify::High));

        s.put_chat_settings(&ChatSettings { network: "whatsapp".into(), chat_id: "grp".into(), group: true, digest_hours: 1, notify: Notify::Never })
            .unwrap();
        let grp = s.chat_settings("whatsapp", "grp").unwrap();
        assert_eq!((grp.digest_hours, grp.notify), (1, Notify::Never));
        put(&s, "3", "two", "a", Verdict::Shown);
        s.commit(&msg("whatsapp", "4", "two", "b", "b here"), Commit::Message {
            verdict: Verdict::Shown, policy: Policy::Ai, ai_status: AiStatus::Ok, ai_reason: None, urgency: Some(Urgency::High),
        }).unwrap();
        assert!(s.is_group("whatsapp", "two").unwrap(), "two people wrote");
        assert_eq!(s.chat_messages(View::Inbox, "whatsapp", "two", None, 1).unwrap()[0].urgency, Some(Urgency::High));
    }

    #[test]
    fn a_summary_comes_after_an_hour_of_quiet_or_at_the_latest_after_the_chats_interval() {
        let db = Db::open_memory().unwrap();
        let s = db.account(1);
        let (min, hour, t0) = (60_000, 3_600_000, 1_000_000_000_000_i64);
        let at = |id: i64, t: i64| {
            s.lock().execute("UPDATE messages SET received_at = ?1 WHERE id = ?2", (t, id)).unwrap();
        };
        let quiet = |chat: &str, times: &[i64]| {
            for (i, t) in times.iter().enumerate() {
                at(put_digest_pending(&s, &group_msg(&format!("{chat}{i}"), chat, "anna", "hi")), *t);
            }
        };
        quiet("calm", &[t0, t0 + 30 * min]);
        let due = |now: i64| db.due_digests(now).unwrap().into_iter().map(|(_, _, c)| c).collect::<Vec<_>>();
        assert!(due(t0 + hour).is_empty(), "the last message is only 30 min old");
        assert_eq!(due(t0 + 90 * min), ["calm"], "an hour without messages");

        // A chat that never goes quiet for an hour still gets its summary after its interval (4 h unless set).
        let busy: Vec<i64> = (0..=8).map(|i| t0 + i * 30 * min).collect();
        quiet("busy", &busy);
        assert!(!due(t0 + 4 * hour - min).contains(&"busy".to_owned()), "still talking, and not 4 h yet");
        assert!(due(t0 + 4 * hour).contains(&"busy".to_owned()), "4 h since the first message waiting");
        s.put_chat_settings(&ChatSettings { network: "whatsapp".into(), chat_id: "busy".into(), group: true, digest_hours: 2, notify: Notify::High })
            .unwrap();
        assert!(due(t0 + 2 * hour).contains(&"busy".to_owned()), "a chat set to 2 h");
    }

    #[test]
    fn a_chat_left_unopened_waits_longer_for_each_summary_until_it_is_opened() {
        let db = Db::open_memory().unwrap();
        let s = db.account(1);
        let (hour, mut t) = (3_600_000, 1_000_000_000_000_i64);
        let mut n = 0;
        let mut pending_at = |t: i64| {
            n += 1;
            let id = put_digest_pending(&s, &group_msg(&format!("n{n}"), "news", "anna", "hi"));
            s.lock().execute("UPDATE messages SET received_at = ?1 WHERE id = ?2", (t, id)).unwrap();
            id
        };
        let due = |now: i64| !db.due_digests(now).unwrap().is_empty();
        let summary = || Summary { summary: "news".into(), urgency: Urgency::Low };

        let id = pending_at(t);
        assert!(due(t + hour), "opened (never summarized): an hour of quiet is enough");
        s.record_digest("whatsapp", "news", id, &summary()).unwrap();
        for wait in [8, 16, 24, 48, 168, 168] {
            t += 200 * hour;
            let id = pending_at(t);
            assert!(!due(t + hour), "summaries unseen: no early summary after a quiet hour");
            assert!(!due(t + wait * hour - 1), "waits {wait} h");
            assert!(due(t + wait * hour), "due after {wait} h");
            s.record_digest("whatsapp", "news", id, &summary()).unwrap();
        }

        s.mark_read("whatsapp", "news", n_last(&s)).unwrap();
        t += 200 * hour;
        pending_at(t);
        assert!(due(t + hour), "opening the chat starts over: an hour of quiet again");
    }

    fn n_last(s: &Store) -> i64 {
        s.chat_messages(View::Inbox, "whatsapp", "news", None, 1).unwrap()[0].id
    }

    #[test]
    fn notices_from_the_hubs_own_users_stored_earlier_are_removed() {
        let s = Store::open_memory().unwrap();
        let notice = IncomingMessage { sender_id: "@conduit:hub.local".into(), ..msg("matrix", "$n", "!admin", "@conduit:hub.local", "welcome") };
        s.commit(&notice, Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None })
            .unwrap();
        let elsewhere = IncomingMessage { sender_id: "@friend:matrix.org".into(), ..msg("matrix", "$f", "!f", "@friend:matrix.org", "hi") };
        s.commit(&elsewhere, Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None })
            .unwrap();
        put(&s, "w", "!wa", "from whatsapp", Verdict::Shown);

        assert_eq!(s.forget_hub_notices("@sieve_1_x:hub.local").unwrap(), 1);
        let chats: Vec<String> = s.conversations(View::All, 50).unwrap().into_iter().map(|c| c.chat_id).collect();
        assert_eq!(chats.len(), 2);
        assert!(!chats.contains(&"!admin".to_owned()), "the hub's notice chat is gone");
        assert!(s.list_senders().unwrap().iter().all(|x| x.sender_id != "@conduit:hub.local"), "not a contact either");
    }

    #[test]
    fn digests_come_due_and_cover_what_is_pending() {
        let db = Db::open_memory().unwrap();
        let s = db.account(1);
        let first = put_digest_pending(&s, &group_msg("1", "grp", "anna", "party?"));
        let second = put_digest_pending(&s, &group_msg("2", "grp", "ben", "yes!"));
        put(&s, "3", "dm", "not pending", Verdict::Shown);
        let received = s.chat_messages(View::Inbox, "whatsapp", "grp", None, 10).unwrap().iter().map(|m| m.received_at).max().unwrap();
        let hour = 3_600_000;
        assert!(db.due_digests(received + hour - 1).unwrap().is_empty(), "not quiet for an hour yet");
        assert_eq!(db.due_digests(received + hour).unwrap(), [(1, "whatsapp".to_owned(), "grp".to_owned())]);

        let (pending, omitted, last_id) = s.digest_pending("whatsapp", "grp", 1).unwrap();
        assert_eq!((pending.len(), pending[0].text.as_str(), omitted, last_id), (1, "yes!", 1, second));
        let (all, _, _) = s.digest_pending("whatsapp", "grp", 10).unwrap();
        assert_eq!(all.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["party?", "yes!"], "oldest first");
        assert!(first < second);

        let d = s.record_digest("whatsapp", "grp", last_id, &Summary { summary: "A party".into(), urgency: Urgency::Medium }).unwrap();
        assert_eq!((d.summary.as_str(), d.urgency, d.to_id), ("A party", Urgency::Medium, second));
        assert_eq!(s.latest_digest("whatsapp", "grp").unwrap(), Some(d));
        assert!(db.due_digests(received + 9 * hour).unwrap().is_empty(), "nothing pending any more");
        assert!(s.digest_pending("whatsapp", "grp", 10).unwrap().0.is_empty());
    }

    #[test]
    fn a_device_belongs_to_the_account_that_registered_it_last() {
        let db = Db::open_memory().unwrap();
        let (a, b) = (db.account(1), db.account(2));
        a.add_push_token("phone", "android").unwrap();
        a.add_push_token("tablet", "android").unwrap();
        b.add_push_token("phone", "android").unwrap();
        assert_eq!(a.push_tokens().unwrap(), ["tablet"]);
        assert_eq!(b.push_tokens().unwrap(), ["phone"]);
        a.remove_push_token("phone").unwrap();
        assert_eq!(b.push_tokens().unwrap(), ["phone"], "an account can't remove another's device");
        db.forget_push_token("phone").unwrap();
        assert!(b.push_tokens().unwrap().is_empty());
        a.note_chat("whatsapp", "!fam", Some("Family"), None).unwrap();
        assert_eq!(a.chat_label("whatsapp", "!fam").unwrap().as_deref(), Some("Family"));
        assert_eq!(b.chat_label("whatsapp", "!fam").unwrap(), None);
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
        let db = Db::open_memory().unwrap();
        let s = db.account(1);
        s.insert_message(&msg("w", "1", "c", "a", "x"), Verdict::Hidden, Policy::Ai, AiStatus::Ok, None).unwrap();
        s.insert_message(&msg("w", "2", "c", "a", "y"), Verdict::Shown, Policy::Ai, AiStatus::Ok, None).unwrap();
        assert_eq!(db.purge_hidden_older_than(now_ms() + 1000).unwrap(), 1);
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

    #[test]
    fn accounts_are_isolated() {
        let db = Db::open_memory().unwrap();
        let (a, b) = (db.account(1), db.account(2));
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None };
        let m = msg("whatsapp", "e1", "c", "alice", "hi");
        let Outcome::Stored(stored) = a.commit(&m, c.clone()).unwrap() else { panic!() };
        assert!(matches!(b.commit(&m, c).unwrap(), Outcome::Stored(_)), "same external id is new for another account");
        assert!(a.is_seen("whatsapp", "e1").unwrap() && b.is_seen("whatsapp", "e1").unwrap());
        assert!(b.show_message(stored.id).unwrap().is_none(), "B cannot touch A's message");
        a.upsert_rule(&rule(Scope::Sender, "alice", Policy::Block)).unwrap();
        assert!(b.list_rules().unwrap().is_empty());
        assert_eq!(b.rule_policy(Scope::Sender, "whatsapp", "alice").unwrap(), None);
        assert!(!b.delete_rule(Scope::Sender, "whatsapp", "alice").unwrap());
        a.put_settings(&Settings { default_policy: Policy::Block, ai_instructions: "x".into(), ..Settings::default() }).unwrap();
        assert_eq!(b.settings().unwrap(), Settings::default());
        a.kv_set("k", "a").unwrap();
        assert_eq!(b.kv_get("k").unwrap(), None);
        assert_eq!(a.list_messages(Verdict::Shown, None, 50).unwrap().len(), 1);
        assert_eq!(b.list_messages(Verdict::Shown, None, 50).unwrap().len(), 1);
        assert_eq!(b.list_senders().unwrap().len(), 1);
        a.note_chat("telegram", "!room", Some("Only A"), None).unwrap();
        assert!(b.list_chats().unwrap().iter().all(|c| c.chat_id != "!room"));
        assert_ne!(a.list_messages(Verdict::Shown, None, 50).unwrap()[0].id, b.list_messages(Verdict::Shown, None, 50).unwrap()[0].id);
    }

    #[test]
    fn chats_from_messages_and_names() {
        let s = Store::open_memory().unwrap();
        s.note_chat("whatsapp", "!fam", Some("Family"), Some(true)).unwrap();
        s.note_chat("whatsapp", "!fam", None, None).unwrap();
        let mut m = msg("whatsapp", "e1", "!fam", "mum", "dinner?");
        m.chat_name = None;
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Allow, ai_status: AiStatus::None, ai_reason: None, urgency: None };
        s.commit(&m, c.clone()).unwrap();
        let mut w = msg("telegram", "e2", "!work", "boss", "call me");
        w.chat_name = Some("Work".into());
        s.commit(&w, c).unwrap();
        s.commit(&msg("telegram", "e3", "!work", "spam", "x"), Commit::Blocked).unwrap();
        let chats = s.list_chats().unwrap();
        let fam = chats.iter().find(|c| c.chat_id == "!fam").unwrap();
        assert_eq!((fam.name.as_deref(), fam.network.as_str(), fam.message_count), (Some("Family"), "whatsapp", 1), "name kept, message counted");
        let work = chats.iter().find(|c| c.chat_id == "!work").unwrap();
        assert_eq!((work.name.as_deref(), work.message_count), (Some("Work"), 1), "blocked messages are not counted");
        assert!(s.is_group("whatsapp", "!fam").unwrap(), "the network said so");
        assert!(s.is_group("telegram", "!work").unwrap(), "named apart from its sender");
        s.note_chat("telegram", "!work", None, Some(false)).unwrap();
        assert!(!s.is_group("telegram", "!work").unwrap(), "what the network says wins");
    }

    #[test]
    fn legacy_single_owner_database_is_refused() {
        let dir = std::env::temp_dir().join(format!("sieve-legacy-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        {
            let c = Connection::open(&dir).unwrap();
            c.execute_batch("CREATE TABLE messages (id INTEGER PRIMARY KEY)").unwrap();
        }
        let err = Db::open(&dir).err().expect("v1 database must be refused").to_string();
        assert!(err.contains("older single-owner"), "{err}");
        let _ = std::fs::remove_file(&dir);
        let fresh = std::env::temp_dir().join(format!("sieve-fresh-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&fresh);
        Db::open(&fresh).unwrap();
        Db::open(&fresh).expect("reopening a current database works");
        let _ = std::fs::remove_file(&fresh);
    }

    #[test]
    fn purge_spans_accounts() {
        let db = Db::open_memory().unwrap();
        for acct in [1, 2] {
            db.account(acct).insert_message(&msg("w", "1", "c", "a", "x"), Verdict::Hidden, Policy::Ai, AiStatus::Ok, None).unwrap();
        }
        assert_eq!(db.purge_hidden_older_than(now_ms() + 1000).unwrap(), 2);
    }
}
