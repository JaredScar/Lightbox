//! In-process job queue. Queue names match Immich's admin Jobs page.
//!
//! Compat mode does not create tables. Queue position lives in memory.
//! Durable progress for metadata and faces stays on upstream `asset_job_status`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Semaphore};
use uuid::Uuid;

pub const THUMBNAIL: &str = "thumbnailGeneration";
pub const METADATA: &str = "metadataExtraction";
pub const VIDEO: &str = "videoConversion";
pub const FACE_DETECTION: &str = "faceDetection";
pub const FACIAL_RECOGNITION: &str = "facialRecognition";
pub const SMART_SEARCH: &str = "smartSearch";
pub const DUPLICATES: &str = "duplicateDetection";
pub const BACKGROUND: &str = "backgroundTask";
pub const STORAGE_TEMPLATE: &str = "storageTemplateMigration";
pub const MIGRATION: &str = "migration";
pub const SEARCH: &str = "search";
pub const SIDECAR: &str = "sidecar";
pub const LIBRARY: &str = "library";
pub const NOTIFICATION: &str = "notifications";
pub const BACKUP: &str = "backupDatabase";
pub const OCR: &str = "ocr";
pub const WORKFLOW: &str = "workflow";
pub const INTEGRITY: &str = "integrityCheck";
pub const EDITOR: &str = "editor";

pub const ALL_QUEUES: &[&str] = &[
    THUMBNAIL,
    METADATA,
    VIDEO,
    FACE_DETECTION,
    FACIAL_RECOGNITION,
    SMART_SEARCH,
    DUPLICATES,
    BACKGROUND,
    STORAGE_TEMPLATE,
    MIGRATION,
    SEARCH,
    SIDECAR,
    LIBRARY,
    NOTIFICATION,
    BACKUP,
    OCR,
    WORKFLOW,
    INTEGRITY,
    EDITOR,
];

const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone)]
pub struct Job {
    pub id: Uuid,
    pub queue: &'static str,
    pub name: &'static str,
    pub asset_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub attempt: u32,
    pub force: bool,
}

impl Job {
    pub fn new(queue: &'static str, name: &'static str) -> Self {
        Self {
            id: Uuid::new_v4(),
            queue,
            name,
            asset_id: None,
            library_id: None,
            attempt: 0,
            force: false,
        }
    }

    pub fn asset(mut self, id: Uuid) -> Self {
        self.asset_id = Some(id);
        self
    }

    pub fn library(mut self, id: Uuid) -> Self {
        self.library_id = Some(id);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOutcome {
    Done,
    Retry,
    Skip,
}

#[async_trait]
pub trait JobHandler: Send + Sync {
    async fn handle(&self, job: Job) -> Result<JobOutcome, String>;
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueStats {
    pub active: i64,
    pub completed: i64,
    pub failed: i64,
    pub delayed: i64,
    pub waiting: i64,
    pub paused: i64,
    pub is_paused: bool,
}

#[derive(Clone, Default)]
struct QueueState {
    waiting: usize,
    active: usize,
    completed: u64,
    failed: u64,
    delayed: usize,
    paused: bool,
    failed_jobs: Vec<Value>,
}

type QueueReceiver = (&'static str, mpsc::UnboundedReceiver<Job>);

#[derive(Clone)]
pub struct JobQueue {
    inner: Arc<Inner>,
}

struct Inner {
    senders: HashMap<&'static str, mpsc::UnboundedSender<Job>>,
    receivers: Mutex<Option<Vec<QueueReceiver>>>,
    stats: Mutex<HashMap<&'static str, QueueState>>,
    concurrency: HashMap<&'static str, usize>,
    started: AtomicBool,
}

impl Default for JobQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl JobQueue {
    pub fn new() -> Self {
        let mut senders = HashMap::new();
        let mut receivers = Vec::new();
        let mut stats = HashMap::new();
        for name in ALL_QUEUES {
            let (tx, rx) = mpsc::unbounded_channel();
            senders.insert(*name, tx);
            receivers.push((*name, rx));
            stats.insert(*name, QueueState::default());
        }
        Self {
            inner: Arc::new(Inner {
                senders,
                receivers: Mutex::new(Some(receivers)),
                stats: Mutex::new(stats),
                concurrency: HashMap::from([
                    (THUMBNAIL, 3),
                    (METADATA, 5),
                    (VIDEO, 1),
                    (FACE_DETECTION, 2),
                    (FACIAL_RECOGNITION, 2),
                    (SMART_SEARCH, 2),
                    (LIBRARY, 1),
                    (BACKGROUND, 2),
                ]),
                started: AtomicBool::new(false),
            }),
        }
    }

    pub fn enqueue(&self, job: Job) -> bool {
        let Some(tx) = self.inner.senders.get(job.queue) else {
            return false;
        };
        {
            let mut stats = self.inner.stats.lock().expect("queue stats");
            if let Some(state) = stats.get_mut(job.queue) {
                if job.attempt == 0 {
                    state.waiting += 1;
                } else {
                    state.delayed = state.delayed.saturating_sub(1);
                    state.waiting += 1;
                }
            }
        }
        tx.send(job).is_ok()
    }

    pub fn set_paused(&self, queue: &str, paused: bool) {
        let mut stats = self.inner.stats.lock().expect("queue stats");
        if let Some(state) = stats.get_mut(queue) {
            state.paused = paused;
        }
    }

    pub fn clear_failed(&self, queue: &str) {
        let mut stats = self.inner.stats.lock().expect("queue stats");
        if let Some(state) = stats.get_mut(queue) {
            state.failed_jobs.clear();
            state.failed = 0;
        }
    }

    pub fn stats(&self, queue: &str) -> Option<QueueStats> {
        let stats = self.inner.stats.lock().expect("queue stats");
        stats.get(queue).map(QueueState::snapshot)
    }

    pub fn all_stats(&self) -> Vec<(&'static str, QueueStats)> {
        ALL_QUEUES
            .iter()
            .filter_map(|name| self.stats(name).map(|stats| (*name, stats)))
            .collect()
    }

    pub fn failed_jobs(&self, queue: &str) -> Vec<Value> {
        self.inner
            .stats
            .lock()
            .expect("queue stats")
            .get(queue)
            .map(|state| state.failed_jobs.clone())
            .unwrap_or_default()
    }

    pub fn start(&self, handler: Arc<dyn JobHandler>) {
        if self.inner.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let receivers = self
            .inner
            .receivers
            .lock()
            .expect("receivers")
            .take()
            .unwrap_or_default();
        for (name, rx) in receivers {
            let workers = self.inner.concurrency.get(name).copied().unwrap_or(1);
            spawn_queue(self.inner.clone(), name, rx, workers, handler.clone());
        }
    }
}

impl QueueState {
    fn snapshot(&self) -> QueueStats {
        QueueStats {
            active: self.active as i64,
            completed: self.completed as i64,
            failed: self.failed as i64,
            delayed: self.delayed as i64,
            waiting: self.waiting as i64,
            paused: i64::from(self.paused),
            is_paused: self.paused,
        }
    }
}

fn spawn_queue(
    inner: Arc<Inner>,
    name: &'static str,
    mut rx: mpsc::UnboundedReceiver<Job>,
    workers: usize,
    handler: Arc<dyn JobHandler>,
) {
    let limit = Arc::new(Semaphore::new(workers.max(1)));
    tokio::spawn(async move {
        loop {
            if is_paused(&inner, name) {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            let Some(job) = rx.recv().await else {
                break;
            };
            let permit = limit.clone().acquire_owned().await.expect("semaphore");
            note_started(&inner, name);
            let inner = inner.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let _permit = permit;
                run_job(inner, handler, job).await;
            });
        }
    });
}

async fn run_job(inner: Arc<Inner>, handler: Arc<dyn JobHandler>, job: Job) {
    let queue = job.queue;
    let attempt = job.attempt;
    match handler.handle(job.clone()).await {
        Ok(JobOutcome::Done | JobOutcome::Skip) => note_finished(&inner, queue, true, None),
        Ok(JobOutcome::Retry) | Err(_) if attempt + 1 < MAX_ATTEMPTS => {
            note_delayed(&inner, queue);
            let mut retry = job;
            retry.attempt += 1;
            let delay = Duration::from_millis(200_u64.saturating_mul(1 << retry.attempt));
            requeue_later(inner, retry, delay);
        }
        Ok(JobOutcome::Retry) => {
            note_finished(
                &inner,
                queue,
                false,
                Some((job, "retry limit reached".to_string())),
            );
        }
        Err(error) => note_finished(&inner, queue, false, Some((job, error))),
    }
}

fn requeue_later(inner: Arc<Inner>, job: Job, delay: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let Some(sender) = inner.senders.get(job.queue).cloned() else {
            return;
        };
        if let Some(state) = inner.stats.lock().expect("queue stats").get_mut(job.queue) {
            state.delayed = state.delayed.saturating_sub(1);
            state.waiting += 1;
        }
        let _ = sender.send(job);
    });
}

fn is_paused(inner: &Inner, name: &str) -> bool {
    inner
        .stats
        .lock()
        .expect("queue stats")
        .get(name)
        .is_some_and(|state| state.paused)
}

fn note_started(inner: &Inner, name: &str) {
    if let Some(state) = inner.stats.lock().expect("queue stats").get_mut(name) {
        state.waiting = state.waiting.saturating_sub(1);
        state.active += 1;
    }
}

fn note_delayed(inner: &Inner, name: &str) {
    if let Some(state) = inner.stats.lock().expect("queue stats").get_mut(name) {
        state.active = state.active.saturating_sub(1);
        state.delayed += 1;
    }
}

fn note_finished(inner: &Inner, name: &str, ok: bool, failed: Option<(Job, String)>) {
    if let Some(state) = inner.stats.lock().expect("queue stats").get_mut(name) {
        state.active = state.active.saturating_sub(1);
        if ok {
            state.completed += 1;
        } else if let Some((job, error)) = failed {
            state.failed += 1;
            state.failed_jobs.push(json!({
                "id": job.id.to_string(),
                "name": job.name,
                "data": { "assetId": job.asset_id.map(|id| id.to_string()) },
                "timestamp": unix_ms(),
                "error": error,
            }));
            if state.failed_jobs.len() > 50 {
                state.failed_jobs.remove(0);
            }
        }
    }
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OkHandler;

    #[async_trait]
    impl JobHandler for OkHandler {
        async fn handle(&self, _job: Job) -> Result<JobOutcome, String> {
            Ok(JobOutcome::Done)
        }
    }

    #[tokio::test]
    async fn completes_a_metadata_job() {
        let queue = JobQueue::new();
        queue.start(Arc::new(OkHandler));
        assert!(queue.enqueue(Job::new(METADATA, "AssetExtractMetadata").asset(Uuid::nil())));
        for _ in 0..50 {
            if queue.stats(METADATA).unwrap().completed == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("job did not complete: {:?}", queue.stats(METADATA));
    }

    #[tokio::test]
    async fn pause_keeps_the_job_waiting() {
        let queue = JobQueue::new();
        queue.set_paused(METADATA, true);
        queue.start(Arc::new(OkHandler));
        assert!(queue.enqueue(Job::new(METADATA, "AssetExtractMetadata")));
        tokio::time::sleep(Duration::from_millis(80)).await;
        let stats = queue.stats(METADATA).unwrap();
        assert_eq!(stats.completed, 0);
        assert!(stats.is_paused);
        assert_eq!(stats.waiting, 1);
    }
}
