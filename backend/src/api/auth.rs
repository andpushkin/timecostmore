//! Sign-up, sign-in (password and Google), sessions and forwarder tokens.

use super::{ApiError, ApiResult, AppState, Session};
use crate::accounts::{AccountInfo, CreateError};
use crate::auth::{ClientKind, GoogleIdentity, check_password, dummy_hash, hash_password, normalize_email, verify_password};
use crate::model::now_ms;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{Value, json};

const BAD_LOGIN: &str = "Wrong email or password";

fn signed_in(s: &AppState, account: &crate::accounts::Account) -> ApiResult<Value> {
    let token = s.db.create_session(account.id)?;
    Ok(json!({"token": token, "account": AccountInfo::from(account)}))
}

/// Argon2 is CPU- and memory-heavy: off the (single) async thread, a few at a time.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    crate::auth::hashing(f).await.map_err(ApiError::from)
}

pub async fn providers(State(s): State<AppState>) -> Json<Value> {
    Json(json!({"password": true, "registration": s.auth.registration, "google": s.auth.google.is_some()}))
}

#[derive(Deserialize)]
pub struct RegisterBody {
    email: String,
    password: String,
    name: Option<String>,
}

pub async fn register(State(s): State<AppState>, Json(b): Json<RegisterBody>) -> ApiResult<Response> {
    if !s.auth.registration {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "Registration is closed on this server"));
    }
    let email = normalize_email(&b.email).ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Enter a valid email address"))?;
    check_password(&b.password).map_err(|m| ApiError::new(StatusCode::BAD_REQUEST, m))?;
    let name = b.name.map(|n| n.trim().chars().take(100).collect::<String>()).filter(|n| !n.is_empty());
    let hash = blocking(move || hash_password(&b.password)).await??;
    let account = match s.db.create_account(Some(&email), Some(&hash), None, name.as_deref()) {
        Ok(a) => a,
        Err(CreateError::EmailTaken) => return Err(ApiError::new(StatusCode::CONFLICT, "An account with this email already exists")),
        Err(CreateError::Other(e)) => return Err(e.into()),
    };
    Ok((StatusCode::CREATED, Json(signed_in(&s, &account)?)).into_response())
}

#[derive(Deserialize)]
pub struct LoginBody {
    email: String,
    password: String,
}

pub async fn login(State(s): State<AppState>, Json(b): Json<LoginBody>) -> ApiResult<Json<Value>> {
    let email = normalize_email(&b.email).unwrap_or_default();
    let now = now_ms();
    if !s.auth.limiter.attempt(&email, now) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts; try again in 15 minutes"));
    }
    let account = s.db.account_by_email(&email)?;
    // Unknown emails and Google-only accounts still pay for one Argon2 verification.
    let hash = account.as_ref().and_then(|a| a.password_hash.clone());
    let ok = blocking(move || verify_password(hash.as_deref().unwrap_or_else(|| dummy_hash()), &b.password)).await?;
    match account {
        Some(a) if ok && a.password_hash.is_some() => {
            s.auth.limiter.succeeded(&email);
            Ok(Json(signed_in(&s, &a)?))
        }
        _ => Err(ApiError::new(StatusCode::UNAUTHORIZED, BAD_LOGIN)),
    }
}

pub async fn logout(State(s): State<AppState>, Extension(me): Extension<Session>) -> ApiResult<StatusCode> {
    s.db.delete_session(&me.token)?;
    let _ = s.auth.signed_out.send(crate::accounts::hash_token(&me.token)); // no open streams is fine
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(State(s): State<AppState>, Extension(me): Extension<Session>) -> ApiResult<Json<AccountInfo>> {
    let a = s.db.get_account(me.store.account_id())?.ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "account gone"))?;
    Ok(Json(AccountInfo { read_only: me.viewer.is_some(), ..AccountInfo::from(&a) }))
}

/// The super account, signed in as itself (not a view), with a password; checked on every request so that
/// removing admin takes effect at once.
fn super_account(s: &AppState, me: &Session) -> ApiResult<crate::accounts::Account> {
    let a = s.db.get_account(me.store.account_id())?;
    match a {
        Some(a) if me.viewer.is_none() && a.admin && a.password_hash.is_some() => Ok(a),
        _ => Err(ApiError::new(StatusCode::FORBIDDEN, "Only the super account can do this")),
    }
}

pub async fn admin_accounts(State(s): State<AppState>, Extension(me): Extension<Session>) -> ApiResult<Json<Vec<AccountInfo>>> {
    super_account(&s, &me)?;
    Ok(Json(s.db.all_accounts()?.iter().map(AccountInfo::from).collect()))
}

/// A read-only session on another account, for the super account.
pub async fn admin_view(State(s): State<AppState>, Extension(me): Extension<Session>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let admin = super_account(&s, &me)?;
    let a = s.db.get_account(id)?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No such account"))?;
    let token = s.db.create_view_session(a.id, admin.id)?;
    tracing::warn!(admin = admin.id, account = a.id, "super account opened an account read-only");
    Ok(Json(json!({"token": token, "account": AccountInfo { read_only: true, ..AccountInfo::from(&a) }})))
}

pub async fn rotate_ingest_token(State(s): State<AppState>, Extension(me): Extension<Session>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"token": s.db.rotate_ingest_token(me.store.account_id())?})))
}

#[derive(Deserialize)]
pub struct ExchangeBody {
    code: String,
    /// The secret whose hash the client sent to /google/start.
    verifier: Option<String>,
}

pub async fn exchange(State(s): State<AppState>, Json(b): Json<ExchangeBody>) -> ApiResult<Json<Value>> {
    let verifier = b.verifier.ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "verifier is required"))?;
    let id = s
        .auth
        .codes
        .redeem(&b.code, &verifier, now_ms())
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Sign-in link expired; try again"))?;
    let a = s.db.get_account(id)?.ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "account gone"))?;
    Ok(Json(signed_in(&s, &a)?))
}

#[derive(Deserialize)]
pub struct StartQuery {
    client: String,
    /// base64url(SHA-256(verifier)); the verifier stays with the client until /v1/auth/exchange.
    challenge: Option<String>,
}

fn redirect(to: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to.to_owned()), (header::CACHE_CONTROL, "no-store".to_owned())]).into_response()
}

pub async fn google_start(State(s): State<AppState>, Query(q): Query<StartQuery>) -> ApiResult<Response> {
    let google = s.auth.google.as_ref().ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Google sign-in is not enabled on this server"))?;
    let client = match q.client.as_str() {
        "web" => ClientKind::Web,
        "app" => ClientKind::App,
        _ => return Err(ApiError::new(StatusCode::BAD_REQUEST, "client must be web or app")),
    };
    let challenge = q
        .challenge
        .filter(|c| crate::auth::valid_challenge(c))
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "challenge is required; please update the app"))?;
    Ok(redirect(&google.start(client, &challenge, now_ms())))
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub async fn google_callback(State(s): State<AppState>, Query(q): Query<CallbackQuery>) -> ApiResult<Response> {
    let google = s.auth.google.as_ref().ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Google sign-in is not enabled on this server"))?;
    let now = now_ms();
    // Without a known state we don't know which app to return to, and the request may be forged: stop here.
    let (verifier, client, client_challenge) = q
        .state
        .as_deref()
        .and_then(|st| google.take_state(st, now))
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "Sign-in session expired; start again from the app"))?;
    let result = match (q.code, q.error) {
        (Some(code), None) => match google.finish(&code, &verifier, now / 1000).await {
            Ok(id) => google_account(&s, id),
            Err(msg) => Err(msg),
        },
        (_, Some(e)) if e == "access_denied" => Err("Google sign-in was cancelled".to_owned()),
        _ => Err("Google sign-in failed; please try again".to_owned()),
    };
    let to = match result {
        Ok(account) => s.auth.client_redirect(client, Ok(&s.auth.codes.issue(account, &client_challenge, now))),
        Err(msg) => s.auth.client_redirect(client, Err(&msg)),
    };
    Ok(redirect(&to))
}

/// The account for a verified Google identity, created if new. Never links to a password account by email:
/// emails aren't verified here, so a pre-registered address could otherwise keep access to the Google user's account.
fn google_account(s: &AppState, id: GoogleIdentity) -> Result<i64, String> {
    let internal = |e: anyhow::Error| {
        tracing::error!(error = %e, "google sign-in");
        "Sign-in failed on the server".to_owned()
    };
    if let Some(a) = s.db.account_by_google_sub(&id.sub).map_err(internal)? {
        return Ok(a.id);
    }
    if s.db.account_by_email(&id.email).map_err(internal)?.is_some() {
        return Err("This email already has an account with a password. Sign in with your password.".into());
    }
    if !s.auth.registration {
        return Err("Registration is closed on this server".into());
    }
    match s.db.create_account(Some(&id.email), None, Some(&id.sub), id.name.as_deref()) {
        Ok(a) => Ok(a.id),
        Err(CreateError::EmailTaken) => Err("This email already has an account. Sign in with your password.".into()),
        Err(CreateError::Other(e)) => Err(internal(e)),
    }
}
