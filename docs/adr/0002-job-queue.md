# ADR 0002 — Job queue in compat mode

## Status

Accepted, 2026-12-09.

## Context

The plan called for a Postgres queue (`SELECT … FOR UPDATE SKIP LOCKED`) so Redis could be dropped. Compat mode is not allowed to create tables. Immich's queue lives in Redis (BullMQ), not in a table Lightbox can claim.

Durable progress already exists on `asset_job_status` (`metadataExtractedAt`, face and clip timestamps, and the related columns).

## Decision

Each queue is an in-process `mpsc` channel plus a worker semaphore. Queue names match the admin Jobs page: `thumbnailGeneration`, `metadataExtraction`, `videoConversion`, `faceDetection`, `facialRecognition`, `smartSearch`, `duplicateDetection`, `backgroundTask`, `storageTemplateMigration`, `migration`, `search`, `sidecar`, `library`, `notifications`, `backupDatabase`, `ocr`, `workflow`, `integrityCheck`, `editor`.

Concurrency matches the v3.4.2 defaults: 3 thumbnails, 5 metadata, 1 video, 2 faces and facial recognition, 2 smart search and duplicates, 5 background, migration, search, sidecar, library, notifications, and workflows, 2 editor, and 1 for video-adjacent queues that are not listed. A failed job is not retried, matching BullMQ's default of one attempt. Pause is checked before the next receive, so a paused queue leaves jobs in the channel.

`clear-failed` clears the failed-job list. `empty` also advances a per-queue epoch and zeros the waiting and delayed counters. Workers discard a job whose epoch no longer matches, which is how an in-process channel drops queued work. A job that has already started still finishes.

A startup sweep, when `LIGHTBOX_JOB_SWEEP` is true (the default), enqueues at most 200 missing-metadata assets, 200 missing thumbnails, 50 CLIP jobs, and 50 face jobs, and only the ML jobs when machine learning is enabled. It does not enqueue every video on boot.

## Amendment (2026-12-09)

Unfinished jobs are also written to Redis when `REDIS_URL` is a `redis://` or `rediss://` URL, or when `REDIS_HOSTNAME` is set. The server pings Redis at startup. A failed ping, or no Redis setting at all, leaves the queue in memory. `docker/lightbox.yml` sets `REDIS_HOSTNAME=redis` and starts that service. A local run that leaves the variable unset does not connect.

The keys are Lightbox hashes, `lightbox:jobs:{queue}`, not BullMQ payloads. `empty` deletes that queue's hash. On the next start the server reads the hashes and enqueues those jobs before workers run. A job that finishes, is skipped, or exhausts its retries is removed. This is not a Postgres queue, and compat mode still creates no tables.

When Redis is reachable, startup reads every id in `immich_bull:{queue}:wait`, `paused`, `active`, `delayed`, and `prioritized`, copies those jobs into the Lightbox journal, and removes them from those BullMQ lists. Active jobs are queued again because the Node worker is gone. The admin Jobs page reads the Lightbox counters. Concurrency follows the v3.4.2 defaults, and a job is not retried after it fails.

## Consequences

Without Redis, jobs disappear on process exit. After a restart the sweep re-queues unfinished metadata, thumbnails, CLIP, and faces within the caps above. With Redis, those jobs and any other unfinished job are replayed, including video conversion that the sweep does not scan for. The sweep caps still apply only to the sweep, not to the journal.
