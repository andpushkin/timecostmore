//! One Matrix user and one sync loop per account, on the private homeserver the bridges use.
//!
//! No Matrix secret is stored: each user's password is derived from the server's secret key
//! ([`matrix::derive_password`]) and access tokens live only in memory. After a restart, or when the
//! homeserver rejects a token, sieve simply signs in again.

use crate::connectors::matrix::{self, MatrixConfig};
use crate::model::now_ms;
use crate::pipeline::Pipeline;
use crate::store::Db;
use axum::body::Bytes;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Previews of pictures fit in a square this many pixels wide.
const THUMB_SIZE: u32 = 800;

pub struct Hub {
    db: Db,
    pipeline: Arc<Pipeline>,
    homeserver: String,
    registration_token: String,
    secret_key: String,
    prefixes: Vec<(String, String)>,
    http: reqwest::Client,
    running: Mutex<HashSet<i64>>,
    /// Per account: the access token its sync loop is using. Sending reuses it, because signing in
    /// again (on the one device) would end the sync loop's token.
    tokens: Arc<Mutex<HashMap<i64, String>>>,
    /// Per account: serializes Matrix user creation so two requests can't create two users for one account,
    /// without making other accounts wait.
    creating: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
}

impl Hub {
    pub fn new(
        db: Db,
        pipeline: Arc<Pipeline>,
        homeserver: String,
        registration_token: String,
        secret_key: String,
        prefixes: Vec<(String, String)>,
    ) -> Self {
        Self {
            db,
            pipeline,
            homeserver,
            registration_token,
            secret_key,
            prefixes,
            http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("client builds"),
            running: Mutex::new(HashSet::new()),
            tokens: Arc::default(),
            creating: Mutex::new(HashMap::new()),
        }
    }

    /// Starts sync loops for every account that already has a Matrix user (at startup); each signs in first.
    pub fn start_all(&self) -> anyhow::Result<usize> {
        let accounts = self.db.accounts_with_matrix()?;
        for a in &accounts {
            self.spawn(a.id, a.matrix_user_id.clone().unwrap_or_default(), None, a.matrix_created_at.unwrap_or(0));
        }
        Ok(accounts.len())
    }

    /// The account's Matrix user id, creating the user (and starting its sync loop) on first use.
    pub async fn ensure(&self, account: i64) -> anyhow::Result<String> {
        if let Some(user) = self.existing(account)? {
            return Ok(user);
        }
        let lock = self.creating.lock().unwrap_or_else(|e| e.into_inner()).entry(account).or_default().clone();
        let _guard = lock.lock().await;
        if let Some(user) = self.existing(account)? {
            return Ok(user); // created while we waited
        }
        let mut suffix = [0u8; 4];
        getrandom::fill(&mut suffix).expect("OS random number generator");
        let username = format!("sieve_{account}_{}", suffix.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let password = matrix::derive_password(&self.secret_key, &username);
        let (user, token) = matrix::register_user(&self.http, &self.homeserver, &self.registration_token, &username, &password).await?;
        if localpart(&user) != username {
            anyhow::bail!("homeserver registered {user}, expected the username {username}");
        }
        let created = now_ms();
        self.db.set_matrix(account, &user, created)?;
        tracing::info!(account, user = %user, "created Matrix user");
        self.spawn(account, user.clone(), Some(token), created);
        Ok(user)
    }

    /// Sends `text` into a bridged room as the account's Matrix user (the bridge passes it on as them).
    pub async fn send_text(&self, account: i64, room: &str, text: &str) -> Result<String, SendError> {
        self.existing(account).map_err(SendError::Failed)?.ok_or(SendError::NotSignedIn)?;
        let token = self.tokens.lock().unwrap_or_else(|e| e.into_inner()).get(&account).cloned().ok_or(SendError::NotSignedIn)?;
        matrix::send_text(&self.http, &self.homeserver, &token, room, text).await.map_err(SendError::Failed)
    }

    /// The file attached to a message (event `event_id` in `room`), as the account's Matrix user. With `thumb`, a
    /// small picture instead: a video's preview frame, or the image scaled down. None: the message has no file.
    pub async fn attachment(&self, account: i64, room: &str, event_id: &str, thumb: bool) -> Result<Option<(String, Bytes)>, SendError> {
        self.existing(account).map_err(SendError::Failed)?.ok_or(SendError::NotSignedIn)?;
        let token = self.tokens.lock().unwrap_or_else(|e| e.into_inner()).get(&account).cloned().ok_or(SendError::NotSignedIn)?;
        let (http, hs) = (&self.http, self.homeserver.as_str());
        let content = matrix::event_content(http, hs, &token, room, event_id).await.map_err(SendError::Failed)?;
        let Some(a) = content.as_ref().and_then(matrix::attachment) else { return Ok(None) };
        // Bridges often upload without a type; the message names it.
        let typed = |file: Option<(String, Bytes)>, named: Option<&str>| {
            file.map(|(ct, b)| match named {
                Some(n) if ct.starts_with("application/octet-stream") => (n.to_owned(), b),
                _ => (ct, b),
            })
        };
        if !thumb {
            let file = matrix::download(http, hs, &token, &a.url, None).await.map_err(SendError::Failed)?;
            return Ok(typed(file, a.mimetype.as_deref()));
        }
        if let Some(t) = &a.thumbnail {
            let file = matrix::download(http, hs, &token, t, None).await.map_err(SendError::Failed)?;
            return Ok(typed(file, Some(a.thumbnail_mimetype.as_deref().unwrap_or("image/jpeg"))));
        }
        if !a.mimetype.as_deref().unwrap_or("image/").starts_with("image/") {
            return Ok(None);
        }
        // Pictures the homeserver can't scale (e.g. some GIFs) come whole.
        match matrix::download(http, hs, &token, &a.url, Some(THUMB_SIZE)).await.map_err(SendError::Failed)? {
            Some(small) => Ok(typed(Some(small), a.mimetype.as_deref())),
            None => Ok(typed(matrix::download(http, hs, &token, &a.url, None).await.map_err(SendError::Failed)?, a.mimetype.as_deref())),
        }
    }

    /// The account's Matrix user if it has one (making sure its sync loop runs).
    fn existing(&self, account: i64) -> anyhow::Result<Option<String>> {
        let a = self.db.get_account(account)?.ok_or_else(|| anyhow::anyhow!("no account {account}"))?;
        Ok(a.matrix_user_id.inspect(|user| self.spawn(account, user.clone(), None, a.matrix_created_at.unwrap_or(0))))
    }

    fn spawn(&self, account: i64, user_id: String, token: Option<String>, min_ts: i64) {
        if !self.running.lock().unwrap_or_else(|e| e.into_inner()).insert(account) {
            return;
        }
        let (http, homeserver, prefixes) = (self.http.clone(), self.homeserver.clone(), self.prefixes.clone());
        let password = matrix::derive_password(&self.secret_key, localpart(&user_id));
        let (store, pipeline, tokens) = (self.db.account(account), self.pipeline.clone(), self.tokens.clone());
        tokio::spawn(async move {
            let mut token = token;
            let mut backoff = 1u64;
            // Grows while the homeserver keeps rejecting fresh tokens; resets once a token works for a while.
            let mut rejected_backoff = 1u64;
            loop {
                let access_token = match token.take() {
                    Some(t) => t,
                    None => match matrix::login_user(&http, &homeserver, &user_id, &password).await {
                        Ok(t) => {
                            backoff = 1;
                            t
                        }
                        Err(e) => {
                            tracing::warn!(account, error = %e, "matrix sign-in failed; retrying in {backoff}s");
                            tokio::time::sleep(Duration::from_secs(backoff)).await;
                            backoff = (backoff * 2).min(300);
                            continue;
                        }
                    },
                };
                tokens.lock().unwrap_or_else(|e| e.into_inner()).insert(account, access_token.clone());
                let cfg = MatrixConfig {
                    homeserver: homeserver.clone(),
                    user_id: user_id.clone(),
                    access_token,
                    prefixes: prefixes.clone(),
                    min_ts,
                };
                let started = std::time::Instant::now();
                matrix::run(cfg, store.clone(), pipeline.clone()).await;
                if started.elapsed() > Duration::from_secs(60) {
                    rejected_backoff = 1;
                }
                tracing::info!(account, "matrix access token rejected; signing in again in {rejected_backoff}s");
                tokio::time::sleep(Duration::from_secs(rejected_backoff)).await;
                rejected_backoff = (rejected_backoff * 2).min(300);
            }
        });
    }
}

#[derive(Debug)]
pub enum SendError {
    /// The account has no Matrix user, or it hasn't signed in yet.
    NotSignedIn,
    Failed(anyhow::Error),
}

/// `sieve_1_ab` from `@sieve_1_ab:server`: the part the password is derived from (known before registering).
fn localpart(user_id: &str) -> &str {
    let s = user_id.strip_prefix('@').unwrap_or(user_id);
    s.split_once(':').map_or(s, |(l, _)| l)
}

#[cfg(test)]
mod tests {
    #[test]
    fn localpart_of_a_user_id() {
        assert_eq!(super::localpart("@sieve_1_ab:example.com"), "sieve_1_ab");
        assert_eq!(super::localpart("@sieve_1_ab:hs:8448"), "sieve_1_ab");
    }
}
