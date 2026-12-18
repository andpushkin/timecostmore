//! REST + SSE API for the owner's mobile app, and optionally the web build of that app.

use crate::model::*;
use crate::pipeline::Pipeline;
use crate::store::Store;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use futures::Stream;
use serde::Deserialize;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub pipeline: Arc<Pipeline>,
    pub api_token: String,
    pub ingest_token: String,
}

pub fn router(state: AppState) -> Router {
    let owner = Router::new()
        .route("/v1/messages", get(list_messages))
        .route("/v1/messages/{id}/show", post(show_message))
        .route("/v1/stream", get(stream))
        .route("/v1/senders", get(list_senders))
        .route("/v1/rules", get(list_rules).put(put_rule).delete(delete_rule))
        .route("/v1/settings", get(get_settings).put(put_settings))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_api_token));
    let ingest = Router::new()
        .route("/v1/ingest", post(ingest))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_ingest_token));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(owner)
        .merge(ingest)
        .with_state(state)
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

// ---------- auth ----------

fn bearer(req: &Request) -> Option<&str> {
    req.headers().get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}

/// Length-independent comparison so response time doesn't leak the token prefix.
fn token_eq(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..b.len() {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b[i]) as usize;
    }
    diff == 0 && !expected.is_empty()
}

async fn require_api_token(State(s): State<AppState>, req: Request, next: Next) -> Response {
    match bearer(&req) {
        Some(t) if token_eq(t, &s.api_token) => next.run(req).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn require_ingest_token(State(s): State<AppState>, req: Request, next: Next) -> Response {
    match bearer(&req) {
        Some(t) if token_eq(t, &s.ingest_token) => next.run(req).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

// ---------- errors ----------

struct ApiError(StatusCode, String);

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

type ApiResult<T> = Result<T, ApiError>;

// ---------- handlers ----------

async fn ingest(State(s): State<AppState>, Json(m): Json<IncomingMessage>) -> ApiResult<impl IntoResponse> {
    let outcome = s.pipeline.process(m).await?;
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"outcome": outcome.as_str()}))))
}

#[derive(Deserialize)]
struct ListQuery {
    view: Option<String>,
    before: Option<i64>,
    limit: Option<u32>,
}

async fn list_messages(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<StoredMessage>>> {
    let view = match q.view.as_deref().unwrap_or("inbox") {
        "inbox" => Verdict::Shown,
        "hidden" => Verdict::Hidden,
        other => return Err(ApiError(StatusCode::BAD_REQUEST, format!("unknown view {other:?}; use inbox|hidden"))),
    };
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    Ok(Json(s.store.list_messages(view, q.before, limit)?))
}

async fn show_message(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<StoredMessage>> {
    s.pipeline.show(id)?.map(Json).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no such message".into()))
}

async fn stream(State(s): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let events = BroadcastStream::new(s.pipeline.subscribe()).filter_map(|r| {
        // A lagging client skips missed events; it can backfill via GET /v1/messages.
        let m = r.ok()?;
        Event::default().event("message").json_data(&m).ok().map(Ok)
    });
    Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn list_senders(State(s): State<AppState>) -> ApiResult<Json<Vec<Sender>>> {
    Ok(Json(s.store.list_senders()?))
}

async fn list_rules(State(s): State<AppState>) -> ApiResult<Json<Vec<Rule>>> {
    Ok(Json(s.store.list_rules()?))
}

async fn put_rule(State(s): State<AppState>, Json(r): Json<Rule>) -> ApiResult<StatusCode> {
    s.store.upsert_rule(&r)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RuleKey {
    scope: Scope,
    network: String,
    key: String,
}

async fn delete_rule(State(s): State<AppState>, Json(k): Json<RuleKey>) -> ApiResult<StatusCode> {
    Ok(if s.store.delete_rule(k.scope, &k.network, &k.key)? { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND })
}

async fn get_settings(State(s): State<AppState>) -> ApiResult<Json<Settings>> {
    Ok(Json(s.store.settings()?))
}

async fn put_settings(State(s): State<AppState>, Json(new): Json<Settings>) -> ApiResult<StatusCode> {
    s.store.put_settings(&new)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::token_eq;

    #[test]
    fn token_compare() {
        assert!(token_eq("abc", "abc"));
        assert!(!token_eq("abd", "abc"));
        assert!(!token_eq("ab", "abc"));
        assert!(!token_eq("abcd", "abc"));
        assert!(!token_eq("", ""), "empty configured token never matches");
    }
}
