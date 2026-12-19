//! Passwords, login rate limiting, one-time sign-in codes and Google sign-in (OIDC).

use crate::accounts::random_token;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

pub const MIN_PASSWORD: usize = 10;
pub const MAX_PASSWORD: usize = 1024;
const LIMIT_FAILURES: usize = 10;
const LIMIT_WINDOW_MS: i64 = 15 * 60_000;
const CODE_TTL_MS: i64 = 2 * 60_000;
const STATE_TTL_MS: i64 = 10 * 60_000;
const MAX_PENDING: usize = 10_000;

/// Argon2id with the crate's defaults (19 MiB, 2 passes) and a random salt.
pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("OS random number generator");
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow::anyhow!("salt: {e}"))?;
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| anyhow::anyhow!("hash: {e}"))?.to_string())
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// A valid hash of a random password: verifying against it costs the same as a real account,
/// so response time doesn't reveal which emails are registered.
pub fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| hash_password(&random_token()).expect("hashing works"))
}

/// Lower-cased, trimmed email if it looks like one (local@domain, no spaces, ≤ 254 chars).
pub fn normalize_email(email: &str) -> Option<String> {
    let e = email.trim().to_lowercase();
    let (local, domain) = e.split_once('@')?;
    let ok = !local.is_empty() && !domain.is_empty() && e.len() <= 254 && !e.chars().any(char::is_whitespace) && !domain.contains('@');
    ok.then_some(e)
}

pub fn check_password(password: &str) -> Result<(), String> {
    let n = password.chars().count();
    if n < MIN_PASSWORD {
        return Err(format!("Use at least {MIN_PASSWORD} characters for the password"));
    }
    if n > MAX_PASSWORD {
        return Err("The password is too long".into());
    }
    Ok(())
}

/// Failed password logins per email, kept in memory.
#[derive(Default)]
pub struct LoginLimiter {
    failures: Mutex<HashMap<String, Vec<i64>>>,
}

impl LoginLimiter {
    pub fn failures(&self, email: &str, now: i64) -> usize {
        let mut map = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        let Some(v) = map.get_mut(email) else { return 0 };
        v.retain(|t| now - t < LIMIT_WINDOW_MS);
        v.len()
    }

    /// Counts an attempt and says whether it may proceed, in one step: parallel guesses can't all pass the check
    /// before any of them is counted. A correct password then clears the count ([`Self::succeeded`]).
    pub fn attempt(&self, email: &str, now: i64) -> bool {
        let mut map = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > MAX_PENDING {
            map.retain(|_, v| v.iter().any(|t| now - t < LIMIT_WINDOW_MS));
        }
        let v = map.entry(email.to_owned()).or_default();
        v.retain(|t| now - t < LIMIT_WINDOW_MS);
        if v.len() >= LIMIT_FAILURES {
            return false;
        }
        v.push(now);
        true
    }

    pub fn succeeded(&self, email: &str) {
        self.failures.lock().unwrap_or_else(|e| e.into_inner()).remove(email);
    }
}

/// How many Argon2 runs (19 MiB each) may happen at once; more requests wait their turn.
pub const HASHING_AT_ONCE: usize = 2;
static HASHING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(HASHING_AT_ONCE);

/// Runs CPU- and memory-heavy password hashing off the async thread, a few at a time.
pub async fn hashing<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> anyhow::Result<T> {
    let _permit = HASHING.acquire().await?;
    Ok(tokio::task::spawn_blocking(f).await?)
}

/// One-time codes that hand a fresh session from the Google callback to the app. Each code is bound to the
/// challenge of the client that started the sign-in, so a code that reaches anyone else (a link sent to a victim,
/// another app catching the redirect) is useless without that client's verifier.
#[derive(Default)]
pub struct SignInCodes {
    codes: Mutex<HashMap<String, Issued>>,
}

struct Issued {
    account: i64,
    challenge: String,
    expires: i64,
}

impl SignInCodes {
    pub fn issue(&self, account: i64, challenge: &str, now: i64) -> String {
        let code = random_token();
        let mut map = self.codes.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, i| i.expires > now);
        map.insert(code.clone(), Issued { account, challenge: challenge.to_owned(), expires: now + CODE_TTL_MS });
        code
    }

    /// Single use: the code is spent even when the verifier is wrong.
    pub fn redeem(&self, code: &str, verifier: &str, now: i64) -> Option<i64> {
        let i = self.codes.lock().unwrap_or_else(|e| e.into_inner()).remove(code)?;
        (i.expires > now && pkce_challenge(verifier) == i.challenge).then_some(i.account)
    }
}

/// A client challenge must look like base64url(SHA-256(verifier)).
pub fn valid_challenge(c: &str) -> bool {
    c.len() == 43 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoogleIdentity {
    pub sub: String,
    pub email: String,
    pub name: Option<String>,
}

/// Claims of an ID token received directly from Google's token endpoint over TLS. Per OIDC Core §3.1.3.7
/// TLS stands in for the signature check; issuer, audience, expiry and email verification are checked here.
pub fn google_identity(id_token: &str, client_id: &str, now_secs: i64) -> Result<GoogleIdentity, String> {
    let payload = id_token.split('.').nth(1).ok_or("malformed ID token")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| "malformed ID token")?;
    let c: Value = serde_json::from_slice(&bytes).map_err(|_| "malformed ID token")?;
    if !matches!(c["iss"].as_str(), Some("https://accounts.google.com" | "accounts.google.com")) {
        return Err("ID token from an unexpected issuer".into());
    }
    let aud_ok = match &c["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(list) => list.iter().any(|a| a == client_id),
        _ => false,
    };
    if !aud_ok {
        return Err("ID token for another application".into());
    }
    if c["exp"].as_i64().is_none_or(|exp| exp <= now_secs) {
        return Err("ID token expired".into());
    }
    if !(c["email_verified"] == true || c["email_verified"] == "true") {
        return Err("Your Google email address is not verified".into());
    }
    let sub = c["sub"].as_str().filter(|s| !s.is_empty()).ok_or("ID token without subject")?;
    let email = c["email"].as_str().and_then(normalize_email).ok_or("Google did not share an email address")?;
    Ok(GoogleIdentity { sub: sub.to_owned(), email, name: c["name"].as_str().map(str::to_owned) })
}

pub fn pkce_challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Where to send the browser after Google sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    Web,
    App,
}

/// The phone apps catch this scheme (flutter_web_auth_2).
pub const APP_CALLBACK: &str = "app.sieve.inbox://auth";

struct Pending {
    verifier: String,
    client: ClientKind,
    /// The signing-in client's challenge; the issued code is bound to it.
    client_challenge: String,
    created: i64,
}

pub struct GoogleAuth {
    pub client_id: String,
    client_secret: String,
    auth_url: String,
    token_url: String,
    redirect_uri: String,
    pending: Mutex<HashMap<String, Pending>>,
    http: reqwest::Client,
}

impl GoogleAuth {
    pub fn new(client_id: String, client_secret: String, auth_url: String, token_url: String, public_url: &str) -> Self {
        Self {
            client_id,
            client_secret,
            auth_url,
            token_url,
            redirect_uri: format!("{}/v1/auth/google/callback", public_url.trim_end_matches('/')),
            pending: Mutex::new(HashMap::new()),
            http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().expect("client builds"),
        }
    }

    /// The Google consent URL; remembers state + PKCE verifier for the callback.
    pub fn start(&self, client: ClientKind, client_challenge: &str, now: i64) -> String {
        let (state, verifier) = (random_token(), random_token());
        let challenge = pkce_challenge(&verifier);
        {
            let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.retain(|_, p| now - p.created < STATE_TTL_MS);
            if map.len() >= MAX_PENDING {
                map.clear(); // under a flood, start over rather than grow without bound
            }
            map.insert(state.clone(), Pending { verifier, client, client_challenge: client_challenge.to_owned(), created: now });
        }
        let mut url = reqwest::Url::parse(&self.auth_url).expect("valid auth_url");
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", "openid email profile")
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            // No `prompt`: someone already signed in to Google goes straight through, without choosing again.
            .append_pair("code_challenge_method", "S256");
        url.into()
    }

    /// Consumes `state` (single use): (PKCE verifier for Google, client kind, client challenge). None if unknown or expired.
    pub fn take_state(&self, state: &str, now: i64) -> Option<(String, ClientKind, String)> {
        let p = self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(state)?;
        (now - p.created < STATE_TTL_MS).then_some((p.verifier, p.client, p.client_challenge))
    }

    /// Exchanges the authorization code and returns the verified identity.
    pub async fn finish(&self, code: &str, verifier: &str, now_secs: i64) -> Result<GoogleIdentity, String> {
        let resp = self
            .http
            .post(&self.token_url)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("client_id", &self.client_id),
                ("client_secret", &self.client_secret),
                ("redirect_uri", &self.redirect_uri),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "google token endpoint unreachable");
                "Could not reach Google".to_owned()
            })?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            tracing::warn!(%status, error = %body["error"], "google token exchange failed");
            return Err("Google sign-in failed; please try again".into());
        }
        let id_token = body["id_token"].as_str().ok_or("Google returned no ID token")?;
        google_identity(id_token, &self.client_id, now_secs)
    }
}

/// Everything sign-in needs at request time.
pub struct AuthService {
    pub registration: bool,
    pub public_url: Option<String>,
    /// Where the web app lives, if not at `public_url`.
    pub web_url: Option<String>,
    pub google: Option<GoogleAuth>,
    pub codes: SignInCodes,
    pub limiter: LoginLimiter,
    /// Hashes of session tokens that just signed out, so their open live streams can end.
    pub signed_out: tokio::sync::broadcast::Sender<String>,
}

impl AuthService {
    pub fn new(registration: bool, public_url: Option<String>, google: Option<GoogleAuth>) -> Self {
        Self {
            registration,
            public_url,
            web_url: None,
            google,
            codes: SignInCodes::default(),
            limiter: LoginLimiter::default(),
            signed_out: tokio::sync::broadcast::channel(64).0,
        }
    }

    pub fn with_web_url(mut self, web_url: Option<String>) -> Self {
        self.web_url = web_url;
        self
    }

    /// Where the browser goes after Google: `?auth_code=` / `?auth_error=` for web, `code=` / `error=` for the apps.
    pub fn client_redirect(&self, client: ClientKind, result: Result<&str, &str>) -> String {
        let (base, ok_key, err_key) = match client {
            ClientKind::Web => {
                let web = self.web_url.as_deref().or(self.public_url.as_deref()).unwrap_or("");
                (format!("{}/", web.trim_end_matches('/')), "auth_code", "auth_error")
            }
            ClientKind::App => (APP_CALLBACK.to_owned(), "code", "error"),
        };
        let (k, v) = match result {
            Ok(code) => (ok_key, code),
            Err(msg) => (err_key, msg),
        };
        let mut url = reqwest::Url::parse(&base).expect("valid redirect base");
        url.query_pairs_mut().append_pair(k, v);
        url.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    /// A web app on its own host gets Google sign-ins back there, not on the API host.
    #[test]
    fn web_sign_in_returns_to_the_web_app() {
        let api_only = AuthService::new(true, Some("https://api.example".into()), None);
        let to = api_only.client_redirect(ClientKind::Web, Ok("c1"));
        assert_eq!(to, "https://api.example/?auth_code=c1");
        let split = AuthService::new(true, Some("https://api.example".into()), None).with_web_url(Some("https://app.example/".into()));
        assert_eq!(split.client_redirect(ClientKind::Web, Ok("c1")), "https://app.example/?auth_code=c1");
        assert_eq!(split.client_redirect(ClientKind::Web, Err("no")), "https://app.example/?auth_error=no");
        // The app under a path (a sign-in page at /): back into the app, not to the sign-in page.
        let under = AuthService::new(true, None, None).with_web_url(Some("https://app.example/test".into()));
        assert_eq!(under.client_redirect(ClientKind::Web, Ok("c1")), "https://app.example/test/?auth_code=c1");
    }

    /// Argon2 needs 19 MiB per run: only a few may run at once, however many requests arrive.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn password_hashing_runs_a_few_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MAX: AtomicUsize = AtomicUsize::new(0);
        let jobs = (0..16).map(|_| {
            tokio::spawn(hashing(|| {
                let n = NOW.fetch_add(1, Ordering::SeqCst) + 1;
                MAX.fetch_max(n, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(20));
                NOW.fetch_sub(1, Ordering::SeqCst);
            }))
        });
        for j in futures::future::join_all(jobs).await {
            j.unwrap().unwrap();
        }
        assert!(MAX.load(Ordering::SeqCst) <= HASHING_AT_ONCE, "{} ran at once", MAX.load(Ordering::SeqCst));
    }

    #[test]
    fn an_attempt_counts_before_the_password_is_checked() {
        let l = LoginLimiter::default();
        for _ in 0..10 {
            assert!(l.attempt("a@x.io", 1_000), "first ten attempts may proceed");
        }
        assert!(!l.attempt("a@x.io", 1_000), "the 11th waits, even before any result is known");
        assert!(l.attempt("b@x.io", 1_000), "per email");
        l.succeeded("a@x.io");
        assert!(l.attempt("a@x.io", 1_000), "a correct password clears the count");
        assert!(LoginLimiter::default().attempt("c@x.io", 1_000));
    }

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password(&h, "correct horse battery"));
        assert!(!verify_password(&h, "wrong horse battery"));
        assert!(!verify_password("not a hash", "x"));
        assert_ne!(hash_password("same password!").unwrap(), hash_password("same password!").unwrap(), "salted");
    }

    #[test]
    fn credentials_are_validated() {
        assert_eq!(normalize_email(" Ann@Example.com "), Some("ann@example.com".to_owned()));
        for bad in ["", "ann", "@x.io", "ann@", "a b@x.io", &format!("{}@x.io", "a".repeat(260))] {
            assert_eq!(normalize_email(bad), None, "{bad:?}");
        }
        assert!(check_password("0123456789").is_ok());
        assert!(check_password("short").is_err());
        assert!(check_password(&"x".repeat(1025)).is_err());
    }

    #[test]
    fn limiter_window_passes() {
        let l = LoginLimiter::default();
        for _ in 0..10 {
            l.attempt("a@x.io", 1_000);
        }
        assert!(!l.attempt("a@x.io", 1_000));
        assert!(l.attempt("a@x.io", 1_000 + 15 * 60_000 + 1), "window passes");
        assert_eq!(l.failures("a@x.io", 1_000 + 15 * 60_000 + 1), 1);
    }

    #[test]
    fn sign_in_codes_are_single_use_and_expire() {
        let c = SignInCodes::default();
        let ch = pkce_challenge("v");
        let code = c.issue(7, &ch, 1_000);
        assert_eq!(c.redeem(&code, "v", 1_000), Some(7));
        assert_eq!(c.redeem(&code, "v", 1_000), None, "single use");
        let late = c.issue(8, &ch, 1_000);
        assert_eq!(c.redeem(&late, "v", 1_000 + 2 * 60_000 + 1), None, "expired");
        assert_eq!(c.redeem("unknown", "v", 1_000), None);
        let other = c.issue(9, &ch, 1_000);
        assert_eq!(c.redeem(&other, "w", 1_000), None, "another client's verifier");
        assert!(valid_challenge(&ch) && !valid_challenge("short") && !valid_challenge(&format!("{}=", &ch[..42])));
    }

    fn jwt(claims: serde_json::Value) -> String {
        let e = |v: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        format!("{}.{}.{}", e(br#"{"alg":"RS256"}"#), e(claims.to_string().as_bytes()), e(b"sig"))
    }

    #[test]
    fn google_id_token_checks() {
        let now = 1_800_000_000;
        let good = serde_json::json!({"iss": "https://accounts.google.com", "aud": "cid", "sub": "123",
            "email": "Ann@Gmail.com", "email_verified": true, "exp": now + 60, "name": "Ann"});
        let id = google_identity(&jwt(good.clone()), "cid", now).unwrap();
        assert_eq!(id, GoogleIdentity { sub: "123".into(), email: "ann@gmail.com".into(), name: Some("Ann".into()) });
        let with = |k: &str, v: serde_json::Value| {
            let mut c = good.clone();
            c[k] = v;
            google_identity(&jwt(c), "cid", now)
        };
        assert!(with("iss", "https://evil.example".into()).is_err());
        assert!(with("aud", "other-client".into()).is_err());
        assert!(with("aud", serde_json::json!(["other", "cid"])).is_ok(), "aud may be a list");
        assert!(with("exp", (now - 1).into()).is_err());
        assert!(with("email_verified", false.into()).is_err());
        assert!(with("email_verified", "true".into()).is_ok());
        assert!(with("sub", "".into()).is_err());
        assert!(google_identity("garbage", "cid", now).is_err());
    }

    #[test]
    fn pkce_challenge_is_s256() {
        // RFC 7636 appendix B test vector.
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
