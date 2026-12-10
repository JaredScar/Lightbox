use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use uuid::Uuid;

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
    pub maintenance: Maintenance,
    pub album_mail: AlbumMail,
}

/// Generation counter for the five-minute album-update mail debounce.
#[derive(Clone, Default)]
pub struct AlbumMail {
    generations: Arc<Mutex<HashMap<(Uuid, Uuid), u64>>>,
}

impl AlbumMail {
    pub fn bump(&self, album: Uuid, user: Uuid) -> u64 {
        let mut map = self.generations.lock().expect("album mail");
        let next = map.entry((album, user)).or_insert(0);
        *next += 1;
        *next
    }

    pub fn current(&self, album: Uuid, user: Uuid) -> u64 {
        self.generations
            .lock()
            .expect("album mail")
            .get(&(album, user))
            .copied()
            .unwrap_or(0)
    }
}

#[derive(Clone)]
pub struct Maintenance {
    inner: Arc<Mutex<MaintenanceInner>>,
}

struct MaintenanceInner {
    active: bool,
    action: String,
    progress: i64,
    task: Option<String>,
    error: Option<String>,
    token: Option<String>,
}

impl Maintenance {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(MaintenanceInner {
                active: false,
                action: "end".into(),
                progress: 0,
                task: None,
                error: None,
                token: None,
            })),
        }
    }

    pub fn status(&self) -> serde_json::Value {
        let guard = self.inner.lock().expect("maintenance");
        serde_json::json!({
            "active": guard.active,
            "action": guard.action,
            "progress": guard.progress,
            "task": guard.task,
            "error": guard.error,
        })
    }

    pub fn set(&self, action: &str) -> Option<String> {
        let mut guard = self.inner.lock().expect("maintenance");
        guard.action = action.to_string();
        guard.error = None;
        match action {
            "end" => {
                guard.active = false;
                guard.token = None;
                guard.progress = 0;
                guard.task = None;
                None
            }
            _ => {
                guard.active = true;
                let token = uuid::Uuid::new_v4().to_string();
                guard.token = Some(token.clone());
                guard.progress = 0;
                guard.task = Some(action.to_string());
                Some(token)
            }
        }
    }

    pub fn fail(&self, error: String) {
        let mut guard = self.inner.lock().expect("maintenance");
        guard.error = Some(error);
        guard.progress = 100;
    }

    pub fn allows(&self, token: Option<&str>) -> bool {
        let guard = self.inner.lock().expect("maintenance");
        if !guard.active {
            return true;
        }
        token.is_some() && token == guard.token.as_deref()
    }
}
