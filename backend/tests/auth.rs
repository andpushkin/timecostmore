mod common;

use axum::http::{StatusCode, header};
use base64::Engine;
use common::{Opts, call, register, req};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

fn creds(email: &str, password: &str) -> Option<Value> {
    Some(json!({"email": email, "password": password}))
}

#[tokio::test]
async fn register_login_me_logout() {
    let t = common::app(Opts::default());
    let (s, v) = call(&t.app, req("POST", "/v1/auth/register", None, Some(json!({"email": " Ann@X.io ", "password": "password-123", "name": "Ann"})))).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["account"]["email"], "ann@x.io");
    assert_eq!(v["account"]["has_password"], true);
    let first = v["token"].as_str().unwrap().to_owned();

    let (s, v) = call(&t.app, req("POST", "/v1/auth/login", None, creds("ANN@x.io", "password-123"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let second = v["token"].as_str().unwrap().to_owned();
    assert_ne!(first, second);

    let (s, me) = call(&t.app, req("GET", "/v1/me", Some(&second), None)).await;
    assert_eq!((s, me["email"].as_str(), me["name"].as_str()), (StatusCode::OK, Some("ann@x.io"), Some("Ann")));
    assert!(me.get("password_hash").is_none(), "never exposed");

    assert_eq!(call(&t.app, req("POST", "/v1/auth/logout", Some(&second), None)).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&t.app, req("GET", "/v1/me", Some(&second), None)).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&t.app, req("GET", "/v1/me", Some(&first), None)).await.0, StatusCode::OK, "other session kept");
}

#[tokio::test]
async fn registration_rules() {
    let t = common::app(Opts::default());
    register(&t.app, "a@x.io").await;
    let (s, v) = call(&t.app, req("POST", "/v1/auth/register", None, creds("A@x.io", "password-123"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(call(&t.app, req("POST", "/v1/auth/register", None, creds("b@x.io", "short"))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&t.app, req("POST", "/v1/auth/register", None, creds("not-an-email", "password-123"))).await.0, StatusCode::BAD_REQUEST);

    let closed = common::app(Opts { registration: false, ..Opts::default() });
    let (s, v) = call(&closed.app, req("POST", "/v1/auth/register", None, creds("c@x.io", "password-123"))).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
    let (_, p) = call(&closed.app, req("GET", "/v1/auth/providers", None, None)).await;
    assert_eq!(p, json!({"password": true, "registration": false, "google": false}));
}

#[tokio::test]
async fn wrong_password_and_rate_limit() {
    let t = common::app(Opts::default());
    register(&t.app, "a@x.io").await;
    let (s, v) = call(&t.app, req("POST", "/v1/auth/login", None, creds("a@x.io", "wrong-password"))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s2, v2) = call(&t.app, req("POST", "/v1/auth/login", None, creds("nobody@x.io", "wrong-password"))).await;
    assert_eq!((s2, v2), (s, v), "unknown email looks the same as a wrong password");
    for _ in 0..9 {
        call(&t.app, req("POST", "/v1/auth/login", None, creds("a@x.io", "wrong-password"))).await;
    }
    let (s, _) = call(&t.app, req("POST", "/v1/auth/login", None, creds("a@x.io", "password-123"))).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "even the right password waits after 10 failures");
}

/// Guesses sent in parallel must not slip past the limit (the check and the count are one step).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_guesses_are_still_limited() {
    let t = common::app(Opts::default());
    register(&t.app, "a@x.io").await;
    let guesses = (0..20).map(|_| {
        let app = t.app.clone();
        tokio::spawn(async move { call(&app, req("POST", "/v1/auth/login", None, creds("a@x.io", "wrong-password"))).await.0 })
    });
    let statuses = futures::future::join_all(guesses).await;
    let checked = statuses.iter().filter(|s| *s.as_ref().unwrap() == StatusCode::UNAUTHORIZED).count();
    assert!(checked <= 10, "{checked} passwords were checked; the limit is 10");
}

#[tokio::test]
async fn forwarder_token_ingests_into_its_account_only() {
    let t = common::app(Opts::default());
    let a = common::user(&t, "a@x.io", sieve::model::Policy::Allow).await;
    let b = common::user(&t, "b@x.io", sieve::model::Policy::Allow).await;
    let (s, _) = call(&t.app, req("POST", "/v1/ingest", Some(&a.ingest), Some(common::incoming("e1", "x", "to A")))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (_, v) = call(&t.app, req("GET", "/v1/messages", Some(&a.token), None)).await;
    assert_eq!(v[0]["text"], "to A");
    let (_, v) = call(&t.app, req("GET", "/v1/messages", Some(&b.token), None)).await;
    assert_eq!(v.as_array().unwrap().len(), 0);
    // Rotating replaces the old token.
    let (_, v) = call(&t.app, req("POST", "/v1/ingest-token", Some(&a.token), None)).await;
    assert_ne!(v["token"].as_str().unwrap(), a.ingest);
    assert_eq!(call(&t.app, req("POST", "/v1/ingest", Some(&a.ingest), Some(common::incoming("e2", "x", "y")))).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&t.app, req("POST", "/v1/ingest-token", None, None)).await.0, StatusCode::UNAUTHORIZED);
}

// ---------- Google ----------

fn jwt(claims: Value) -> String {
    let e = |v: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
    format!("{}.{}.{}", e(br#"{"alg":"RS256"}"#), e(claims.to_string().as_bytes()), e(b"sig"))
}

/// Fake Google token endpoint: answers with `claims` and records the form it got.
async fn fake_google(claims: Arc<Mutex<Value>>, seen: Arc<Mutex<Vec<Value>>>) -> String {
    use axum::routing::post;
    let app = axum::Router::new().route(
        "/token",
        post(move |axum::Form(form): axum::Form<std::collections::HashMap<String, String>>| {
            let (claims, seen) = (claims.clone(), seen.clone());
            async move {
                seen.lock().unwrap().push(json!(form));
                if form.get("code").map(String::as_str) != Some("good-code") {
                    return (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "invalid_grant"})));
                }
                (StatusCode::OK, axum::Json(json!({"id_token": jwt(claims.lock().unwrap().clone()), "access_token": "x"})))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn claims(sub: &str, email: &str) -> Value {
    let exp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 600;
    json!({"iss": "https://accounts.google.com", "aud": "cid", "sub": sub, "email": email, "email_verified": true, "exp": exp, "name": "G User"})
}

async fn location(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    let resp = app.clone().oneshot(req("GET", uri, None, None)).await.unwrap();
    let loc = resp.headers().get(header::LOCATION).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
    (resp.status(), loc)
}

fn query(url: &str, key: &str) -> Option<String> {
    reqwest::Url::parse(url).unwrap().query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

struct G {
    t: common::TestApp,
    claims: Arc<Mutex<Value>>,
    seen: Arc<Mutex<Vec<Value>>>,
}

async fn google_app(registration: bool) -> G {
    let claims_ = Arc::new(Mutex::new(claims("g-1", "gina@gmail.com")));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let token_url = fake_google(claims_.clone(), seen.clone()).await;
    let t = common::app(Opts { registration, google: Some(("cid".into(), token_url)), ..Opts::default() });
    G { t, claims: claims_, seen }
}

/// The secret the signing-in app (or browser tab) keeps; only its hash goes to /google/start.
const VERIFIER: &str = "app-verifier-0123456789abcdefghijklmnopqrstu";

fn start_uri(client: &str) -> String {
    format!("/v1/auth/google/start?client={client}&challenge={}", sieve::auth::pkce_challenge(VERIFIER))
}

fn exchange_body(code: &str) -> Option<Value> {
    Some(json!({"code": code, "verifier": VERIFIER}))
}

/// Runs start → callback; returns the final redirect.
async fn sign_in(g: &G, client: &str, code: &str) -> String {
    let (s, to_google) = location(&g.t.app, &start_uri(client)).await;
    assert_eq!(s, StatusCode::FOUND);
    let state = query(&to_google, "state").unwrap();
    let (s, back) = location(&g.t.app, &format!("/v1/auth/google/callback?code={code}&state={state}")).await;
    assert_eq!(s, StatusCode::FOUND);
    back
}

#[tokio::test]
async fn google_web_sign_in_creates_account_and_session() {
    let g = google_app(true).await;
    let (_, p) = call(&g.t.app, req("GET", "/v1/auth/providers", None, None)).await;
    assert_eq!(p["google"], true);

    let (_, to_google) = location(&g.t.app, &start_uri("web")).await;
    assert!(to_google.starts_with("https://accounts.google.test/auth?"), "{to_google}");
    assert_eq!(query(&to_google, "client_id").as_deref(), Some("cid"));
    assert_eq!(query(&to_google, "redirect_uri").as_deref(), Some("https://sieve.test/v1/auth/google/callback"));
    assert_eq!(query(&to_google, "code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(query(&to_google, "prompt"), None, "a returning user is not asked to pick an account again");
    assert_eq!(query(&to_google, "scope").as_deref(), Some("openid email profile"));
    let state = query(&to_google, "state").unwrap();

    let (s, back) = location(&g.t.app, &format!("/v1/auth/google/callback?code=good-code&state={state}")).await;
    assert_eq!(s, StatusCode::FOUND);
    assert!(back.starts_with("https://sieve.test/?auth_code="), "{back}");
    // The verifier sent to Google matches the challenge.
    let form = g.seen.lock().unwrap()[0].clone();
    assert_eq!(sieve::auth::pkce_challenge(form["code_verifier"].as_str().unwrap()), query(&to_google, "code_challenge").unwrap());
    assert_eq!((form["client_secret"].as_str(), form["redirect_uri"].as_str()), (Some("google-secret"), Some("https://sieve.test/v1/auth/google/callback")));

    let code = query(&back, "auth_code").unwrap();
    let (s, v) = call(&g.t.app, req("POST", "/v1/auth/exchange", None, exchange_body(&code))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["account"]["email"].as_str(), v["account"]["google"].as_bool()), (Some("gina@gmail.com"), Some(true)));
    let token = v["token"].as_str().unwrap();
    assert_eq!(call(&g.t.app, req("GET", "/v1/me", Some(token), None)).await.0, StatusCode::OK);
    assert_eq!(call(&g.t.app, req("POST", "/v1/auth/exchange", None, exchange_body(&code))).await.0, StatusCode::UNAUTHORIZED, "single use");
    // The state was single use too.
    let (_, again) = location(&g.t.app, &format!("/v1/auth/google/callback?code=good-code&state={state}")).await;
    assert!(again.is_empty(), "replayed state must not redirect anywhere");

    // Signing in again finds the same account.
    let back = sign_in(&g, "app", "good-code").await;
    assert!(back.starts_with("app.sieve.inbox://auth?code="), "{back}");
    let (_, v2) = call(&g.t.app, req("POST", "/v1/auth/exchange", None, exchange_body(&query(&back, "code").unwrap()))).await;
    assert_eq!(v2["account"]["id"], v["account"]["id"]);
}

#[tokio::test]
async fn google_rejections() {
    let g = google_app(true).await;
    let (s, _) = location(&g.t.app, "/v1/auth/google/callback?code=good-code&state=made-up").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "unknown state");

    let back = sign_in(&g, "web", "bad-code").await;
    assert!(query(&back, "auth_error").is_some(), "{back}");

    g.claims.lock().unwrap()["email_verified"] = json!(false);
    let back = sign_in(&g, "web", "good-code").await;
    assert!(query(&back, "auth_error").unwrap().contains("not verified"), "{back}");

    *g.claims.lock().unwrap() = claims("g-2", "taken@x.io");
    register(&g.t.app, "taken@x.io").await;
    let back = sign_in(&g, "app", "good-code").await;
    assert!(query(&back, "error").unwrap().contains("password"), "{back}");

    let (s, _) = location(&g.t.app, &start_uri("desktop")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = location(&g.t.app, "/v1/auth/google/start?client=web").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "the client's challenge is required");

    let closed = google_app(false).await;
    let back = sign_in(&closed, "web", "good-code").await;
    assert!(query(&back, "auth_error").unwrap().contains("closed"), "{back}");

    let none = common::app(Opts::default());
    assert_eq!(location(&none.app, &start_uri("web")).await.0, StatusCode::NOT_FOUND);
}

/// Login CSRF: a code from someone else's sign-in (e.g. a link they send you) must not sign you in.
#[tokio::test]
async fn google_code_only_works_with_the_verifier_of_the_client_that_started() {
    let g = google_app(true).await;
    let exchange = |body: Value| call(&g.t.app, req("POST", "/v1/auth/exchange", None, Some(body)));

    let code = query(&sign_in(&g, "web", "good-code").await, "auth_code").unwrap();
    let (s, v) = exchange(json!({"code": code})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "verifier missing: {v}");

    let code = query(&sign_in(&g, "web", "good-code").await, "auth_code").unwrap();
    let (s, _) = exchange(json!({"code": code, "verifier": "someone-elses-verifier-0123456789abcdefghij"})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "wrong verifier");
    let (s, _) = exchange(json!({"code": code, "verifier": VERIFIER})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "a code tried with a wrong verifier is spent");

    let code = query(&sign_in(&g, "app", "good-code").await, "code").unwrap();
    assert_eq!(exchange(json!({"code": code, "verifier": VERIFIER})).await.0, StatusCode::OK);
}
