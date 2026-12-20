use std::process::ExitCode;

use anyhow::Context as _;
use recipe_db::{SqlitePool, SyncOutcome};
use recipe_web::auth::Auth;
use recipe_web::config::{Config, LogFormat};
use recipe_web::error::chain;
use recipe_web::{AppState, VERSION, router};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(err) => {
            // Tracing isn't set up yet, because LOG_FORMAT is part of the config.
            eprintln!("error: {}", chain(&err));
            return ExitCode::FAILURE;
        }
    };

    init_tracing(config.log_format);
    tracing::info!(version = VERSION, "starting recipe-app");
    log_auth(&config);

    match run(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %chain(&*err), "recipe-app failed");
            ExitCode::FAILURE
        }
    }
}

fn init_tracing(format: LogFormat) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match format {
        LogFormat::Json => builder.json().init(),
        LogFormat::Text => builder.init(),
    }
}

fn log_auth(config: &Config) {
    if config.auth == Auth::Disabled {
        tracing::warn!(
            "authentication is disabled (AUTH_DISABLED=true): every request runs as `local`"
        );
    }
    if config.logout_url_ignored {
        tracing::warn!("AUTH_LOGOUT_URL is ignored because authentication is disabled");
    }
}

async fn run(config: Config) -> anyhow::Result<()> {
    // Installed before anything slow: in the container the app is PID 1, and
    // Linux drops SIGTERM for PID 1 until a handler exists.
    let mut shutdown = Box::pin(shutdown_signal());

    let (pool, listener) = tokio::select! {
        started = start(&config) => started?,
        () = &mut shutdown => {
            // Dropping `start` closes the database connections, and SQLite
            // rolls back an unfinished migration or snapshot load.
            tracing::info!("stopped before serving");
            return Ok(());
        }
    };

    axum::serve(listener, router(AppState::new(pool.clone(), config.auth)))
        .with_graceful_shutdown(shutdown)
        .await
        .context("server error")?;

    pool.close().await;
    tracing::info!("stopped");
    Ok(())
}

/// Opens and migrates the database, loads the food snapshot and binds the
/// listener.
async fn start(config: &Config) -> anyhow::Result<(SqlitePool, TcpListener)> {
    let pool = recipe_db::connect(&config.database_path).await?;
    recipe_db::migrate(&pool).await?;
    tracing::info!(path = %config.database_path.display(), "database ready");

    let outcome = recipe_db::sync_livsmedelsverket(&pool, recipe_db::LIVSMEDELSVERKET_SNAPSHOT)
        .await
        .context("cannot load the livsmedelsverket snapshot")?;
    log_sync(&outcome);

    let listener = TcpListener::bind(config.listen_addr)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen_addr))?;
    tracing::info!(addr = %config.listen_addr, "listening");
    Ok((pool, listener))
}

fn log_sync(outcome: &SyncOutcome) {
    match outcome {
        SyncOutcome::Loaded {
            version,
            added,
            updated,
            removed,
        } => tracing::info!(
            source = "livsmedelsverket",
            %version,
            added,
            updated,
            removed,
            "loaded livsmedelsverket {version}: {added} added, {updated} updated, {removed} removed"
        ),
        SyncOutcome::Current { version } => tracing::info!(
            source = "livsmedelsverket",
            %version,
            "livsmedelsverket {version} is current"
        ),
        SyncOutcome::Older { snapshot, stored } => tracing::warn!(
            source = "livsmedelsverket",
            %snapshot,
            %stored,
            "skipped livsmedelsverket {snapshot}: the database already has the newer {stored}"
        ),
    }
}

/// Installs the Ctrl-C and SIGTERM handlers now, and returns a future that
/// resolves when either signal arrives. k3s sends SIGTERM to stop the pod.
///
/// The handlers are installed when this is called, not when the future is
/// first polled, so a signal during startup isn't lost.
fn shutdown_signal() -> impl Future<Output = ()> + Send + 'static {
    #[cfg(unix)]
    let signals = {
        use tokio::signal::unix::SignalKind;
        (
            listen(SignalKind::interrupt(), "Ctrl-C"),
            listen(SignalKind::terminate(), "SIGTERM"),
        )
    };

    async move {
        #[cfg(unix)]
        {
            let (mut interrupt, mut terminate) = signals;
            tokio::select! {
                () = recv(&mut interrupt) => {},
                () = recv(&mut terminate) => {},
            }
        }
        // Only for local development; the container runs on Linux.
        #[cfg(not(unix))]
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
        tracing::info!("shutting down");
    }
}

#[cfg(unix)]
fn listen(
    kind: tokio::signal::unix::SignalKind,
    name: &str,
) -> Option<tokio::signal::unix::Signal> {
    tokio::signal::unix::signal(kind)
        .inspect_err(|err| tracing::error!(error = %err, "cannot listen for {name}"))
        .ok()
}

/// Waits for the signal, or forever if its handler couldn't be installed.
#[cfg(unix)]
async fn recv(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            signal.recv().await;
        }
        None => std::future::pending().await,
    }
}
