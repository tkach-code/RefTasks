pub mod about;
pub mod artifacts;
pub mod attempts;
pub mod auth;
pub mod clock;
pub mod comments;
pub mod config;
pub mod context;
pub mod db;
pub mod downloads;
pub mod export;
pub mod health;
pub mod live;
pub mod members;
pub mod origin;
pub mod rooms;
pub mod rows;
pub mod tasks;

#[cfg(test)]
pub mod test_support;

use std::sync::Arc;
use std::time::Duration;

use axum::{Json, Router, extract::FromRef, extract::State, middleware, routing::get};
use leptos::prelude::*;
use leptos_axum::{LeptosRoutes, generate_route_list};
use rooms::Rooms;
use sqlx::SqlitePool;
use tower_sessions::ExpiredDeletion;
use tower_sessions_sqlx_store::SqliteStore;
use webauthn_rs::prelude::Webauthn;

use crate::app::{App, shell};
use crate::shared::AppError;
use config::Config;

/// Log an unexpected error and hide its details from the member.
pub fn internal(err: impl std::fmt::Display) -> AppError {
    tracing::error!(error = %err, "internal error");
    #[cfg(test)]
    eprintln!("internal error: {err}");
    AppError::Internal
}

/// Shared state for Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub leptos_options: LeptosOptions,
    pub pool: SqlitePool,
    pub config: Arc<Config>,
    pub webauthn: Arc<Webauthn>,
    /// Open artifacts being edited live.
    pub rooms: Rooms,
}

impl FromRef<AppState> for LeptosOptions {
    fn from_ref(state: &AppState) -> Self {
        state.leptos_options.clone()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Config(#[from] config::ConfigError),
    #[error("could not read the Leptos configuration: {0}")]
    Leptos(String),
    #[error(transparent)]
    Db(#[from] db::DbError),
    #[error("{0}")]
    Passkeys(String),
    #[error("could not set up the session store: {0}")]
    Sessions(sqlx::Error),
    #[error("could not build the HTTP client: {0}")]
    Http(reqwest::Error),
    #[error("could not listen on {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        source: std::io::Error,
    },
    #[error("server error: {0}")]
    Serve(std::io::Error),
}

/// Load configuration, open and migrate the database, and serve the app.
pub async fn run() -> Result<(), StartupError> {
    // A missing .env is fine: defaults and real environment variables still apply.
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();

    let config = Config::from_env()?;
    let conf = get_configuration(None).map_err(|e| StartupError::Leptos(e.to_string()))?;
    let leptos_options = conf.leptos_options;
    let addr = leptos_options.site_addr;

    let pool = db::connect_file(&config.database_path).await?;
    db::migrate(&pool).await?;
    tracing::info!(database = %config.database_path.display(), "database ready");

    let webauthn = auth::build_webauthn(&config).map_err(StartupError::Passkeys)?;

    let session_store = SqliteStore::new(pool.clone());
    session_store
        .migrate()
        .await
        .map_err(StartupError::Sessions)?;
    tokio::spawn(delete_expired_sessions(session_store.clone()));
    let sessions = auth::session_layer(session_store, &config);
    let expected_origin =
        origin::ExpectedOrigin::new(&config.rp_origin).map_err(StartupError::Passkeys)?;

    let http = about::client().map_err(StartupError::Http)?;

    let rooms = Rooms::new(pool.clone());
    let state = AppState {
        leptos_options: leptos_options.clone(),
        pool,
        rooms: rooms.clone(),
        config: Arc::new(config),
        webauthn: Arc::new(webauthn),
    };

    let routes = generate_route_list(App);
    let context_state = state.clone();
    let attempts = attempts::Attempts::default();
    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/api/artifacts/{id}/live", get(live::artifact_socket))
        .route("/api/share/{token}/live", get(live::share_socket))
        .route(
            "/api/artifacts/{id}/download",
            get(downloads::download_route),
        )
        .route(crate::shared::live::EXPORT_PATH, get(export::export_route))
        .route(
            crate::shared::drawing::TEXT_FONT_PATH,
            get(downloads::text_font_route),
        )
        .leptos_routes_with_context(
            &state,
            routes,
            move || {
                provide_context(context_state.pool.clone());
                provide_context(context_state.config.clone());
                provide_context(context_state.webauthn.clone());
                provide_context(context_state.rooms.clone());
                provide_context(attempts.clone());
                provide_context(http.clone());
            },
            {
                let options = leptos_options.clone();
                move || shell(options.clone())
            },
        )
        .fallback(leptos_axum::file_and_error_handler::<AppState, _>(shell))
        .layer(middleware::from_fn(auth::require_sign_in))
        .layer(sessions)
        // Outermost: a request from another origin is refused before anything else.
        .layer(middleware::from_fn_with_state(
            expected_origin,
            origin::same_origin_only,
        ))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|source| StartupError::Bind { addr, source })?;
    tracing::info!("listening on http://{addr}");

    // On SIGTERM (`docker stop`) or Ctrl-C: stop taking connections, let requests in
    // flight finish, then save every open artifact before exiting. Live sockets never
    // end by themselves, so the wait for them is cut short.
    let (stopping, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, app.into_make_service()).with_graceful_shutdown(async {
        shutdown_signal().await;
        tracing::info!("shutting down");
        let _ = stopping.send(());
    });
    let drained = async {
        match stopped.await {
            Ok(()) => tokio::time::sleep(DRAIN_TIME).await,
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        result = server => result.map_err(StartupError::Serve)?,
        () = drained => {}
    }
    rooms.save_all().await;
    tracing::info!("open artifacts saved; stopped");
    Ok(())
}

/// How long shutting down waits for requests in flight. Docker kills the process 10
/// seconds after `docker stop`, which leaves time to save.
const DRAIN_TIME: Duration = Duration::from_secs(3);

/// Resolves on Ctrl-C, or on SIGTERM where there is one. If a signal can't be watched,
/// that one never fires; the server keeps running.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %err, "can't watch for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                tracing::warn!(error = %err, "can't watch for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

/// Remove expired sessions from the database once an hour.
async fn delete_expired_sessions(store: SqliteStore) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
    loop {
        interval.tick().await;
        if let Err(err) = store.delete_expired().await {
            tracing::warn!(error = %err, "could not delete expired sessions");
        }
    }
}

async fn health_handler(
    State(state): State<AppState>,
) -> Result<Json<health::Health>, (axum::http::StatusCode, String)> {
    health::check(&state.pool).await.map(Json).map_err(|e| {
        tracing::error!(error = %e, "health check failed");
        (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "database unavailable".to_string(),
        )
    })
}
