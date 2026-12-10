//! Immich v3.4.2 compatible HTTP API.

mod album_notify;
mod auth;
mod config;
mod core_plugin;
mod dto;
mod error;
mod extra;
mod files;
mod generated {
    #[allow(dead_code)]
    pub mod dto;
    pub mod routes;
}
mod license;
mod mail;
mod oauth;
mod plugin_host;
mod routes;
mod state;
mod webauthn;
mod worker;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, Request};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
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
        maintenance: crate::state::Maintenance::new(),
        album_mail: crate::state::AlbumMail::default(),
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
    if let Some(url) = state.settings.redis_url.clone() {
        match state.jobs.attach_redis(&url) {
            Ok(()) => tracing::info!("unfinished jobs will be stored in Redis"),
            Err(error) => {
                tracing::warn!(%error, "Redis is configured but not reachable; jobs stay in memory");
            }
        }
    }
    if let Err(error) = lightbox_db::ensure_core_plugin(&state.pool).await {
        tracing::warn!(%error, "core workflow plugin was not seeded");
    }
    state.jobs.stage_bullmq();
    let handler: Arc<dyn JobHandler> = Arc::new(state.clone());
    state.jobs.start(handler);
    state.jobs.enqueue(
        lightbox_jobs::Job::new(lightbox_jobs::BACKGROUND, "MemoryGenerate")
            .with_data(serde_json::json!({"action": "memories"})),
    );
    if state.settings.environment == "production" {
        state.jobs.enqueue(
            lightbox_jobs::Job::new(lightbox_jobs::BACKGROUND, "VersionCheck")
                .with_data(serde_json::json!({"action": "version"})),
        );
    }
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
        .layer(middleware::from_fn_with_state(
            state.clone(),
            maintenance_gate,
        ))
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

async fn maintenance_gate(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let token = request
        .headers()
        .get("x-immich-maintenance-token")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            request
                .headers()
                .get("cookie")
                .and_then(|value| value.to_str().ok())
                .and_then(|cookie| {
                    cookie.split(';').find_map(|part| {
                        let (name, value) = part.trim().split_once('=')?;
                        (name == "immich_maintenance_token").then(|| value.to_string())
                    })
                })
        });
    let path = request.uri().path();
    let open = path.starts_with("/api/admin/maintenance")
        || path == "/api/server/ping"
        || path == "/api/server/version"
        || path == "/api/server/features";
    if open || state.maintenance.allows(token.as_deref()) {
        return next.run(request).await;
    }
    crate::error::ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "server is in maintenance",
    )
    .into_response()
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
        let (tx, mut rx) = tokio::sync::mpsc::channel::<notify::Event>(64);
        let mut watcher =
            match notify::recommended_watcher(move |event: Result<notify::Event, notify::Error>| {
                if let Ok(event) = event {
                    let _ = tx.blocking_send(event);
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
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            tokio::time::sleep(Duration::from_secs(2)).await;
            while let Ok(event) = rx.try_recv() {
                batch.push(event);
            }
            let Ok(libraries) = lightbox_db::list_libraries(&state.pool).await else {
                continue;
            };
            for event in batch {
                let removed = matches!(event.kind, notify::EventKind::Remove(_));
                for path in event.paths {
                    let Some(library) = libraries.iter().find(|library| {
                        library
                            .import_paths
                            .iter()
                            .any(|root| path.starts_with(root))
                    }) else {
                        continue;
                    };
                    if removed {
                        state.jobs.enqueue(
                            Job::new(LIBRARY, "LibraryRemove")
                                .library(library.id)
                                .with_data(serde_json::json!({
                                    "action": "offline",
                                    "path": path.to_string_lossy(),
                                })),
                        );
                    } else {
                        state
                            .jobs
                            .enqueue(Job::new(LIBRARY, "LibraryScan").library(library.id));
                    }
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
        let spec =
            include_str!("../../../open-api/immich-openapi-specs.json").replace("\r\n", "\n");
        let digest = hex::encode(sha2::Sha256::digest(spec.as_bytes()));
        assert_eq!(digest, hash);
        let value: serde_json::Value = serde_json::from_str(&spec).expect("openapi json");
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

    #[test]
    fn generated_dtos_round_trip_a_string_and_an_integer_enum() {
        let kind: crate::generated::dto::AssetTypeEnum =
            serde_json::from_str("\"VIDEO\"").expect("asset type");
        assert_eq!(kind, crate::generated::dto::AssetTypeEnum::Video);
        assert_eq!(serde_json::to_string(&kind).expect("json"), "\"VIDEO\"");
        let rung: crate::generated::dto::HlsVideoResolution =
            serde_json::from_str("720").expect("resolution");
        assert_eq!(rung, crate::generated::dto::HlsVideoResolution::N720);
        assert_eq!(serde_json::to_string(&rung).expect("json"), "720");
    }
}
