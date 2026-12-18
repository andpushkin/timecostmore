//! One Matrix user and one sync loop per account, on the private homeserver the bridges use.

use crate::connectors::matrix::{self, MatrixConfig};
use crate::model::now_ms;
use crate::pipeline::Pipeline;
use crate::store::Db;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub struct Hub {
    db: Db,
    pipeline: Arc<Pipeline>,
    homeserver: String,
    registration_token: String,
    prefixes: Vec<(String, String)>,
    http: reqwest::Client,
    running: Mutex<HashSet<i64>>,
    /// Serializes Matrix user creation so two requests can't create two users for one account.
    creating: tokio::sync::Mutex<()>,
}

impl Hub {
    pub fn new(db: Db, pipeline: Arc<Pipeline>, homeserver: String, registration_token: String, prefixes: Vec<(String, String)>) -> Self {
        Self {
            db,
            pipeline,
            homeserver,
            registration_token,
            prefixes,
            http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().expect("client builds"),
            running: Mutex::new(HashSet::new()),
            creating: tokio::sync::Mutex::new(()),
        }
    }

    /// Starts sync loops for every account that already has a Matrix user (at startup).
    pub fn start_all(&self) -> anyhow::Result<usize> {
        let accounts = self.db.accounts_with_matrix()?;
        for a in &accounts {
            self.spawn(a.id, a.matrix_user_id.clone().unwrap_or_default(), a.matrix_access_token.clone().unwrap_or_default(), a.matrix_created_at.unwrap_or(0));
        }
        Ok(accounts.len())
    }

    /// The account's Matrix user id, creating the user (and starting its sync loop) on first use.
    pub async fn ensure(&self, account: i64) -> anyhow::Result<String> {
        let _guard = self.creating.lock().await;
        let a = self.db.get_account(account)?.ok_or_else(|| anyhow::anyhow!("no account {account}"))?;
        if let (Some(user), Some(token)) = (a.matrix_user_id.clone(), a.matrix_access_token.clone()) {
            self.spawn(account, user.clone(), token, a.matrix_created_at.unwrap_or(0));
            return Ok(user);
        }
        let mut suffix = [0u8; 4];
        getrandom::fill(&mut suffix).expect("OS random number generator");
        let username = format!("sieve_{account}_{}", suffix.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let (user, token) = matrix::register_user(&self.http, &self.homeserver, &self.registration_token, &username).await?;
        let created = now_ms();
        self.db.set_matrix(account, &user, &token, created)?;
        tracing::info!(account, user = %user, "created Matrix user");
        self.spawn(account, user.clone(), token, created);
        Ok(user)
    }

    fn spawn(&self, account: i64, user_id: String, access_token: String, min_ts: i64) {
        if !self.running.lock().unwrap_or_else(|e| e.into_inner()).insert(account) {
            return;
        }
        let cfg = MatrixConfig { homeserver: self.homeserver.clone(), user_id, access_token, prefixes: self.prefixes.clone(), min_ts };
        tokio::spawn(matrix::run(cfg, self.db.account(account), self.pipeline.clone()));
    }
}
