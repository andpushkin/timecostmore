//! REST + SSE API for the app (phones and web), and optionally the web build of that app.

mod auth;

use crate::auth::AuthService;
use crate::model::*;
use crate::networks::Networks;
use crate::pipeline::Pipeline;
use crate::store::{Db, Store};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Extension, Json, Router};
use futures::Stream;
use serde::Deserialize;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub pipeline: Arc<Pipeline>,
    pub auth: Arc<AuthService>,
    pub networks: Arc<Networks>,
    /// Firebase settings the Android app registers with; None: push is off.
    pub push: Option<Arc<crate::push::AndroidApp>>,
}

/// The signed-in account, put in request extensions by [`require_session`].
#[derive(Clone)]
pub struct Session {
    pub store: Store,
    pub token: String,
    /// The super account viewing this account read-only, if that's what this session is.
    pub viewer: Option<i64>,
}

pub fn router(state: AppState) -> Router {
    let signed_in = Router::new()
        .route("/v1/me", get(auth::me))
        .route("/v1/auth/logout", post(auth::logout))
        .route("/v1/ingest-token", post(auth::rotate_ingest_token))
        .route("/v1/messages", get(list_messages))
        .route("/v1/conversations", get(list_conversations))
        .route("/v1/conversations/read", post(mark_read))
        .route("/v1/conversations/view", post(note_view))
        .route("/v1/digests", get(list_digests))
        .route("/v1/messages/{id}/show", post(show_message))
        .route("/v1/stream", get(stream))
        .route("/v1/senders", get(list_senders))
        .route("/v1/chats", get(list_chats))
        .route("/v1/rules", get(list_rules).put(put_rule).delete(delete_rule))
        .route("/v1/prompts", get(list_prompts).put(put_prompt))
        .route("/v1/chat-settings", axum::routing::put(put_chat_settings))
        .route("/v1/push/config", get(push_config))
        .route("/v1/push-tokens", post(add_push_token).delete(remove_push_token))
        .route("/v1/settings", get(get_settings).put(put_settings))
        .route("/v1/admin/accounts", get(auth::admin_accounts))
        .route("/v1/admin/accounts/{id}/view", post(auth::admin_view))
        .merge(crate::networks::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), require_session));
    let ingest = Router::new()
        .route("/v1/ingest", post(ingest))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_ingest_token));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/auth/providers", get(auth::providers))
        .route("/v1/auth/register", post(auth::register))
        .route("/v1/auth/login", post(auth::login))
        .route("/v1/auth/exchange", post(auth::exchange))
        .route("/v1/auth/google/start", get(auth::google_start))
        .route("/v1/auth/google/callback", get(auth::google_callback))
        .merge(signed_in)
        .merge(ingest)
        .with_state(state)
}

/// Lets the web app at `web_url` (served from another host) call the API from the browser. Sessions travel in the
/// `Authorization` header, never in cookies, so no credentials mode is needed; other sites get no CORS headers.
pub fn with_cors(app: Router, web_url: &str) -> anyhow::Result<Router> {
    use axum::http::Method;
    use tower_http::cors::CorsLayer;
    let origin = reqwest::Url::parse(web_url)?.origin().ascii_serialization();
    let cors = CorsLayer::new()
        .allow_origin(tower_http::cors::AllowOrigin::list([HeaderValue::from_str(&origin)?]))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT])
        .max_age(Duration::from_secs(3600));
    Ok(app.layer(cors))
}

/// Serves the Flutter web build from `root` for every path the API doesn't own.
/// Unknown page paths get `index.html` so the app can route them; unknown `/v1/*` paths stay 404.
pub fn with_web(app: Router, root: &std::path::Path) -> Router {
    use tower_http::services::{ServeDir, ServeFile};
    use tower_http::set_header::SetResponseHeaderLayer;
    let files = ServeDir::new(root).fallback(ServeFile::new(root.join("index.html")));
    let web = Router::new()
        .fallback_service(files)
        // Revalidate on every load so a new deploy isn't hidden behind a stale bundle.
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")))
        .layer(SetResponseHeaderLayer::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")));
    app.route("/v1/{*rest}", any(|| async { StatusCode::NOT_FOUND })).merge(web)
}

// ---------- auth middleware ----------

fn bearer(req: &Request) -> Option<String> {
    req.headers().get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(str::to_owned)
}

async fn require_session(State(s): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(token) = bearer(&req) else { return StatusCode::UNAUTHORIZED.into_response() };
    match s.db.session(&token) {
        Ok(Some(session)) => {
            // A view by the super account only reads: anything but GET is refused, except closing the view.
            if session.viewer.is_some() && req.method() != axum::http::Method::GET && req.uri().path() != "/v1/auth/logout" {
                return ApiError::new(StatusCode::FORBIDDEN, "Read-only: you are viewing this account as the super account")
                    .into_response();
            }
            req.extensions_mut().insert(Session { store: s.db.account(session.account), token, viewer: session.viewer });
            next.run(req).await
        }
        Ok(None) => StatusCode::UNAUTHORIZED.into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

async fn require_ingest_token(State(s): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(token) = bearer(&req) else { return StatusCode::UNAUTHORIZED.into_response() };
    match s.db.ingest_account(&token) {
        Ok(Some(account)) => {
            req.extensions_mut().insert(s.db.account(account));
            next.run(req).await
        }
        Ok(None) => StatusCode::UNAUTHORIZED.into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

// ---------- errors ----------

pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        ApiError(status, msg.into())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!(error = %e, "request failed");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"error": self.1}))).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

// ---------- handlers ----------

async fn ingest(State(s): State<AppState>, Extension(store): Extension<Store>, Json(m): Json<IncomingMessage>) -> ApiResult<impl IntoResponse> {
    let outcome = s.pipeline.process(&store, m).await?;
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"outcome": outcome.as_str()}))))
}

#[derive(Deserialize)]
struct ListQuery {
    view: Option<String>,
    before: Option<i64>,
    limit: Option<u32>,
    /// With `chat_id`: only that chat's messages (the inbox then includes the owner's replies).
    network: Option<String>,
    chat_id: Option<String>,
}

fn parse_view(view: Option<&str>) -> ApiResult<View> {
    match view.unwrap_or("inbox") {
        "inbox" => Ok(View::Inbox),
        "hidden" => Ok(View::Hidden),
        "all" => Ok(View::All),
        other => Err(ApiError(StatusCode::BAD_REQUEST, format!("unknown view {other:?}; use inbox|hidden|all"))),
    }
}

async fn list_messages(Extension(me): Extension<Session>, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<StoredMessage>>> {
    let view = parse_view(q.view.as_deref())?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    match (q.network.as_deref(), q.chat_id.as_deref()) {
        (None, None) => {
            let verdict = match view {
                View::Inbox => Verdict::Shown,
                View::Hidden => Verdict::Hidden,
                View::All => return Err(ApiError(StatusCode::BAD_REQUEST, "view=all lists one chat: give network and chat_id".into())),
            };
            Ok(Json(me.store.list_messages(verdict, q.before, limit)?))
        }
        (Some(network), Some(chat)) => Ok(Json(me.store.chat_messages(view, network, chat, q.before, limit)?)),
        _ => Err(ApiError(StatusCode::BAD_REQUEST, "network and chat_id go together".into())),
    }
}

#[derive(Deserialize)]
struct ConversationsQuery {
    view: Option<String>,
    limit: Option<u32>,
}

async fn list_conversations(Extension(me): Extension<Session>, Query(q): Query<ConversationsQuery>) -> ApiResult<Json<Vec<Conversation>>> {
    let view = parse_view(q.view.as_deref())?;
    Ok(Json(me.store.conversations(view, q.limit.unwrap_or(200).clamp(1, 500))?))
}

#[derive(Deserialize)]
struct DigestsQuery {
    network: String,
    chat_id: String,
    before: Option<i64>,
    limit: Option<u32>,
}

/// A chat's summaries, newest first.
async fn list_digests(Extension(me): Extension<Session>, Query(q): Query<DigestsQuery>) -> ApiResult<Json<Vec<Digest>>> {
    Ok(Json(me.store.digests(&q.network, &q.chat_id, q.before, q.limit.unwrap_or(50).clamp(1, 200))?))
}

#[derive(Deserialize)]
struct ReadBody {
    network: String,
    chat_id: String,
    last_id: i64,
}

async fn mark_read(Extension(me): Extension<Session>, Json(b): Json<ReadBody>) -> ApiResult<StatusCode> {
    me.store.mark_read(&b.network, &b.chat_id, b.last_id)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ViewBody {
    network: String,
    chat_id: String,
}

/// The owner opened the chat: counts toward its rank in the list (once per visit). Returns its views this week.
async fn note_view(Extension(me): Extension<Session>, Json(b): Json<ViewBody>) -> ApiResult<Json<serde_json::Value>> {
    me.store.note_view(&b.network, &b.chat_id, crate::model::now_ms())?;
    Ok(Json(serde_json::json!({"views": me.store.views(&b.network, &b.chat_id)?})))
}

async fn show_message(State(s): State<AppState>, Extension(me): Extension<Session>, Path(id): Path<i64>) -> ApiResult<Json<StoredMessage>> {
    s.pipeline.show(&me.store, id)?.map(Json).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no such message".into()))
}

async fn stream(State(s): State<AppState>, Extension(me): Extension<Session>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let account = me.store.account_id();
    // Ends when this session signs out.
    let mut signed_out = s.auth.signed_out.subscribe();
    let mine = crate::accounts::hash_token(&me.token);
    let ended = async move {
        loop {
            match signed_out.recv().await {
                Ok(h) if h == mine => return,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => std::future::pending::<()>().await,
                _ => {}
            }
        }
    };
    let store = me.store.clone();
    let events = BroadcastStream::new(s.pipeline.subscribe()).filter_map(move |r| {
        // A lagging client skips missed events; it can backfill via GET /v1/messages.
        let (owner, ev) = r.ok()?;
        if owner != account {
            return None;
        }
        live_event(&store, ev).map(Ok)
    });
    let events = futures::StreamExt::take_until(events, Box::pin(ended));
    Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

/// A live event as the client gets it, with `notify`: whether it deserves a notification under the
/// chat's setting (see [`crate::push::notification`]).
fn live_event(store: &Store, ev: crate::pipeline::LiveEvent) -> Option<Event> {
    use crate::pipeline::LiveEvent;
    let notify = match crate::push::notification(store, &ev) {
        Ok(p) => p.is_some(),
        Err(e) => {
            tracing::warn!(error = %e, "chat settings unavailable; not notifying");
            false
        }
    };
    let (name, mut v) = match ev {
        LiveEvent::Message(m) => ("message", serde_json::to_value(&m).ok()?),
        LiveEvent::Digest(d) => ("digest", serde_json::to_value(&d).ok()?),
    };
    v["notify"] = notify.into();
    Event::default().event(name).json_data(&v).ok()
}

/// What the Android app needs to register with Firebase; 404 when this server doesn't push.
async fn push_config(State(s): State<AppState>) -> ApiResult<Json<crate::push::AndroidApp>> {
    match &s.push {
        Some(app) => Ok(Json(app.as_ref().clone())),
        None => Err(ApiError(StatusCode::NOT_FOUND, "Push notifications are not set up on this server".into())),
    }
}

#[derive(Deserialize)]
struct PushToken {
    token: String,
    #[serde(default)]
    platform: Option<String>,
}

/// Registers this device for push notifications (`{"token","platform":"android"}`).
async fn add_push_token(Extension(me): Extension<Session>, Json(t): Json<PushToken>) -> ApiResult<StatusCode> {
    if t.token.trim().is_empty() || t.token.len() > 4096 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "token is required".into()));
    }
    let platform = t.platform.as_deref().unwrap_or("android");
    if platform != "android" {
        return Err(ApiError(StatusCode::BAD_REQUEST, "only Android devices can register for push".into()));
    }
    me.store.add_push_token(t.token.trim(), platform)?;
    Ok(StatusCode::NO_CONTENT)
}

/// This device stops getting pushes (e.g. on signing out).
async fn remove_push_token(Extension(me): Extension<Session>, Json(t): Json<PushToken>) -> ApiResult<StatusCode> {
    me.store.remove_push_token(t.token.trim())?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sets how the AI treats one chat (each message, or a summary after an hour of quiet, within 1, 2 or 4 hours)
/// and when it notifies.
async fn put_chat_settings(Extension(me): Extension<Session>, Json(c): Json<ChatSettings>) -> ApiResult<StatusCode> {
    if !DIGEST_HOURS.contains(&c.digest_hours) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "digest_hours must be 0 (check each message), 1, 2 or 4".into()));
    }
    if c.network.is_empty() || c.chat_id.is_empty() || c.chat_id.len() > 512 || c.network.len() > 64 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "network and chat_id are required".into()));
    }
    me.store.put_chat_settings(&c)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_senders(Extension(me): Extension<Session>) -> ApiResult<Json<Vec<Sender>>> {
    Ok(Json(me.store.list_senders()?))
}

async fn list_chats(Extension(me): Extension<Session>) -> ApiResult<Json<Vec<Chat>>> {
    Ok(Json(me.store.list_chats()?))
}

async fn list_rules(Extension(me): Extension<Session>) -> ApiResult<Json<Vec<Rule>>> {
    Ok(Json(me.store.list_rules()?))
}

async fn put_rule(Extension(me): Extension<Session>, Json(r): Json<Rule>) -> ApiResult<StatusCode> {
    me.store.upsert_rule(&r)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RuleKey {
    scope: Scope,
    network: String,
    key: String,
}

async fn delete_rule(Extension(me): Extension<Session>, Json(k): Json<RuleKey>) -> ApiResult<StatusCode> {
    Ok(if me.store.delete_rule(k.scope, &k.network, &k.key)? { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND })
}

/// Longest AI prompt for one sender or chat; every one of them goes into each AI call for that contact.
const MAX_PROMPT_CHARS: usize = 4000;

async fn list_prompts(Extension(me): Extension<Session>) -> ApiResult<Json<Vec<Prompt>>> {
    Ok(Json(me.store.list_prompts()?))
}

/// Sets one sender's or chat's AI prompt; empty instructions remove it.
async fn put_prompt(Extension(me): Extension<Session>, Json(p): Json<Prompt>) -> ApiResult<StatusCode> {
    if p.instructions.chars().count() > MAX_PROMPT_CHARS {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("A prompt can be at most {MAX_PROMPT_CHARS} characters")));
    }
    me.store.set_prompt(p.scope, &p.network, &p.key, &p.instructions)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_settings(Extension(me): Extension<Session>) -> ApiResult<Json<Settings>> {
    Ok(Json(me.store.settings()?))
}

async fn put_settings(Extension(me): Extension<Session>, Json(new): Json<Settings>) -> ApiResult<StatusCode> {
    if new.ai_context > crate::model::MAX_AI_CONTEXT {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("ai_context is at most {}", crate::model::MAX_AI_CONTEXT)));
    }
    me.store.put_settings(&new)?;
    Ok(StatusCode::NO_CONTENT)
}
