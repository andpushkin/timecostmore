use sieve::api::{AppState, router, with_cors, with_web};
use sieve::classifier::claude::ClaudeClassifier;
use sieve::classifier::openrouter::OpenRouterClassifier;
use sieve::classifier::{Choice, Classifier, ClassifyError, Fixed, choose};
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

const USAGE: &str = "usage:
  sieve [serve] [sieve.toml]          run the server; the file is imported only into a database without settings
  sieve config show                   print the settings stored in the database (TOML)
  sieve config import <sieve.toml>    replace all settings with the file's
  sieve config set <key> <value>      change one setting, e.g. `ai.model claude-haiku-5-5`, `auth.registration false`
  sieve config unset <key>            put one setting back to its default
  sieve admin add <email>             make the super account (reads a password from stdin; creates the account if
                                      there is none, else sets the password only if one is given)
  sieve admin remove <email>          no longer the super account (the account stays)
  sieve admin list                    the super accounts
The database is $SIEVE_DB (default ./sieve.db). Secrets come from the environment only.";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db_path = std::env::var("SIEVE_DB").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| "sieve.db".into());
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["config", rest @ ..] => config_command(&Db::open(&db_path)?, rest),
        ["admin", rest @ ..] => admin_command(&Db::open(&db_path)?, rest),
        ["serve"] | [] => serve(&db_path, None),
        ["serve", file] | [file] if file.ends_with(".toml") => serve(&db_path, Some(file)),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn config_command(db: &Db, args: &[&str]) -> anyhow::Result<()> {
    let current = || -> anyhow::Result<Config> { Ok(Config::load_from(db)?.unwrap_or(Config::parse("")?)) };
    match args {
        ["show"] => print!("{}", current()?.to_toml()?),
        ["import", file] => {
            Config::load(file)?.save_to(db)?;
            eprintln!("imported {file}; restart sieve to apply");
        }
        ["set", key, value] => {
            current()?.with_setting(key, value)?.save_to(db)?;
            eprintln!("{key} set; restart sieve to apply");
        }
        ["unset", key] => {
            current()?.without_setting(key)?.save_to(db)?;
            eprintln!("{key} reset to its default; restart sieve to apply");
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    Ok(())
}

/// The super account: an account with a password that can list every account and open any of them read-only.
fn admin_command(db: &Db, args: &[&str]) -> anyhow::Result<()> {
    use sieve::auth::{check_password, hash_password, normalize_email};
    match args {
        ["add", email] => {
            let email = normalize_email(email).ok_or_else(|| anyhow::anyhow!("not an email address: {email}"))?;
            let mut password = String::new();
            std::io::stdin().read_line(&mut password)?;
            let password = password.trim_end_matches(['\r', '\n']);
            let hash = |p: &str| -> anyhow::Result<String> {
                check_password(p).map_err(|m| anyhow::anyhow!(m))?;
                hash_password(p)
            };
            let account = match db.account_by_email(&email)? {
                Some(a) => {
                    if !password.is_empty() {
                        db.set_password(a.id, &hash(password)?)?;
                    }
                    a
                }
                None if password.is_empty() => anyhow::bail!("{email} has no account yet: give its password on stdin"),
                None => db.create_account(Some(&email), Some(&hash(password)?), None, Some("Admin")).map_err(anyhow::Error::from)?,
            };
            db.set_admin(account.id, true)?;
            eprintln!("{email} is a super account: sign in with its password to see every account");
        }
        ["remove", email] => {
            let email = normalize_email(email).unwrap_or_default();
            let a = db.account_by_email(&email)?.ok_or_else(|| anyhow::anyhow!("no account {email}"))?;
            db.set_admin(a.id, false)?;
            eprintln!("{email} is no longer a super account");
        }
        ["list"] => {
            for a in db.all_accounts()?.iter().filter(|a| a.admin) {
                println!("{}", a.email.as_deref().unwrap_or("(no email)"));
            }
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    Ok(())
}

/// The settings to run with: the database's; on first start, the import file's (saved to the database).
fn settings(db: &Db, import: Option<&str>) -> anyhow::Result<Config> {
    let file = import.filter(|f| std::path::Path::new(f).is_file());
    match (Config::load_from(db)?, file) {
        (Some(stored), Some(f)) => {
            if Config::load(f).ok().as_ref() != Some(&stored) {
                tracing::warn!(file = f, "settings come from the database; this file is ignored (see `sieve config show`, `sieve config import`)");
            }
            Ok(stored)
        }
        (Some(stored), None) => Ok(stored),
        (None, Some(f)) => {
            let c = Config::load(f)?;
            c.save_to(db)?;
            tracing::info!(file = f, "imported settings into the database");
            Ok(c)
        }
        (None, None) => {
            tracing::warn!("no settings yet; running with defaults (see `sieve config`)");
            Config::parse("")
        }
    }
}

// Few accounts, low traffic: a single-threaded runtime keeps RSS and thread count minimal.
#[tokio::main(flavor = "current_thread")]
async fn serve(db_path: &str, import: Option<&str>) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let db = Db::open(db_path)?;
    let cfg = settings(&db, import)?;
    let secrets = cfg.secrets(|k| std::env::var(k).ok())?;

    let classifier: Arc<dyn Classifier> =
        match choose(&cfg.ai, secrets.anthropic_api_key.clone(), secrets.openrouter_api_key.clone()) {
            Choice::Claude { model } => {
                tracing::info!(%model, "AI filter enabled: Claude");
                let key = secrets.anthropic_api_key.clone().unwrap_or_default();
                Arc::new(ClaudeClassifier::new(key, model, cfg.ai.base_url.clone()))
            }
            Choice::OpenRouter { model } => {
                tracing::info!(%model, "AI filter enabled: OpenRouter");
                let key = secrets.openrouter_api_key.clone().unwrap_or_default();
                Arc::new(OpenRouterClassifier::new(key, model, cfg.ai.openrouter_base_url.clone()))
            }
            Choice::Disabled(why) => {
                tracing::warn!("{why}: `ai` senders will be shown, flagged ai_status=unavailable");
                Arc::new(Fixed::new(Err(ClassifyError::Disabled(why))))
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
    let auth = Arc::new(AuthService::new(cfg.auth.registration, cfg.public_url.clone(), google).with_web_url(cfg.web_url.clone()));
    let hub = match (&cfg.matrix, secrets.matrix_registration_token, secrets.secret_key) {
        (Some(m), Some(token), Some(key)) => {
            let hub = Arc::new(Hub::new(db.clone(), pipeline.clone(), m.homeserver.clone(), token, key, cfg.matrix_prefixes()));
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
            if let Err(e) = purge_db.purge_old_views(now_ms()) {
                tracing::error!(error = %e, "purging old chat views failed");
            }
        }
    });

    // Group chats get a summary instead of an AI call per message: once a chat has been quiet for an hour, or
    // within its 1, 2 or 4 hours if it keeps talking.
    let (digest_db, digest_pipeline) = (db.clone(), pipeline.clone());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        loop {
            tick.tick().await;
            let n = digest_pipeline.run_digests(&digest_db, now_ms()).await;
            if n > 0 {
                tracing::info!(summaries = n, "summarized group chats");
            }
        }
    });

    // Push notifications to the Android app, when Firebase is set up.
    let push = match sieve::push::from_env(|k| std::env::var(k).ok())? {
        Some((fcm, app)) => {
            tracing::info!(project = %app.project_id, "push notifications enabled (Firebase)");
            tokio::spawn(Arc::new(fcm).run(db.clone(), pipeline.subscribe()));
            Some(Arc::new(app))
        }
        None => None,
    };

    let mut app = router(AppState { db, pipeline, auth, networks, push });
    match cfg.web_root.as_deref().map(std::path::Path::new) {
        Some(root) if root.join("index.html").is_file() => {
            tracing::info!(root = %root.display(), "serving web app at /");
            app = with_web(app, root);
        }
        Some(root) => tracing::warn!(root = %root.display(), "web_root has no index.html; web app not served"),
        None => {}
    }
    if let Some(web_url) = &cfg.web_url {
        tracing::info!(web_url = %web_url, "the web app at web_url may call this API");
        app = with_cors(app, web_url)?;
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
