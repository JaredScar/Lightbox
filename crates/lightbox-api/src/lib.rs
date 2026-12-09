//! Immich v3.4.2 compatible HTTP API.

mod auth;
mod config;
mod dto;
mod error;
mod files;
mod generated {
    pub mod routes;
}
mod routes;
mod state;
mod worker;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use lightbox_jobs::{Job, JobHandler, LIBRARY};
use lightbox_ml::MlClient;
use lightbox_realtime::{Hub, TokenLookup};
use notify::Watcher;
use tokio::net::TcpListener;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

use config::ensure_writable;
pub use config::Settings;
use state::AppState;

pub async fn serve(settings: Settings) -> Result<(), String> {
    let pool = lightbox_db::connect(&settings.database_url)
        .await
        .map_err(|error| error.to_string())?;
    lightbox_db::assert_ready(&pool).await?;
    ensure_writable(&settings.media_location)?;
    let ml = MlClient::new(&settings.ml_url);
    if settings.environment != "test" && !ml.ping().await {
        tracing::warn!(url = %settings.ml_url, "machine learning is not reachable; smart search and faces will wait");
    }
    let (socket_layer, io) = lightbox_realtime::pair();
    let state = AppState {
        pool: pool.clone(),
        settings: Arc::new(settings),
        jobs: lightbox_jobs::JobQueue::new(),
        hub: Hub::new(io.clone()),
        ml,
        exiftool: Arc::new(lightbox_media::ExifTool::new()),
    };
    let lookup_pool = pool.clone();
    let lookup: TokenLookup = Arc::new(move |token| {
        let pool = lookup_pool.clone();
        Box::pin(async move {
            match auth::user_id_for_token(&pool, &token).await {
                Ok(id) => id,
                Err(error) => {
                    tracing::debug!(%error, "socket auth lookup failed");
                    None
                }
            }
        })
    });
    lightbox_realtime::register_namespace(&io, lookup);
    let handler: Arc<dyn JobHandler> = Arc::new(state.clone());
    state.jobs.start(handler);
    if state.settings.job_sweep {
        state.sweep().await;
    }
    watch_libraries(state.clone());

    let mut app = Router::new()
        .route("/.well-known/immich", get(routes::well_known))
        .route("/.well-known/webauthn", get(routes::webauthn))
        .route("/favicon.ico", get(routes::favicon))
        .nest("/api", routes::api_router())
        .fallback(routes::spa_fallback)
        .layer(middleware::from_fn(correlation))
        .layer(socket_layer)
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024 * 1024))
        .with_state(state.clone());
    if state.settings.environment == "development" {
        app = app.layer(CorsLayer::permissive());
    }

    let addr = format!("{}:{}", state.settings.host, state.settings.port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|error| error.to_string())?;
    tracing::info!(
        openapi = crate::generated::routes::OPENAPI_SHA256,
        routes = crate::generated::routes::ROUTE_COUNT,
        listed = crate::generated::routes::ROUTES.len(),
        "Lightbox Server is listening on http://{addr} (Immich API v3.4.2)"
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await
        .map_err(|error| error.to_string())
}

async fn correlation(request: Request<axum::body::Body>, next: Next) -> Response {
    let id = request
        .headers()
        .get("x-correlation-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let mut response = next.run(request).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert("x-correlation-id", value);
    }
    response
}

fn watch_libraries(state: AppState) {
    tokio::spawn(async move {
        let config = state.config().await;
        if !dto::bool_at(&config, &["library", "watch", "enabled"], false) {
            return;
        }
        let Ok(libraries) = lightbox_db::list_libraries(&state.pool).await else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(8);
        let mut watcher =
            match notify::recommended_watcher(move |event: Result<notify::Event, notify::Error>| {
                if event.is_ok() {
                    let _ = tx.blocking_send(());
                }
            }) {
                Ok(watcher) => watcher,
                Err(error) => {
                    tracing::warn!(%error, "library watch unavailable");
                    return;
                }
            };
        for library in &libraries {
            for path in &library.import_paths {
                if let Err(error) =
                    watcher.watch(std::path::Path::new(path), notify::RecursiveMode::Recursive)
                {
                    tracing::warn!(%error, path, "watch failed");
                }
            }
        }
        while rx.recv().await.is_some() {
            tokio::time::sleep(Duration::from_secs(2)).await;
            while rx.try_recv().is_ok() {}
            if let Ok(libraries) = lightbox_db::list_libraries(&state.pool).await {
                for library in libraries {
                    state
                        .jobs
                        .enqueue(Job::new(LIBRARY, "LibraryScan").library(library.id));
                }
            }
        }
        drop(watcher);
    });
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("sigterm");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}

#[cfg(test)]
mod tests {
    use sha2::Digest;

    #[test]
    fn openapi_pin_matches_generated_routes() {
        let pin = include_str!("../../../UPSTREAM_VERSION");
        let hash = pin
            .lines()
            .find_map(|line| line.strip_prefix("openapi_sha256="))
            .expect("pin");
        assert_eq!(hash, crate::generated::routes::OPENAPI_SHA256);
        let spec = include_str!("../../../open-api/immich-openapi-specs.json");
        let digest = hex::encode(sha2::Sha256::digest(spec.as_bytes()));
        assert_eq!(digest, hash);
        let value: serde_json::Value = serde_json::from_str(spec).expect("openapi json");
        let methods = value["paths"]
            .as_object()
            .expect("paths")
            .values()
            .map(|item| {
                item.as_object()
                    .map(|methods| {
                        methods
                            .keys()
                            .filter(|method| {
                                matches!(
                                    method.as_str(),
                                    "get"
                                        | "post"
                                        | "put"
                                        | "patch"
                                        | "delete"
                                        | "head"
                                        | "options"
                                )
                            })
                            .count()
                    })
                    .unwrap_or(0)
            })
            .sum::<usize>();
        assert_eq!(methods, crate::generated::routes::ROUTE_COUNT);
        assert_eq!(crate::generated::routes::ROUTES.len(), methods);
    }
}
