//! Accounts, sessions and forwarder (ingest) tokens.

use crate::model::now_ms;
use crate::store::Db;
use base64::Engine;
use rusqlite::OptionalExtension;
use serde::Serialize;
use sha2::{Digest, Sha256};

pub const DAY_MS: i64 = 86_400_000;
const SESSION_DAYS: i64 = 90;
const EXTEND_BELOW_DAYS: i64 = 60;
/// How long the super account may look into another account per "view" (never extended).
const VIEW_MS: i64 = 12 * 3_600_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: i64,
    pub email: Option<String>,
    pub name: Option<String>,
    pub password_hash: Option<String>,
    pub google_sub: Option<String>,
    pub matrix_user_id: Option<String>,
    pub matrix_created_at: Option<i64>,
    /// The super account: may list every account and open any of them read-only. Needs a password.
    pub admin: bool,
}

/// A signed-in session: whose account, and for a read-only view by the super account, who is looking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionInfo {
    pub account: i64,
    pub viewer: Option<i64>,
}

/// What the app may see about its own account.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AccountInfo {
    pub id: i64,
    pub email: Option<String>,
    pub name: Option<String>,
    pub has_password: bool,
    pub google: bool,
    pub admin: bool,
    /// This session only reads: the super account is viewing the account.
    pub read_only: bool,
}

impl From<&Account> for AccountInfo {
    fn from(a: &Account) -> Self {
        AccountInfo {
            id: a.id,
            email: a.email.clone(),
            name: a.name.clone(),
            has_password: a.password_hash.is_some(),
            google: a.google_sub.is_some(),
            admin: a.admin,
            read_only: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error("an account with this email already exists")]
    EmailTaken,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

/// 256 bits from the OS RNG, base64url without padding (43 chars).
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("OS random number generator");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Tokens are stored only as SHA-256 so a database leak doesn't hand out sessions.
pub fn hash_token(token: &str) -> String {
    let d = Sha256::digest(token.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

const ACCOUNT_COLS: &str =
    "id, email, name, password_hash, google_sub, matrix_user_id, matrix_created_at, admin";

fn row_to_account(r: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        email: r.get(1)?,
        name: r.get(2)?,
        password_hash: r.get(3)?,
        google_sub: r.get(4)?,
        matrix_user_id: r.get(5)?,
        matrix_created_at: r.get(6)?,
        admin: r.get(7)?,
    })
}

impl Db {
    pub fn create_account(
        &self,
        email: Option<&str>,
        password_hash: Option<&str>,
        google_sub: Option<&str>,
        name: Option<&str>,
    ) -> Result<Account, CreateError> {
        let conn = self.lock();
        let r = conn.execute(
            "INSERT INTO accounts (email, password_hash, google_sub, name, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            (email, password_hash, google_sub, name, now_ms()),
        );
        match r {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
                return Err(CreateError::EmailTaken);
            }
            Err(e) => return Err(CreateError::Other(e.into())),
        }
        let id = conn.last_insert_rowid();
        drop(conn);
        Ok(self.get_account(id)?.expect("just inserted"))
    }

    fn account_where(&self, cond: &str, arg: &dyn rusqlite::ToSql) -> anyhow::Result<Option<Account>> {
        Ok(self
            .lock()
            .query_row(&format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE {cond}"), [arg], row_to_account)
            .optional()?)
    }

    pub fn get_account(&self, id: i64) -> anyhow::Result<Option<Account>> {
        self.account_where("id = ?1", &id)
    }

    pub fn account_by_email(&self, email: &str) -> anyhow::Result<Option<Account>> {
        self.account_where("email = ?1", &email)
    }

    pub fn account_by_google_sub(&self, sub: &str) -> anyhow::Result<Option<Account>> {
        self.account_where("google_sub = ?1", &sub)
    }

    /// Records the account's Matrix user. Its password is derived, its access token kept in memory: neither is stored.
    pub fn set_matrix(&self, id: i64, user_id: &str, created_at: i64) -> anyhow::Result<()> {
        self.lock().execute(
            "UPDATE accounts SET matrix_user_id = ?2, matrix_created_at = ?3 WHERE id = ?1",
            (id, user_id, created_at),
        )?;
        Ok(())
    }

    pub fn accounts_with_matrix(&self) -> anyhow::Result<Vec<Account>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare(&format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE matrix_user_id IS NOT NULL ORDER BY id"))?;
        let rows = stmt.query_map([], row_to_account)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// New bearer token for `account`; only its hash is stored.
    pub fn create_session(&self, account: i64) -> anyhow::Result<String> {
        let token = random_token();
        let now = now_ms();
        self.lock().execute(
            "INSERT INTO sessions (token_hash, account_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            (hash_token(&token), account, now, now + SESSION_DAYS * DAY_MS),
        )?;
        Ok(token)
    }

    /// A read-only session on `account` for the super account `viewer`; lasts 12 hours and is never extended.
    pub fn create_view_session(&self, account: i64, viewer: i64) -> anyhow::Result<String> {
        let token = random_token();
        let now = now_ms();
        self.lock().execute(
            "INSERT INTO sessions (token_hash, account_id, created_at, expires_at, viewer_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            (hash_token(&token), account, now, now + VIEW_MS, viewer),
        )?;
        Ok(token)
    }

    /// The session behind a token; extends the account's own sessions while they're used (views expire as made).
    pub fn session(&self, token: &str) -> anyhow::Result<Option<SessionInfo>> {
        let h = hash_token(token);
        let conn = self.lock();
        let row: Option<(i64, i64, Option<i64>)> = conn
            .query_row("SELECT account_id, expires_at, viewer_id FROM sessions WHERE token_hash = ?1", [&h], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let Some((account, expires, viewer)) = row else { return Ok(None) };
        let now = now_ms();
        if expires <= now {
            conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [&h])?;
            return Ok(None);
        }
        if viewer.is_none() && expires - now < EXTEND_BELOW_DAYS * DAY_MS {
            conn.execute("UPDATE sessions SET expires_at = ?2 WHERE token_hash = ?1", (&h, now + SESSION_DAYS * DAY_MS))?;
        }
        Ok(Some(SessionInfo { account, viewer }))
    }

    /// The account a session token belongs to (see [`Db::session`]).
    pub fn session_account(&self, token: &str) -> anyhow::Result<Option<i64>> {
        Ok(self.session(token)?.map(|s| s.account))
    }

    /// Every account, oldest first (for the super account).
    pub fn all_accounts(&self) -> anyhow::Result<Vec<Account>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!("SELECT {ACCOUNT_COLS} FROM accounts ORDER BY id"))?;
        let rows = stmt.query_map([], row_to_account)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Makes `id` the super account (or not). Only an account with a password can be one.
    pub fn set_admin(&self, id: i64, admin: bool) -> anyhow::Result<()> {
        let a = self.get_account(id)?.ok_or_else(|| anyhow::anyhow!("no account {id}"))?;
        if admin && a.password_hash.is_none() {
            anyhow::bail!("{} has no password: the super account signs in with a password", a.email.as_deref().unwrap_or("this account"));
        }
        self.lock().execute("UPDATE accounts SET admin = ?2 WHERE id = ?1", (id, admin))?;
        Ok(())
    }

    pub fn set_password(&self, id: i64, password_hash: &str) -> anyhow::Result<()> {
        self.lock().execute("UPDATE accounts SET password_hash = ?2 WHERE id = ?1", (id, password_hash))?;
        Ok(())
    }

    pub fn delete_session(&self, token: &str) -> anyhow::Result<()> {
        self.lock().execute("DELETE FROM sessions WHERE token_hash = ?1", [hash_token(token)])?;
        Ok(())
    }

    /// Replaces the account's forwarder token; the new one is returned once and stored hashed.
    pub fn rotate_ingest_token(&self, account: i64) -> anyhow::Result<String> {
        let token = random_token();
        self.lock().execute(
            "INSERT INTO ingest_tokens (token_hash, account_id, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (account_id) DO UPDATE SET token_hash = excluded.token_hash, created_at = excluded.created_at",
            (hash_token(&token), account, now_ms()),
        )?;
        Ok(token)
    }

    pub fn ingest_account(&self, token: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .lock()
            .query_row("SELECT account_id FROM ingest_tokens WHERE token_hash = ?1", [hash_token(token)], |r| r.get(0))
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Db;

    #[test]
    fn email_unique_case_insensitive() {
        let db = Db::open_memory().unwrap();
        let a = db.create_account(Some("Ann@Example.com"), Some("hash"), None, Some("Ann")).unwrap();
        assert!(matches!(db.create_account(Some("ann@example.com"), Some("h2"), None, None), Err(CreateError::EmailTaken)));
        assert_eq!(db.account_by_email("ANN@example.COM").unwrap().unwrap().id, a.id);
        assert_eq!(db.get_account(a.id).unwrap().unwrap().name.as_deref(), Some("Ann"));
        let g = db.create_account(Some("g@example.com"), None, Some("google-123"), None).unwrap();
        assert_eq!(db.account_by_google_sub("google-123").unwrap().unwrap().id, g.id);
        assert!(db.account_by_google_sub("other").unwrap().is_none());
    }

    #[test]
    fn sessions_roundtrip_and_expire() {
        let db = Db::open_memory().unwrap();
        let a = db.create_account(Some("a@x.io"), Some("h"), None, None).unwrap();
        let t1 = db.create_session(a.id).unwrap();
        let t2 = db.create_session(a.id).unwrap();
        assert_ne!(t1, t2);
        assert!(t1.len() >= 43, "256-bit token");
        assert_eq!(db.session_account(&t1).unwrap(), Some(a.id));
        assert_eq!(db.session_account("nope").unwrap(), None);
        db.delete_session(&t1).unwrap();
        assert_eq!(db.session_account(&t1).unwrap(), None, "logged out");
        assert_eq!(db.session_account(&t2).unwrap(), Some(a.id), "other sessions survive");
        // Only the hash is stored.
        let stored: i64 = db.lock().query_row("SELECT COUNT(*) FROM sessions WHERE token_hash = ?1", [&t2], |r| r.get(0)).unwrap();
        assert_eq!(stored, 0);
        db.lock().execute("UPDATE sessions SET expires_at = 1", []).unwrap();
        assert_eq!(db.session_account(&t2).unwrap(), None, "expired");
    }

    #[test]
    fn sessions_are_extended_when_used() {
        let db = Db::open_memory().unwrap();
        let a = db.create_account(Some("a@x.io"), Some("h"), None, None).unwrap();
        let t = db.create_session(a.id).unwrap();
        let soon = now_ms() + 10 * DAY_MS;
        db.lock().execute("UPDATE sessions SET expires_at = ?1", [soon]).unwrap();
        assert_eq!(db.session_account(&t).unwrap(), Some(a.id));
        let exp: i64 = db.lock().query_row("SELECT expires_at FROM sessions", [], |r| r.get(0)).unwrap();
        assert!(exp > now_ms() + 80 * DAY_MS);
    }

    #[test]
    fn only_password_accounts_can_be_admins() {
        let db = Db::open_memory().unwrap();
        let p = db.create_account(Some("p@x.io"), Some("h"), None, None).unwrap();
        let g = db.create_account(Some("g@x.io"), None, Some("google-1"), None).unwrap();
        assert!(!p.admin);
        db.set_admin(p.id, true).unwrap();
        assert!(db.get_account(p.id).unwrap().unwrap().admin);
        assert!(db.set_admin(g.id, true).is_err(), "a Google-only account can't be the super account");
        assert!(!db.get_account(g.id).unwrap().unwrap().admin);
        assert!(db.set_admin(999, true).is_err(), "unknown account");
        db.set_admin(p.id, false).unwrap();
        assert!(!db.get_account(p.id).unwrap().unwrap().admin);
        let all: Vec<i64> = db.all_accounts().unwrap().iter().map(|a| a.id).collect();
        assert_eq!(all, [p.id, g.id]);
    }

    #[test]
    fn view_sessions_last_12_hours_and_are_not_extended() {
        let db = Db::open_memory().unwrap();
        let boss = db.create_account(Some("boss@x.io"), Some("h"), None, None).unwrap();
        let u = db.create_account(Some("u@x.io"), Some("h"), None, None).unwrap();
        let own = db.create_session(u.id).unwrap();
        let view = db.create_view_session(u.id, boss.id).unwrap();
        assert_eq!(db.session(&own).unwrap(), Some(SessionInfo { account: u.id, viewer: None }));
        assert_eq!(db.session(&view).unwrap(), Some(SessionInfo { account: u.id, viewer: Some(boss.id) }));
        assert_eq!(db.session_account(&view).unwrap(), Some(u.id));
        let exp = |t: &str| -> i64 {
            db.lock().query_row("SELECT expires_at FROM sessions WHERE token_hash = ?1", [hash_token(t)], |r| r.get(0)).unwrap()
        };
        assert!(exp(&view) <= now_ms() + 12 * 3_600_000 && exp(&view) > now_ms() + 11 * 3_600_000);
        let soon = now_ms() + 3_600_000;
        db.lock().execute("UPDATE sessions SET expires_at = ?1 WHERE token_hash = ?2", (soon, hash_token(&view))).unwrap();
        db.session(&view).unwrap();
        assert_eq!(exp(&view), soon, "using a view doesn't keep it open longer");
    }

    #[test]
    fn ingest_token_rotation_invalidates_old() {
        let db = Db::open_memory().unwrap();
        let a = db.create_account(Some("a@x.io"), Some("h"), None, None).unwrap();
        let b = db.create_account(Some("b@x.io"), Some("h"), None, None).unwrap();
        let t1 = db.rotate_ingest_token(a.id).unwrap();
        let tb = db.rotate_ingest_token(b.id).unwrap();
        assert_eq!(db.ingest_account(&t1).unwrap(), Some(a.id));
        let t2 = db.rotate_ingest_token(a.id).unwrap();
        assert_eq!(db.ingest_account(&t1).unwrap(), None);
        assert_eq!(db.ingest_account(&t2).unwrap(), Some(a.id));
        assert_eq!(db.ingest_account(&tb).unwrap(), Some(b.id));
    }

    #[test]
    fn matrix_identity_is_stored_without_a_token() {
        let db = Db::open_memory().unwrap();
        let a = db.create_account(Some("a@x.io"), Some("h"), None, None).unwrap();
        assert!(db.accounts_with_matrix().unwrap().is_empty());
        db.set_matrix(a.id, "@sieve_1:hs", 42).unwrap();
        let got = db.get_account(a.id).unwrap().unwrap();
        assert_eq!((got.matrix_user_id.as_deref(), got.matrix_created_at), (Some("@sieve_1:hs"), Some(42)));
        assert_eq!(db.accounts_with_matrix().unwrap().len(), 1);
    }

    /// Every text cell in every table, for checking what the database holds.
    fn all_cells(db: &Db) -> Vec<String> {
        let conn = db.lock();
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut cells = Vec::new();
        for t in tables {
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let n = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..n {
                    if let Ok(Some(v)) = row.get::<_, Option<String>>(i) {
                        cells.push(v);
                    }
                }
            }
        }
        cells
    }

    #[test]
    fn database_holds_hashes_not_secrets() {
        let db = Db::open_memory().unwrap();
        let password = "correct-horse-battery";
        let hash = crate::auth::hash_password(password).unwrap();
        let a = db.create_account(Some("a@x.io"), Some(&hash), None, None).unwrap();
        let session = db.create_session(a.id).unwrap();
        let forwarder = db.rotate_ingest_token(a.id).unwrap();
        db.set_matrix(a.id, "@sieve_1:hs", 42).unwrap();
        let cells = all_cells(&db);
        assert!(cells.iter().any(|c| c.starts_with("$argon2id$")), "the password is stored as an Argon2id hash");
        for secret in [password, session.as_str(), forwarder.as_str()] {
            assert!(!cells.iter().any(|c| c.contains(secret)), "{secret} must not be stored");
        }
        assert!(cells.contains(&hash_token(&session)) && cells.contains(&hash_token(&forwarder)), "tokens are stored hashed");
    }
}
