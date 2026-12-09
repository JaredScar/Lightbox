# ADR 0002 — In-memory job queue in compat mode

## Status

Accepted, 2026-12-09.

## Context

The plan called for a Postgres queue (`SELECT … FOR UPDATE SKIP LOCKED`) so Redis could be dropped. Compat mode is not allowed to create tables. Immich's queue lives in Redis (BullMQ), not in a table Lightbox can claim.

Durable progress already exists on `asset_job_status` (`metadataExtractedAt`, face and clip timestamps, and the related columns).

## Decision

Each queue is an in-process `mpsc` channel plus a worker semaphore. Queue names match the admin Jobs page: `thumbnailGeneration`, `metadataExtraction`, `videoConversion`, `faceDetection`, `facialRecognition`, `smartSearch`, `duplicateDetection`, `backgroundTask`, `storageTemplateMigration`, `migration`, `search`, `sidecar`, `library`, `notifications`, `backupDatabase`, `ocr`, `workflow`, `integrityCheck`, `editor`.

Concurrency is 3 for thumbnails, 5 for metadata, 1 for video, 2 for faces, facial recognition, CLIP, and background work, and 1 otherwise. A job retries up to 3 times with a 200ms × 2^attempt delay. Pause is checked before the next receive, so a paused queue leaves jobs in the channel.

`empty` and `clear-failed` both clear the failed-job list only. They cannot drain a channel that workers already hold.

A startup sweep, when `LIGHTBOX_JOB_SWEEP` is true (the default), enqueues at most 200 missing-metadata assets, 200 missing thumbnails, 50 CLIP jobs, and 50 face jobs, and only the ML jobs when machine learning is enabled. It does not enqueue every video on boot.

Redis remains in `docker/lightbox.yml` so the surrounding stack matches upstream. The binary never opens a Redis connection.

## Consequences

Jobs disappear on process exit. After a restart the sweep re-queues unfinished metadata, thumbnails, CLIP, and faces within the caps above. Video conversion is not part of that sweep; an upload of a video still enqueues it immediately.
