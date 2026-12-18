//! One Matrix user and one sync loop per account, on the private homeserver the bridges use.
//!
//! No Matrix secret is stored: each user's password is derived from the server's secret key
//! ([`matrix::derive_password`]) and access tokens live only in memory. After a restart, or when the
//! homeserver rejects a token, sieve simply signs in again.

use crate::connectors::matrix::{self, MatrixConfig};
use crate::model::now_ms;
use crate::pipeline::Pipeline;
use crate::store::Db;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Hub {
    db: Db,
    pipeline: Arc<Pipeline>,
    homeserver: String,
    registration_token: String,
    secret_key: String,
    prefixes: Vec<(String, String)>,
    http: reqwest::Client,
    running: Mutex<HashSet<i64>>,
    /// Serializes Matrix user creation so two requests can't create two users for one account.
    creating: tokio::sync::Mutex<()>,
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
            creating: tokio::sync::Mutex::new(()),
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
        let _guard = self.creating.lock().await;
        let a = self.db.get_account(account)?.ok_or_else(|| anyhow::anyhow!("no account {account}"))?;
        if let Some(user) = a.matrix_user_id.clone() {
            self.spawn(account, user.clone(), None, a.matrix_created_at.unwrap_or(0));
            return Ok(user);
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

    fn spawn(&self, account: i64, user_id: String, token: Option<String>, min_ts: i64) {
        if !self.running.lock().unwrap_or_else(|e| e.into_inner()).insert(account) {
            return;
        }
        let (http, homeserver, prefixes) = (self.http.clone(), self.homeserver.clone(), self.prefixes.clone());
        let password = matrix::derive_password(&self.secret_key, localpart(&user_id));
        let (store, pipeline) = (self.db.account(account), self.pipeline.clone());
        tokio::spawn(async move {
            let mut token = token;
            let mut backoff = 1u64;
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
                let cfg = MatrixConfig {
                    homeserver: homeserver.clone(),
                    user_id: user_id.clone(),
                    access_token,
                    prefixes: prefixes.clone(),
                    min_ts,
                };
                matrix::run(cfg, store.clone(), pipeline.clone()).await;
                tracing::info!(account, "matrix access token rejected; signing in again");
            }
        });
    }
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
