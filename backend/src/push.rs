//! Push notifications to the Android app through Firebase Cloud Messaging (HTTP v1 API).
//!
//! The server needs two files from the Firebase console, given as environment variables (the JSON itself, or
//! base64 of it): `SIEVE_FCM_SERVICE_ACCOUNT` (a service account key, to send) and `SIEVE_FCM_GOOGLE_SERVICES`
//! (the Android app's google-services.json, whose public values the app fetches from `GET /v1/push/config`).
//! Whatever deserves a notification under a chat's "notify" setting (see [`notification`]) is pushed to every
//! device the account registered; Firebase forgets devices that uninstalled the app, and so does Sieve.

use crate::model::*;
use crate::pipeline::LiveEvent;
use crate::store::{Db, Store};
use base64::Engine;
use serde::Serialize;
use std::sync::Arc;

/// The Android app's package name, as registered in Firebase.
pub const ANDROID_PACKAGE: &str = "app.sieve.sieve_inbox";
/// Android notification channel the app creates for messages.
pub const ANDROID_CHANNEL: &str = "messages";
const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const MAX_BODY_CHARS: usize = 400;

/// A Firebase service account: who sends, and its signing key.
pub struct ServiceAccount {
    pub project_id: String,
    pub client_email: String,
    pub token_uri: String,
    key: ring::signature::RsaKeyPair,
}

impl ServiceAccount {
    pub fn from_json(text: &str) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        struct Raw {
            project_id: String,
            client_email: String,
            private_key: String,
            #[serde(default = "default_token_uri")]
            token_uri: String,
        }
        fn default_token_uri() -> String {
            "https://oauth2.googleapis.com/token".into()
        }
        let raw: Raw = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("service account JSON: {e}"))?;
        let body: String = raw.private_key.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = base64::engine::general_purpose::STANDARD.decode(body.trim())?;
        let key = ring::signature::RsaKeyPair::from_pkcs8(&der).map_err(|e| anyhow::anyhow!("service account private_key: {e}"))?;
        Ok(Self { project_id: raw.project_id, client_email: raw.client_email, token_uri: raw.token_uri, key })
    }

    /// A signed JWT asking Google for a Firebase Messaging access token (valid an hour from `now`, in seconds).
    pub(crate) fn assertion(&self, now: i64) -> anyhow::Result<String> {
        let b64 = |v: &serde_json::Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
        let header = serde_json::json!({"alg": "RS256", "typ": "JWT"});
        let claims = serde_json::json!({"iss": self.client_email, "scope": SCOPE, "aud": self.token_uri, "iat": now, "exp": now + 3600});
        let signing_input = format!("{}.{}", b64(&header), b64(&claims));
        let mut sig = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), signing_input.as_bytes(), &mut sig)
            .map_err(|_| anyhow::anyhow!("could not sign the token request"))?;
        Ok(format!("{signing_input}.{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig)))
    }
}

/// What the Android app needs to register with Firebase (public values from google-services.json).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AndroidApp {
    pub api_key: String,
    pub app_id: String,
    pub sender_id: String,
    pub project_id: String,
}

impl AndroidApp {
    /// Picks the client for [`ANDROID_PACKAGE`] out of a google-services.json.
    pub fn from_google_services(text: &str) -> anyhow::Result<Self> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("google-services.json: {e}"))?;
        let client = v["client"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["client_info"]["android_client_info"]["package_name"] == ANDROID_PACKAGE)
            .ok_or_else(|| anyhow::anyhow!("google-services.json has no Android app {ANDROID_PACKAGE}"))?;
        let s = |x: &serde_json::Value, what: &str| x.as_str().map(str::to_owned).ok_or_else(|| anyhow::anyhow!("google-services.json: no {what}"));
        Ok(Self {
            api_key: s(&client["api_key"][0]["current_key"], "api_key")?,
            app_id: s(&client["client_info"]["mobilesdk_app_id"], "mobilesdk_app_id")?,
            sender_id: s(&v["project_info"]["project_number"], "project_number")?,
            project_id: s(&v["project_info"]["project_id"], "project_id")?,
        })
    }
}

/// An environment value holding a JSON file: the JSON itself, or base64 of it.
pub fn json_from_env(value: &str) -> anyhow::Result<String> {
    let v = value.trim();
    if v.starts_with('{') {
        return Ok(v.to_owned());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(v.split_whitespace().collect::<String>())?;
    Ok(String::from_utf8(bytes)?)
}

/// Push set up from the environment: the sender and the app's config, or None when not configured.
pub fn from_env(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<(Fcm, AndroidApp)>> {
    let get = |k: &str| get(k).filter(|v| !v.trim().is_empty());
    match (get("SIEVE_FCM_SERVICE_ACCOUNT"), get("SIEVE_FCM_GOOGLE_SERVICES")) {
        (None, None) => Ok(None),
        (Some(sa), Some(gs)) => {
            let sa = ServiceAccount::from_json(&json_from_env(&sa)?)?;
            let app = AndroidApp::from_google_services(&json_from_env(&gs)?)?;
            if sa.project_id != app.project_id {
                anyhow::bail!("the service account is for Firebase project {} but google-services.json for {}", sa.project_id, app.project_id);
            }
            Ok(Some((Fcm::new(sa, None), app)))
        }
        _ => anyhow::bail!("push needs both SIEVE_FCM_SERVICE_ACCOUNT and SIEVE_FCM_GOOGLE_SERVICES"),
    }
}

/// A notification: the chat's name, what was said, and a tag so a newer one for the chat replaces the older.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    pub title: String,
    pub body: String,
    pub tag: String,
}

/// The notification a live event deserves under its chat's "notify" setting, if any. A group message waiting
/// for its summary never notifies; the summary may. Received-and-shown messages only.
pub fn notification(store: &Store, ev: &LiveEvent) -> anyhow::Result<Option<Push>> {
    let (network, chat) = match ev {
        LiveEvent::Message(m) => (&m.msg.network, &m.msg.chat_id),
        LiveEvent::Digest(d) => (&d.network, &d.chat_id),
    };
    let settings = store.chat_settings(network, chat)?;
    let label = store.chat_label(network, chat)?;
    let cut = |s: &str| -> String {
        let s = s.replace('\n', " ");
        if s.chars().count() > MAX_BODY_CHARS { s.chars().take(MAX_BODY_CHARS).collect::<String>() + "…" } else { s }
    };
    let tag = format!("{network}|{chat}");
    Ok(match ev {
        LiveEvent::Message(m) => {
            if m.verdict != Verdict::Shown || m.ai_status == AiStatus::Digest || !settings.notify.allows(m.urgency) {
                return Ok(None);
            }
            let sender = m.msg.sender_name.clone().unwrap_or_else(|| m.msg.sender_id.clone());
            let title = label.or_else(|| m.msg.chat_name.clone()).unwrap_or_else(|| sender.clone());
            let body = if settings.group { format!("{sender}: {}", m.msg.text) } else { m.msg.text.clone() };
            Some(Push { title, body: cut(&body), tag })
        }
        LiveEvent::Digest(d) => {
            if !settings.notify.allows(Some(d.urgency)) {
                return Ok(None);
            }
            Some(Push { title: format!("{} · summary", label.unwrap_or_else(|| chat.clone())), body: cut(&d.summary), tag })
        }
    })
}

/// What became of one push.
#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    /// The device is gone (app uninstalled, token expired): forget it.
    Gone,
}

/// Sends pushes with a service account, keeping its access token until shortly before it expires.
pub struct Fcm {
    http: reqwest::Client,
    sa: ServiceAccount,
    base_url: String,
    token: tokio::sync::Mutex<Option<(String, i64)>>,
}

impl Fcm {
    /// `base_url`: the FCM API (default https://fcm.googleapis.com), for tests.
    pub fn new(sa: ServiceAccount, base_url: Option<String>) -> Self {
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().unwrap_or_default();
        Self { http, sa, base_url: base_url.unwrap_or_else(|| "https://fcm.googleapis.com".into()), token: Default::default() }
    }

    async fn access_token(&self) -> anyhow::Result<String> {
        let mut cached = self.token.lock().await;
        let now = now_ms() / 1000;
        if let Some((t, expires)) = cached.as_ref()
            && *expires - 300 > now
        {
            return Ok(t.clone());
        }
        let body = format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={}", self.sa.assertion(now)?);
        let resp = self
            .http
            .post(&self.sa.token_uri)
            .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await?;
        let status = resp.status();
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        let Some(token) = v["access_token"].as_str().filter(|_| status.is_success()) else {
            anyhow::bail!("Google refused the service account ({status}): {}", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or(""));
        };
        *cached = Some((token.to_owned(), now + v["expires_in"].as_i64().unwrap_or(3600)));
        Ok(token.to_owned())
    }

    pub async fn send(&self, device: &str, p: &Push) -> anyhow::Result<Delivery> {
        let body = serde_json::json!({"message": {
            "token": device,
            "notification": {"title": p.title, "body": p.body},
            "android": {
                "priority": "HIGH",
                "collapse_key": p.tag,
                "notification": {"channel_id": ANDROID_CHANNEL, "tag": p.tag, "icon": "ic_notification"}
            }
        }});
        let url = format!("{}/v1/projects/{}/messages:send", self.base_url.trim_end_matches('/'), self.sa.project_id);
        let resp = self.http.post(url).bearer_auth(self.access_token().await?).json(&body).send().await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(Delivery::Sent);
        }
        let text = resp.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::NOT_FOUND || text.contains("UNREGISTERED") {
            return Ok(Delivery::Gone);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            *self.token.lock().await = None;
        }
        anyhow::bail!("FCM answered {status}: {}", text.chars().take(300).collect::<String>())
    }

    /// Sends `p` to every device of `store`'s account; forgets devices that are gone. Returns how many got it.
    pub async fn deliver(&self, store: &Store, p: &Push) -> usize {
        let devices = match store.push_tokens() {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(error = %e, "could not list push devices");
                return 0;
            }
        };
        let mut sent = 0;
        for device in devices {
            match self.send(&device, p).await {
                Ok(Delivery::Sent) => sent += 1,
                Ok(Delivery::Gone) => {
                    if let Err(e) = store.db().forget_push_token(&device) {
                        tracing::warn!(error = %e, "could not forget a push device");
                    }
                }
                Err(e) => tracing::warn!(account = store.account_id(), error = %e, "push failed"),
            }
        }
        sent
    }

    /// Pushes, until the pipeline ends, whatever deserves a notification.
    pub async fn run(self: Arc<Self>, db: Db, mut rx: tokio::sync::broadcast::Receiver<(i64, LiveEvent)>) {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            let (account, ev) = match rx.recv().await {
                Ok(x) => x,
                Err(RecvError::Lagged(n)) => {
                    tracing::warn!(skipped = n, "push fell behind; some notifications skipped");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            let store = db.account(account);
            match notification(&store, &ev) {
                Ok(Some(p)) => {
                    self.deliver(&store, &p).await;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "could not decide a notification"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::msg;

    /// A throwaway RSA key made for these tests only (PKCS#8, base64 DER); it signs nothing real.
    const TEST_KEY: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC4yyNqLKkGNNg6b6ppDjQL3gZDFGCLVgi4B9zfzw1YcA4uAiI94h1LL/3k8ISuDVErFFNeAhEVXFYqCleIyVR53SlNUifqSX7KJOJ25QKWUKsxk9xA4u2Y5bcI/J39w4dnOvQbOlkhV7XHsshrF3ygG2qaAdTseCsvnhQxlYNitlfh456Yw958lQLe+RwHmTBGqfyw8qLUx+9qjkt2m2R+q/fUEKaPfQPBpb6jkOE4laQHaEeDTa4s4j/GdE3smccix06G0NGTYAE57TDNu0i7PYvsMtEAAL8tH7/B8JDo2a/VRHqD643DovhJfHtMaCQJfrEDxlZYpGYrueh2Ze2/AgMBAAECggEASKdBTMCzUafcLZlyl+xIJTRNJPlxfca9FdGtkubeedtQj+Ex4j+wwbtkKKsxlxbQR04t+sN4QPw1OkEnqjVxu5nq36YB4Hi12zcGPLWMP1oG/K6EBZTS0m7aeDON0FQcO8dvavcVTOklpJaTeptY2b/9uQAoXTJf1FBj4xzD875O7bXYkCM8hupVHKfM7SWnGGAgF8KwZpNmiSS1lUb/H+zUkEYmq/NqDqjFaQgDOQ6I6Bym15Htsc9RA+yC+1xHPM8U1r/LT7SDW463DbazFDeZ8Cn6WHR8jh+zRWdPnwFXV9Qm/G2JzEtBv9k+NaTD1DOwY20ahM19ztbZ9oNDGQKBgQDk5FfGG8uRwrd1reElwqnrChaGfkFjN+DIaE70D1Dzeghz1tXi+BXCin6D+ArjAcy3lwa70KZXeWP4PK2eygXGYNXooQZ/0Pj76PY7JPf9HQ+mzmZQ8PJLB2aB2N4xGtyZ20JXdFwa8pTID67tMKii0qNa7QcFfOYIlNn0gpolJwKBgQDOrcwVyiUd2Cy575XlqGgqrx0mySBLbawPgtvG1r6++1l/Qkc/lX6xNheEA9RwtWnoLN1UwMTnW6EvJj+Hcw/kJxtX/+yL0Rk9sugt+84kVEm+CG8CGUWOIyC/6zjS7Dox5fa5GWGYL20UrcxxF95ZcsCGVsGP0d9qHpr+UPfBqQKBgG+vY4zM/zWuVypan6N3KsX+9CLH9EvfdhUToILB/nPvNbSgPVk0SBnWzgjCvT0rIaLrVGPMWX4RQ1Ba+zShytOTaIzMFYnEg9kXQR522XJt/bccuxv/lZo6kDAHi9NWEhIYxHQ72L1lZGeCD4640XAxa3fwdB6fZPcG+pquJ1y9AoGAS0VImnbwZZohT+ZNtUJMDZ+RAlslg9MBYvTJjfUPqwZnZc2BnUqYxXlpvw6WBCZN19zfDsrV61yXq1BGutHQ68rCTp5KS/FvO+U4YebfAKQh5y+zHhSOHGH2v26vV0HpP9r8rBTuUjqTg4B4gIes1u7P5x0ZiYNp1oAm+pAKa2ECgYEA11UtB4jAXfLSi5XO4eLn/NJZZpnDlHcY8ftxJnRh6atR95h1hYwam/RcUZT/eCvUaQQ+31iuPnUDIIfaGkLI/cCaAqAmhSFiq75cNZpd3PCQyIFGYYP3qu86G3xFTgIsatLdHegrOYxzCr+YPltO0FPrhmooBOxOdjLFhMSaj6g=";

    fn service_account(token_uri: &str) -> String {
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            TEST_KEY.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("\n"));
        serde_json::json!({"type": "service_account", "project_id": "test-proj", "client_email": "push@test-proj.iam.gserviceaccount.com",
                           "private_key": pem, "token_uri": token_uri}).to_string()
    }

    fn google_services() -> String {
        serde_json::json!({
            "project_info": {"project_number": "123456", "project_id": "test-proj"},
            "client": [
                {"client_info": {"mobilesdk_app_id": "1:123456:android:other", "android_client_info": {"package_name": "com.other"}},
                 "api_key": [{"current_key": "wrong"}]},
                {"client_info": {"mobilesdk_app_id": "1:123456:android:abc", "android_client_info": {"package_name": ANDROID_PACKAGE}},
                 "api_key": [{"current_key": "AIza-test"}]}
            ]
        }).to_string()
    }

    #[test]
    fn the_token_request_is_a_jwt_signed_by_the_service_account() {
        let sa = ServiceAccount::from_json(&service_account("https://oauth2.test/token")).unwrap();
        let jwt = sa.assertion(1_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        let decode = |s: &str| -> serde_json::Value { serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s).unwrap()).unwrap() };
        assert_eq!(decode(parts[0])["alg"], "RS256");
        let claims = decode(parts[1]);
        assert_eq!((claims["iss"].as_str(), claims["aud"].as_str(), claims["scope"].as_str()),
            (Some("push@test-proj.iam.gserviceaccount.com"), Some("https://oauth2.test/token"), Some(SCOPE)));
        assert_eq!((claims["iat"].as_i64(), claims["exp"].as_i64()), (Some(1_000), Some(4_600)));
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        let public = ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, sa.key.public().as_ref());
        public.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).expect("signature verifies");
        assert!(ServiceAccount::from_json(r#"{"project_id":"p","client_email":"e","private_key":"bm9wZQ=="}"#).is_err());
    }

    #[test]
    fn the_app_config_is_the_android_clients_and_files_come_as_json_or_base64() {
        let app = AndroidApp::from_google_services(&google_services()).unwrap();
        assert_eq!(app, AndroidApp { api_key: "AIza-test".into(), app_id: "1:123456:android:abc".into(), sender_id: "123456".into(), project_id: "test-proj".into() });
        let b64 = base64::engine::general_purpose::STANDARD.encode(google_services());
        assert_eq!(json_from_env(&b64).unwrap(), google_services());
        let env = |sa: Option<String>, gs: Option<String>| move |k: &str| match k {
            "SIEVE_FCM_SERVICE_ACCOUNT" => sa.clone(),
            "SIEVE_FCM_GOOGLE_SERVICES" => gs.clone(),
            _ => None,
        };
        assert!(from_env(env(None, None)).unwrap().is_none(), "off unless configured");
        assert!(from_env(env(Some(service_account("https://t")), None)).is_err(), "half a setup is an error");
        let (_, app) = from_env(env(Some(service_account("https://t")), Some(b64))).unwrap().unwrap();
        assert_eq!(app.project_id, "test-proj");
        let other = google_services().replace("test-proj", "elsewhere");
        assert!(from_env(env(Some(service_account("https://t")), Some(other))).is_err(), "both files from one project");
    }

    fn stored(store: &Store, m: IncomingMessage, ai_status: AiStatus, urgency: Option<Urgency>) -> LiveEvent {
        let c = Commit::Message { verdict: Verdict::Shown, policy: Policy::Ai, ai_status, ai_reason: None, urgency };
        match store.commit(&m, c).unwrap() {
            Outcome::Stored(s) => LiveEvent::Message(s),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn notifications_follow_the_chats_setting() {
        let store = Store::open_memory().unwrap();
        let direct = stored(&store, msg("whatsapp", "1", "mom", "mom", "Call me"), AiStatus::Ok, Some(Urgency::Low));
        let p = notification(&store, &direct).unwrap().unwrap();
        assert_eq!((p.title.as_str(), p.body.as_str(), p.tag.as_str()), ("Name mom", "Call me", "whatsapp|mom"));

        let fam = |ext: &str, text: &str| IncomingMessage { chat_name: Some("Family".into()), ..msg("whatsapp", ext, "fam", "dad", text) };
        let waiting = stored(&store, fam("2", "hi all"), AiStatus::Digest, None);
        assert!(notification(&store, &waiting).unwrap().is_none(), "waits for the summary");
        let mut s = store.chat_settings("whatsapp", "fam").unwrap();
        s.digest_hours = 0;
        store.put_chat_settings(&s).unwrap();
        let medium = stored(&store, fam("3", "dinner?"), AiStatus::Ok, Some(Urgency::Medium));
        assert!(notification(&store, &medium).unwrap().is_none(), "groups notify for high urgency only by default");
        let high = stored(&store, fam("4", &"fire! ".repeat(200)), AiStatus::Ok, Some(Urgency::High));
        let p = notification(&store, &high).unwrap().unwrap();
        assert!(p.title == "Family" && p.body.starts_with("Name dad: fire!") && p.body.chars().count() <= MAX_BODY_CHARS + 1, "{p:?}");

        let d = store.record_digest("whatsapp", "fam", 4, &crate::classifier::Summary { summary: "Dad needs help".into(), urgency: Urgency::High }).unwrap();
        assert_eq!(notification(&store, &LiveEvent::Digest(d)).unwrap().unwrap().title, "Family · summary");
        let sent = store.record_sent("whatsapp", "mom", None, "$x", "ok").unwrap();
        assert!(notification(&store, &LiveEvent::Message(sent)).unwrap().is_none(), "my own replies don't notify");
    }

    /// A fake Google: hands out access tokens and accepts pushes, except to the device "gone".
    async fn fake_google() -> (String, Arc<std::sync::Mutex<Vec<serde_json::Value>>>, Arc<std::sync::atomic::AtomicUsize>) {
        use axum::extract::Request;
        let pushes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tokens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (p, t) = (pushes.clone(), tokens.clone());
        let app = axum::Router::new().fallback(move |req: Request| {
            let (p, t) = (p.clone(), t.clone());
            async move {
                use axum::response::IntoResponse;
                let path = req.uri().path().to_owned();
                let auth = req.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
                let body = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                if path == "/token" {
                    assert!(String::from_utf8_lossy(&body).contains("grant-type%3Ajwt-bearer&assertion=ey"));
                    t.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return axum::Json(serde_json::json!({"access_token": "at-1", "expires_in": 3600})).into_response();
                }
                assert_eq!(path, "/v1/projects/test-proj/messages:send");
                assert_eq!(auth.as_deref(), Some("Bearer at-1"));
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                if v["message"]["token"] == "gone" {
                    return (axum::http::StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error": {"status": "NOT_FOUND",
                        "details": [{"errorCode": "UNREGISTERED"}]}}))).into_response();
                }
                p.lock().unwrap().push(v);
                axum::Json(serde_json::json!({"name": "projects/test-proj/messages/1"})).into_response()
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, pushes, tokens)
    }

    #[tokio::test]
    async fn pushes_reach_every_device_of_the_account_and_gone_devices_are_forgotten() {
        let (url, pushes, tokens) = fake_google().await;
        let fcm = Fcm::new(ServiceAccount::from_json(&service_account(&format!("{url}/token"))).unwrap(), Some(url));
        let db = Db::open_memory().unwrap();
        let (me, other) = (db.account(1), db.account(2));
        me.add_push_token("phone", "android").unwrap();
        me.add_push_token("gone", "android").unwrap();
        other.add_push_token("theirs", "android").unwrap();
        let p = Push { title: "Mom".into(), body: "Call me".into(), tag: "whatsapp|mom".into() };
        assert_eq!(fcm.deliver(&me, &p).await, 1);
        assert_eq!(fcm.deliver(&me, &p).await, 1);
        assert_eq!(me.push_tokens().unwrap(), ["phone"], "the gone device is forgotten");
        assert_eq!(tokens.load(std::sync::atomic::Ordering::SeqCst), 1, "the access token is reused");
        let sent = pushes.lock().unwrap()[0].clone();
        assert_eq!(sent["message"]["token"], "phone");
        assert_eq!((sent["message"]["notification"]["title"].as_str(), sent["message"]["notification"]["body"].as_str()), (Some("Mom"), Some("Call me")));
        assert_eq!(sent["message"]["android"]["notification"]["tag"], "whatsapp|mom");
        assert_eq!(sent["message"]["android"]["notification"]["channel_id"], ANDROID_CHANNEL);
    }

    #[tokio::test]
    async fn the_pipelines_events_are_pushed_when_they_deserve_it() {
        let (url, pushes, _) = fake_google().await;
        let fcm = Arc::new(Fcm::new(ServiceAccount::from_json(&service_account(&format!("{url}/token"))).unwrap(), Some(url)));
        let db = Db::open_memory().unwrap();
        let store = db.account(1);
        store.put_settings(&Settings { default_policy: Policy::Allow, ..Settings::default() }).unwrap();
        store.add_push_token("phone", "android").unwrap();
        let pipeline = crate::pipeline::Pipeline::new(Arc::new(crate::classifier::Fixed::new(Err(crate::classifier::ClassifyError::Disabled("x".into())))));
        tokio::spawn(fcm.run(db.clone(), pipeline.subscribe()));
        let group = IncomingMessage { chat_name: Some("Family".into()), ..msg("whatsapp", "g1", "fam", "dad", "hi all") };
        pipeline.process(&store, group).await.unwrap();
        pipeline.process(&store, msg("whatsapp", "d1", "mom", "mom", "Call me")).await.unwrap();
        for _ in 0..50 {
            if !pushes.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let sent = pushes.lock().unwrap().clone();
        assert_eq!(sent.len(), 1, "the group message waits for its summary: {sent:?}");
        assert_eq!(sent[0]["message"]["notification"]["body"], "Call me");
    }
}
