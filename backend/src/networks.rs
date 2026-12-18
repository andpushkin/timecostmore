//! Connecting chat networks: per-account Matrix users ([`crate::hub`]) and the bridges' provisioning API.

/// Bridges configured on this server, and how to reach them for an account.
pub struct Networks {}

impl Networks {
    /// No Matrix homeserver / bridges configured: the app hides "Connected accounts".
    pub fn disabled() -> Self {
        Networks {}
    }
}

/// Routes for connecting networks (signed-in only; mounted by [`crate::api::router`]).
pub fn routes() -> axum::Router<crate::api::AppState> {
    axum::Router::new()
}
