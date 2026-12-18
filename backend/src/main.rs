use sieve::api::{AppState, router};
use sieve::classifier::claude::ClaudeClassifier;
use sieve::classifier::{Classifier, ClassifyError, Fixed};
use sieve::config::Config;
use sieve::connectors::matrix;
use sieve::model::now_ms;
use sieve::pipeline::Pipeline;
use sieve::store::Store;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

// Single owner, low traffic: a single-threaded runtime keeps RSS and thread count minimal.
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let path = std::env::args().nth(1).unwrap_or_else(|| "sieve.toml".into());
    let cfg = Config::load(&path)?;
    let secrets = cfg.secrets(|k| std::env::var(k).ok())?;
    let store = Store::open(&cfg.db_path)?;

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
    let pipeline = Arc::new(Pipeline::new(store.clone(), classifier));

    if let Some(token) = secrets.matrix_access_token.clone() {
        if let Some(mcfg) = cfg.matrix_config(token) {
            tokio::spawn(matrix::run(mcfg, store.clone(), pipeline.clone()));
        }
    }

    let retention_ms = i64::from(cfg.hidden_retention_days) * 86_400_000;
    let purge_store = store.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match purge_store.purge_hidden_older_than(now_ms() - retention_ms) {
                Ok(0) => {}
                Ok(n) => tracing::info!(purged = n, "purged old hidden messages"),
                Err(e) => tracing::error!(error = %e, "purge failed"),
            }
        }
    });

    let app = router(AppState {
        store,
        pipeline,
        api_token: secrets.api_token,
        ingest_token: secrets.ingest_token,
    });
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(addr = %cfg.listen, "sieve listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
