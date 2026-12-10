//! Optional Redis copy of queued jobs.
//!
//! The admin API still reads the in-process counters. Redis only keeps enough
//! to replay work after a restart. The key layout is Lightbox's, not BullMQ's.

use std::time::Duration;

use redis::Commands;
use uuid::Uuid;

use crate::{Job, ALL_QUEUES};

pub struct RedisJournal {
    client: redis::Client,
}

impl RedisJournal {
    pub fn connect(url: &str) -> Result<Self, String> {
        let client = redis::Client::open(url).map_err(|error| error.to_string())?;
        let mut conn = client
            .get_connection_with_timeout(Duration::from_secs(2))
            .map_err(|error| error.to_string())?;
        let pong: String = redis::cmd("PING")
            .query(&mut conn)
            .map_err(|error| error.to_string())?;
        if pong != "PONG" {
            return Err(format!("Redis PING returned {pong}"));
        }
        Ok(Self { client })
    }

    pub fn remember(&self, job: &Job) {
        let Ok(mut conn) = self.connection() else {
            return;
        };
        let _: Result<(), _> = conn.hset(key(job.queue), job.id.to_string(), encode(job));
    }

    pub fn forget(&self, job: &Job) {
        let Ok(mut conn) = self.connection() else {
            return;
        };
        let _: Result<(), _> = conn.hdel(key(job.queue), job.id.to_string());
    }

    pub fn clear(&self, queue: &str) {
        let Ok(mut conn) = self.connection() else {
            return;
        };
        let _: Result<(), _> = conn.del(key(queue));
    }

    pub fn load(&self) -> Vec<Job> {
        let Ok(mut conn) = self.connection() else {
            return Vec::new();
        };
        let mut jobs = Vec::new();
        for queue in ALL_QUEUES {
            let stored: std::collections::HashMap<String, String> = match conn.hgetall(key(queue)) {
                Ok(stored) => stored,
                Err(error) => {
                    tracing::warn!(%error, queue, "could not read the job journal");
                    continue;
                }
            };
            for (id, payload) in stored {
                match decode(queue, &id, &payload) {
                    Some(job) => jobs.push(job),
                    None => {
                        let _: Result<(), _> = conn.hdel(key(queue), &id);
                    }
                }
            }
        }
        jobs
    }

    /// Move Immich BullMQ jobs into Lightbox jobs.
    ///
    /// Immich sets the BullMQ prefix to `immich_bull`. Waiting, paused, active,
    /// delayed, and prioritized jobs are copied. Active work is queued again
    /// because the Node worker is no longer running.
    pub fn take_bullmq(&self) -> Vec<Job> {
        let Ok(mut conn) = self.connection() else {
            return Vec::new();
        };
        let mut jobs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for queue in ALL_QUEUES {
            let mut ids = Vec::new();
            for list in ["wait", "paused", "active"] {
                let key = bull_list(queue, list);
                let found: Vec<String> = conn.lrange(&key, 0, -1).unwrap_or_default();
                for id in &found {
                    let _: Result<i32, _> = conn.lrem(&key, 0, id);
                }
                ids.extend(found);
            }
            for list in ["delayed", "prioritized"] {
                let key = bull_list(queue, list);
                let found: Vec<String> = conn.zrange(&key, 0, -1).unwrap_or_default();
                if !found.is_empty() {
                    let _: Result<i32, _> = conn.zrem(&key, found.clone());
                }
                ids.extend(found);
            }
            for id in ids {
                if !seen.insert(format!("{queue}:{id}")) {
                    continue;
                }
                let key = bull_job(queue, &id);
                let Ok(name) = conn.hget::<_, _, String>(&key, "name") else {
                    continue;
                };
                let Ok(raw) = conn.hget::<_, _, String>(&key, "data") else {
                    continue;
                };
                let data: serde_json::Value =
                    serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({}));
                let mut job = Job::new(queue, static_name(&name)).with_data(data.clone());
                if let Some(asset_id) = data["id"]
                    .as_str()
                    .and_then(|text| Uuid::parse_str(text).ok())
                {
                    job = job.asset(asset_id);
                }
                jobs.push(job);
            }
        }
        jobs
    }

    fn connection(&self) -> Result<redis::Connection, ()> {
        self.client
            .get_connection_with_timeout(Duration::from_secs(2))
            .map_err(|error| {
                tracing::warn!(%error, "job journal lost its Redis connection");
            })
    }
}

pub const BULL_PREFIX: &str = "immich_bull";

pub fn bull_list(queue: &str, list: &str) -> String {
    format!("{BULL_PREFIX}:{queue}:{list}")
}

fn bull_job(queue: &str, id: &str) -> String {
    format!("{BULL_PREFIX}:{queue}:{id}")
}

fn key(queue: &str) -> String {
    format!("lightbox:jobs:{queue}")
}

fn encode(job: &Job) -> String {
    serde_json::json!({
        "id": job.id,
        "queue": job.queue,
        "assetId": job.asset_id,
        "libraryId": job.library_id,
        "name": job.name,
        "attempt": job.attempt,
        "force": job.force,
        "data": job.data,
    })
    .to_string()
}

fn decode(queue: &'static str, id: &str, payload: &str) -> Option<Job> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    if value["queue"].as_str() != Some(queue) {
        return None;
    }
    Some(Job {
        id: Uuid::parse_str(id).ok()?,
        queue,
        name: static_name(value["name"].as_str().unwrap_or("replay")),
        asset_id: uuid_field(&value, "assetId"),
        library_id: uuid_field(&value, "libraryId"),
        attempt: value["attempt"].as_u64().unwrap_or(0) as u32,
        force: value["force"].as_bool().unwrap_or(false),
        epoch: 0,
        data: value
            .get("data")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({})),
    })
}

pub fn static_name(name: &str) -> &'static str {
    match name {
        "AssetExtractMetadata" => "AssetExtractMetadata",
        "AssetGenerateThumbnails" => "AssetGenerateThumbnails",
        "AssetEncodeVideo" => "AssetEncodeVideo",
        "AssetEncodeClip" => "AssetEncodeClip",
        "AssetDetectFaces" => "AssetDetectFaces",
        "FacialRecognition" => "FacialRecognition",
        "AssetDetectDuplicates" => "AssetDetectDuplicates",
        "SidecarCheck" => "SidecarCheck",
        "SidecarWrite" => "SidecarWrite",
        "SidecarQueueAll" => "SidecarQueueAll",
        "WorkflowAssetTrigger" => "WorkflowAssetTrigger",
        "VersionCheck" => "VersionCheck",
        "LibrarySync" => "LibrarySync",
        "LibraryScan" => "LibraryScan",
        "LibraryRemove" => "LibraryRemove",
        "MemoryGenerate" => "MemoryGenerate",
        "Ocr" => "Ocr",
        "NotifyAlbumUpdate" => "NotifyAlbumUpdate",
        "NotifyAlbumInvite" => "NotifyAlbumInvite",
        "NotifyUserSignup" => "NotifyUserSignup",
        "SendMail" => "SendMail",
        "DatabaseBackup" => "DatabaseBackup",
        _ => "replay",
    }
}

fn uuid_field(value: &serde_json::Value, name: &str) -> Option<Uuid> {
    value[name]
        .as_str()
        .and_then(|text| Uuid::parse_str(text).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::THUMBNAIL;

    #[test]
    fn a_stored_job_round_trips() {
        let job = Job::new(THUMBNAIL, "GenerateThumbnails").asset(Uuid::nil());
        let text = encode(&job);
        let back = decode(THUMBNAIL, &job.id.to_string(), &text).expect("job");
        assert_eq!(back.queue, THUMBNAIL);
        assert_eq!(back.asset_id, Some(Uuid::nil()));
        assert_eq!(back.attempt, 0);
        assert!(!back.force);
    }

    #[test]
    fn bullmq_keys_use_the_immich_prefix() {
        assert_eq!(
            bull_list("thumbnailGeneration", "wait"),
            "immich_bull:thumbnailGeneration:wait"
        );
        assert_eq!(
            bull_list("metadataExtraction", "delayed"),
            "immich_bull:metadataExtraction:delayed"
        );
    }

    #[test]
    fn a_payload_for_another_queue_is_dropped() {
        let job = Job::new(THUMBNAIL, "GenerateThumbnails");
        let text = encode(&job);
        assert!(decode(crate::METADATA, &job.id.to_string(), &text).is_none());
    }
}
