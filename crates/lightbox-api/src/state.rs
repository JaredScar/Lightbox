use std::sync::Arc;

use lightbox_db::PgPool;
use lightbox_jobs::JobQueue;
use lightbox_media::ExifTool;
use lightbox_ml::MlClient;
use lightbox_realtime::Hub;

use crate::config::Settings;
use crate::dto::{deep_merge, default_system_config};

impl AppState {
    pub async fn config(&self) -> serde_json::Value {
        let mut merged = default_system_config(&self.settings.ml_url);
        match lightbox_db::system_metadata(&self.pool, "system-config").await {
            Ok(Some(stored)) => deep_merge(&mut merged, &stored),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "system config unreadable, using defaults"),
        }
        merged
    }
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub settings: Arc<Settings>,
    pub jobs: JobQueue,
    pub hub: Hub,
    pub ml: MlClient,
    pub exiftool: Arc<ExifTool>,
}
