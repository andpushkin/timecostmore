//! Connecting chat networks: per-account Matrix users ([`Hub`]) and the bridges' provisioning API (v3),
//! proxied so the app never sees the shared secret and can only act as its own Matrix user.

use crate::api::{ApiError, ApiResult, AppState, Session};
use crate::hub::Hub;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Bridge {
    pub network: String,
    pub name: String,
    /// Base URL of the bridge's appservice listener; the API lives under `/_matrix/provision/v3`.
    pub url: String,
}

pub struct Networks {
    hub: Option<Arc<Hub>>,
    bridges: Vec<Bridge>,
    secret: String,
    http: reqwest::Client,
}

#[derive(Serialize)]
struct NetworkInfo<'a> {
    network: &'a str,
    name: &'a str,
    /// False when the bridge couldn't be reached right now.
    available: bool,
    logins: Vec<String>,
}

/// Step kinds the app may submit. Others (cookies, webauthn, client_http) need the bridge's own client.
const STEP_KINDS: [&str; 3] = ["user_input", "display_and_wait", "cancel"];

impl Networks {
    pub fn new(hub: Option<Arc<Hub>>, bridges: Vec<Bridge>, secret: String) -> Self {
        let http = reqwest::Client::builder()
            // display_and_wait blocks until the QR is scanned or refreshed (about a minute at most).
            .timeout(std::time::Duration::from_secs(150))
            .build()
            .expect("client builds");
        Self { hub, bridges, secret, http }
    }

    /// No Matrix homeserver / bridges configured: the app hides "Connected accounts".
    pub fn disabled() -> Self {
        Self::new(None, Vec::new(), String::new())
    }

    fn bridge(&self, network: &str) -> ApiResult<&Bridge> {
        if self.hub.is_none() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "No networks can be connected on this server"));
        }
        self.bridges.iter().find(|b| b.network == network).ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, format!("Unknown network {network:?}")))
    }

    async fn matrix_user(&self, account: i64) -> ApiResult<String> {
        let hub = self.hub.as_ref().ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No networks can be connected on this server"))?;
        hub.ensure(account).await.map_err(|e| {
            tracing::error!(error = %e, account, "could not create Matrix user");
            ApiError::new(StatusCode::BAD_GATEWAY, "The message hub is not reachable right now")
        })
    }

    /// Calls the bridge as `user`. Each path segment is percent-encoded on its own, so values from the
    /// client (`/`, `..`) can't change which endpoint is called.
    async fn call(&self, bridge: &Bridge, user: &str, method: reqwest::Method, segments: &[&str], body: Option<Value>) -> ApiResult<Value> {
        let mut url = reqwest::Url::parse(&bridge.url).map_err(|e| anyhow::anyhow!("bridge url {}: {e}", bridge.url))?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("bridge url {} cannot be a base", bridge.url))?
            .pop_if_empty()
            .extend(["_matrix", "provision", "v3"])
            .extend(segments);
        url.query_pairs_mut().append_pair("user_id", user);
        let mut rq = self.http.request(method, url).bearer_auth(&self.secret);
        if let Some(b) = body {
            rq = rq.json(&b);
        }
        let resp = rq.send().await.map_err(|e| {
            tracing::warn!(bridge = %bridge.network, error = %e, "bridge unreachable");
            ApiError::new(StatusCode::BAD_GATEWAY, format!("{} is not reachable right now", bridge.name))
        })?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(v);
        }
        let msg = v["error"].as_str().unwrap_or("The bridge refused the request").to_owned();
        tracing::info!(bridge = %bridge.network, %status, errcode = %v["errcode"], error = %msg, "bridge error");
        let code = if status.is_server_error() { StatusCode::BAD_GATEWAY } else { StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY) };
        Err(ApiError::new(code, msg))
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/networks", get(list))
        .route("/v1/networks/{network}/flows", get(flows))
        .route("/v1/networks/{network}/login/start/{flow}", post(start))
        .route("/v1/networks/{network}/login/{process}/cancel", post(cancel))
        .route("/v1/networks/{network}/login/{process}/{step}/{kind}", post(step))
        .route("/v1/networks/{network}/logins/{login}", delete(logout))
        .route("/v1/messages/{id}/reply", post(reply))
        .route("/v1/messages/{id}/media", get(media))
}

/// Longest reply accepted, in characters.
pub const MAX_REPLY_CHARS: usize = 4000;

#[derive(serde::Deserialize)]
struct ReplyBody {
    text: String,
}

/// A Matrix room id (`!opaque:server`, or from room version 12 on `!hash` with no server part): the chat of a
/// message that came through a bridge.
fn is_bridged_room(chat_id: &str) -> bool {
    chat_id.len() > 1 && chat_id.starts_with('!') && !chat_id.contains(char::is_whitespace)
}

/// Answers a message in its chat, sent through the bridge as the account's own WhatsApp/Telegram user.
async fn reply(
    State(s): State<AppState>,
    Extension(me): Extension<Session>,
    Path(id): Path<i64>,
    Json(body): Json<ReplyBody>,
) -> ApiResult<Json<crate::model::StoredMessage>> {
    let m = me.store.message(id)?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No such message"))?;
    let text = body.text.trim();
    if text.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "A reply needs some text"));
    }
    if text.chars().count() > MAX_REPLY_CHARS {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, format!("A reply can be at most {MAX_REPLY_CHARS} characters")));
    }
    let hub = match &s.networks.hub {
        Some(hub) if is_bridged_room(&m.msg.chat_id) => hub,
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "This message didn't come through a connected account, so it can't be answered from here",
            ));
        }
    };
    match hub.send_text(me.store.account_id(), &m.msg.chat_id, text).await {
        Ok(event_id) => {
            let sent = me.store.record_sent(&m.msg.network, &m.msg.chat_id, m.msg.chat_name.as_deref(), &event_id, text)?;
            s.pipeline.publish(me.store.account_id(), &sent);
            Ok(Json(sent))
        }
        Err(crate::hub::SendError::NotSignedIn) => {
            Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Still connecting to the message hub; try again in a moment"))
        }
        Err(crate::hub::SendError::Failed(e)) => {
            tracing::warn!(error = %e, network = %m.msg.network, "reply failed");
            Err(ApiError::new(StatusCode::BAD_GATEWAY, "The reply could not be sent; try again"))
        }
    }
}

#[derive(serde::Deserialize)]
struct MediaQuery {
    #[serde(default)]
    thumb: Option<String>,
}

/// The photo, video or file a message carries, fetched from the homeserver as the account's Matrix user
/// (`?thumb=1`: a small picture for the chat, the video's preview frame).
async fn media(
    State(s): State<AppState>,
    Extension(me): Extension<Session>,
    Path(id): Path<i64>,
    Query(q): Query<MediaQuery>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let none = || ApiError::new(StatusCode::NOT_FOUND, "This message has no attachment that can be shown");
    let m = me.store.message(id)?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No such message"))?;
    let hub = match &s.networks.hub {
        Some(hub) if is_bridged_room(&m.msg.chat_id) && m.msg.external_id.starts_with('$') => hub,
        _ => return Err(none()),
    };
    let thumb = q.thumb.is_some_and(|t| t == "1" || t == "true");
    match hub.attachment(me.store.account_id(), &m.msg.chat_id, &m.msg.external_id, thumb).await {
        Ok(Some((content_type, bytes))) => Ok((
            [
                (axum::http::header::CONTENT_TYPE, content_type),
                // Files on the homeserver never change; the browser may keep them (only for this signed-in user).
                (axum::http::header::CACHE_CONTROL, "private, max-age=604800".to_owned()),
            ],
            bytes,
        )
            .into_response()),
        Ok(None) => Err(none()),
        Err(crate::hub::SendError::NotSignedIn) => {
            Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Still connecting to the message hub; try again in a moment"))
        }
        Err(crate::hub::SendError::Failed(e)) => {
            tracing::warn!(error = %e, network = %m.msg.network, "attachment download failed");
            Err(ApiError::new(StatusCode::BAD_GATEWAY, "The attachment could not be loaded; try again"))
        }
    }
}

async fn list(State(s): State<AppState>, Extension(me): Extension<Session>) -> ApiResult<Json<Value>> {
    let n = &s.networks;
    if n.hub.is_none() || n.bridges.is_empty() {
        return Ok(Json(json!([])));
    }
    let user = n.matrix_user(me.store.account_id()).await?;
    let mut out = Vec::new();
    for b in &n.bridges {
        let (available, logins) = match n.call(b, &user, reqwest::Method::GET, &["logins"], None).await {
            Ok(v) => (true, v["login_ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()),
            Err(_) => (false, Vec::new()),
        };
        out.push(NetworkInfo { network: &b.network, name: &b.name, available, logins });
    }
    Ok(Json(json!(out)))
}

async fn flows(State(s): State<AppState>, Extension(me): Extension<Session>, Path(network): Path<String>) -> ApiResult<Json<Value>> {
    let n = &s.networks;
    let b = n.bridge(&network)?;
    let user = n.matrix_user(me.store.account_id()).await?;
    Ok(Json(n.call(b, &user, reqwest::Method::GET, &["login", "flows"], None).await?))
}

async fn start(State(s): State<AppState>, Extension(me): Extension<Session>, Path((network, flow)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let n = &s.networks;
    let b = n.bridge(&network)?;
    let user = n.matrix_user(me.store.account_id()).await?;
    let v = n.call(b, &user, reqwest::Method::POST, &["login", "start", &flow], Some(json!({}))).await?;
    note_if_complete(&me, &network, &v)?;
    Ok(Json(v))
}

/// A finished login: from now on this network's messages are new, everything older is history.
fn note_if_complete(me: &Session, network: &str, step: &Value) -> ApiResult<()> {
    if step["type"] == "complete" {
        me.store.note_connected(network, crate::model::now_ms())?;
    }
    Ok(())
}

async fn step(
    State(s): State<AppState>,
    Extension(me): Extension<Session>,
    Path((network, process, step, kind)): Path<(String, String, String, String)>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    if !STEP_KINDS.contains(&kind.as_str()) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, format!("This sign-in step ({kind}) isn't supported in the app; choose another method")));
    }
    let n = &s.networks;
    let b = n.bridge(&network)?;
    let user = n.matrix_user(me.store.account_id()).await?;
    let body = match kind.as_str() {
        "user_input" => body.map(|Json(v)| v).filter(Value::is_object).unwrap_or_else(|| json!({})),
        _ => json!({}),
    };
    let v = n.call(b, &user, reqwest::Method::POST, &["login", "step", &process, &step, &kind], Some(body)).await?;
    note_if_complete(&me, &network, &v)?;
    Ok(Json(v))
}

async fn cancel(State(s): State<AppState>, Extension(me): Extension<Session>, Path((network, process)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let n = &s.networks;
    let b = n.bridge(&network)?;
    let user = n.matrix_user(me.store.account_id()).await?;
    Ok(Json(n.call(b, &user, reqwest::Method::POST, &["login", "cancel", &process], Some(json!({}))).await?))
}

async fn logout(State(s): State<AppState>, Extension(me): Extension<Session>, Path((network, login)): Path<(String, String)>) -> ApiResult<StatusCode> {
    let n = &s.networks;
    let b = n.bridge(&network)?;
    let user = n.matrix_user(me.store.account_id()).await?;
    n.call(b, &user, reqwest::Method::POST, &["logout", &login], Some(json!({}))).await?;
    Ok(StatusCode::NO_CONTENT)
}
