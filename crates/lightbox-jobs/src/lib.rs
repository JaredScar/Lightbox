//! In-process job queue. Queue names match Immich's admin Jobs page.
//!
//! Compat mode does not create tables. Queue position lives in memory.
//! When `attach_redis` succeeds, unfinished jobs are also stored in Redis and
//! replayed on the next start. Durable progress for metadata and faces stays
//! on upstream `asset_job_status`.

mod durable;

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

/// Immich's BullMQ default is one attempt. A job that throws is failed.
const MAX_ATTEMPTS: u32 = 1;

#[derive(Debug, Clone)]
pub struct Job {
    pub id: Uuid,
    pub queue: &'static str,
    pub name: &'static str,
    pub asset_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub attempt: u32,
    pub force: bool,
    pub epoch: u64,
    pub data: Value,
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
            epoch: 0,
            data: json!({}),
        }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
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
    epoch: u64,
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
    journal: Mutex<Option<Arc<durable::RedisJournal>>>,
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
                    (DUPLICATES, 2),
                    (BACKGROUND, 5),
                    (MIGRATION, 5),
                    (SEARCH, 5),
                    (SIDECAR, 5),
                    (LIBRARY, 5),
                    (NOTIFICATION, 5),
                    (OCR, 1),
                    (WORKFLOW, 5),
                    (EDITOR, 2),
                    (INTEGRITY, 1),
                ]),
                started: AtomicBool::new(false),
                journal: Mutex::new(None),
            }),
        }
    }

    /// Keep unfinished jobs in Redis and replay them on [`Self::start`].
    /// Call this before `start`. A failed ping leaves the queue in memory.
    pub fn attach_redis(&self, url: &str) -> Result<(), String> {
        let journal = durable::RedisJournal::connect(url)?;
        *self.inner.journal.lock().expect("job journal") = Some(Arc::new(journal));
        Ok(())
    }

    /// Copy Immich BullMQ jobs into the Lightbox journal. [`Self::start`]
    /// replays that journal, so this must run before `start`.
    pub fn stage_bullmq(&self) {
        let Some(journal) = self.journal() else {
            return;
        };
        for job in journal.take_bullmq() {
            journal.remember(&job);
        }
    }

    pub fn enqueue(&self, mut job: Job) -> bool {
        let Some(tx) = self.inner.senders.get(job.queue).cloned() else {
            return false;
        };
        {
            let mut stats = self.inner.stats.lock().expect("queue stats");
            let Some(state) = stats.get_mut(job.queue) else {
                return false;
            };
            job.epoch = state.epoch;
            if job.attempt == 0 {
                state.waiting += 1;
            } else {
                state.delayed = state.delayed.saturating_sub(1);
                state.waiting += 1;
            }
        }
        if let Some(journal) = self.journal() {
            journal.remember(&job);
        }
        tx.send(job).is_ok()
    }

    /// Drop queued and delayed work. Jobs already running finish.
    /// An in-process channel cannot be drained, so each queue has an epoch:
    /// `empty` advances it and workers discard anything stamped with the old one.
    pub fn empty(&self, queue: &str) {
        let mut stats = self.inner.stats.lock().expect("queue stats");
        if let Some(state) = stats.get_mut(queue) {
            state.epoch = state.epoch.wrapping_add(1);
            state.waiting = 0;
            state.delayed = 0;
            state.failed = 0;
            state.failed_jobs.clear();
        }
        if let Some(journal) = self.journal() {
            journal.clear(queue);
        }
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
        if let Some(journal) = self.journal() {
            for job in journal.load() {
                self.enqueue(job);
            }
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
            if epoch_of(&inner, name) != job.epoch {
                if let Some(journal) = journal_of(&inner) {
                    journal.forget(&job);
                }
                continue;
            }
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
        Ok(JobOutcome::Done | JobOutcome::Skip) => {
            forget(&inner, &job);
            note_finished(&inner, queue, true, None);
        }
        Ok(JobOutcome::Retry) | Err(_) if attempt + 1 < MAX_ATTEMPTS => {
            if epoch_of(&inner, queue) != job.epoch {
                forget(&inner, &job);
                note_finished(&inner, queue, true, None);
                return;
            }
            note_delayed(&inner, queue);
            let mut retry = job;
            retry.attempt += 1;
            if let Some(journal) = journal_of(&inner) {
                journal.remember(&retry);
            }
            let delay = Duration::from_millis(200_u64.saturating_mul(1 << retry.attempt));
            requeue_later(inner, retry, delay);
        }
        Ok(JobOutcome::Retry) => {
            forget(&inner, &job);
            note_finished(
                &inner,
                queue,
                false,
                Some((job, "retry limit reached".to_string())),
            );
        }
        Err(error) => {
            forget(&inner, &job);
            note_finished(&inner, queue, false, Some((job, error)));
        }
    }
}

fn journal_of(inner: &Inner) -> Option<Arc<durable::RedisJournal>> {
    inner.journal.lock().expect("job journal").clone()
}

impl JobQueue {
    fn journal(&self) -> Option<Arc<durable::RedisJournal>> {
        journal_of(&self.inner)
    }
}

fn forget(inner: &Inner, job: &Job) {
    if let Some(journal) = journal_of(inner) {
        journal.forget(job);
    }
}

fn epoch_of(inner: &Inner, name: &str) -> u64 {
    inner
        .stats
        .lock()
        .expect("queue stats")
        .get(name)
        .map(|state| state.epoch)
        .unwrap_or(0)
}

fn requeue_later(inner: Arc<Inner>, job: Job, delay: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        if epoch_of(&inner, job.queue) != job.epoch {
            return;
        }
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

    #[tokio::test]
    async fn empty_discards_a_waiting_job() {
        let queue = JobQueue::new();
        queue.set_paused(METADATA, true);
        queue.start(Arc::new(OkHandler));
        assert!(queue.enqueue(Job::new(METADATA, "AssetExtractMetadata")));
        queue.empty(METADATA);
        queue.set_paused(METADATA, false);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let stats = queue.stats(METADATA).unwrap();
        assert_eq!(stats.completed, 0);
        assert_eq!(stats.waiting, 0);
        assert_eq!(stats.failed, 0);
    }
}
