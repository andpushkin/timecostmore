use sieve::api::{AppState, router, with_web};
use sieve::classifier::claude::ClaudeClassifier;
use sieve::classifier::{Classifier, ClassifyError, Fixed};
use sieve::config::Config;
use sieve::model::now_ms;
use sieve::pipeline::Pipeline;
use sieve::auth::{AuthService, GoogleAuth};
use sieve::hub::Hub;
use sieve::networks::{Bridge, Networks};
use sieve::store::Db;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

// Few accounts, low traffic: a single-threaded runtime keeps RSS and thread count minimal.
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let path = std::env::args().nth(1).unwrap_or_else(|| "sieve.toml".into());
    let cfg = Config::load(&path)?;
    let secrets = cfg.secrets(|k| std::env::var(k).ok())?;
    let db = Db::open(&cfg.db_path)?;

    let classifier: Arc<dyn Classifier> = match secrets.anthropic_api_key {
        Some(key) => {
            tracing::info!(model = %cfg.ai.model, "AI filter enabled");
            Arc::new(ClaudeClassifier::new(key, cfg.ai.model.clone(), cfg.ai.base_url.clone()))
        }
        None => {
            tracing::warn!("ANTHROPIC_API_KEY not set: `ai` senders will be shown, flagged ai_status=unavailable");
            Arc::new(Fixed::new(Err(ClassifyError::Disabled("ANTHROPIC_API_KEY not set".into()))))
        }
    };
    let pipeline = Arc::new(Pipeline::new(classifier));

    let google = match (&cfg.auth.google, secrets.google_client_secret, &cfg.public_url) {
        (Some(g), Some(secret), Some(public)) => {
            tracing::info!("Google sign-in enabled");
            Some(GoogleAuth::new(g.client_id.clone(), secret, g.auth_url.clone(), g.token_url.clone(), public))
        }
        _ => None,
    };
    let auth = Arc::new(AuthService::new(cfg.auth.registration, cfg.public_url.clone(), google));
    let hub = match (&cfg.matrix, secrets.matrix_registration_token) {
        (Some(m), Some(token)) => {
            let hub = Arc::new(Hub::new(db.clone(), pipeline.clone(), m.homeserver.clone(), token, cfg.matrix_prefixes()));
            let n = hub.start_all()?;
            tracing::info!(homeserver = %m.homeserver, accounts = n, "matrix hub enabled");
            Some(hub)
        }
        _ => None,
    };
    let bridges: Vec<Bridge> =
        cfg.bridges.iter().map(|b| Bridge { network: b.network.clone(), name: b.name.clone(), url: b.url.clone() }).collect();
    if !bridges.is_empty() {
        tracing::info!(bridges = ?bridges.iter().map(|b| &b.network).collect::<Vec<_>>(), "bridge logins enabled");
    }
    let networks = Arc::new(Networks::new(hub, bridges, secrets.bridge_secret.unwrap_or_default()));

    let retention_ms = i64::from(cfg.hidden_retention_days) * 86_400_000;
    let purge_db = db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match purge_db.purge_hidden_older_than(now_ms() - retention_ms) {
                Ok(0) => {}
                Ok(n) => tracing::info!(purged = n, "purged old hidden messages"),
                Err(e) => tracing::error!(error = %e, "purge failed"),
            }
        }
    });

    let mut app = router(AppState { db, pipeline, auth, networks });
    match cfg.web_root.as_deref().map(std::path::Path::new) {
        Some(root) if root.join("index.html").is_file() => {
            tracing::info!(root = %root.display(), "serving web app at /");
            app = with_web(app, root);
        }
        Some(root) => tracing::warn!(root = %root.display(), "web_root has no index.html; web app not served"),
        None => {}
    }
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(addr = %cfg.listen, "sieve listening");

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        tracing::info!("shutting down");
        let _ = stop_tx.send(true);
    });
    let mut graceful = stop_rx.clone();
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        let _ = graceful.changed().await;
    });
    let mut grace = stop_rx;
    tokio::select! {
        r = std::future::IntoFuture::into_future(server) => r?,
        // SSE streams never end on their own; don't wait for them forever.
        _ = async {
            let _ = grace.changed().await;
            tokio::time::sleep(Duration::from_secs(3)).await;
        } => tracing::info!("closed remaining streams after grace period"),
    }
    Ok(())
}

/// Ctrl-C, or SIGTERM (what `docker stop` sends to PID 1).
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
