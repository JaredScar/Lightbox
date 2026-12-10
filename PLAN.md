# PLAN.md — Lightbox (working name)

> A drop-in Rust replacement for the **Immich server**. It keeps the official Immich mobile apps, web client, Postgres database and machine-learning container, and replaces only the NestJS `immich-server` with one fast, low-memory Rust binary.

**How to use this plan (for AI agents):** Work top to bottom. Each phase has checkboxes plus an **Exit criteria** block. Don't start a phase until the previous phase's exit criteria pass. Tick boxes (`- [x]`) as you finish them and commit after each one. If a task turns out wrong or impossible, don't silently skip it. Add a note under **Decision log** at the bottom and move on.

---

## 1. Why this exists

Immich is a self-hosted Google Photos alternative with about 120K GitHub stars. Its backend is split into:

- `immich-server`: a **NestJS** API, plus background workers for thumbnails, metadata, transcoding and so on
- `immich-machine-learning`: a **Python** service. It exposes `POST /predict` (multipart image or text in, JSON out) and `GET /ping`.
- **Postgres**, with the **VectorChord** + pgvector extensions for smart search and face vectors
- **Redis**, for job queues

The Node server is the heavy, always-on part. **Lightbox replaces only that container.** Users swap one image in their `docker-compose.yml`, keep their existing database, upload folder, ML container and phone apps, and get a much lighter server.

**Why compatibility is the whole strategy:** a new photo app has to win users from scratch. A drop-in server inherits Immich's mobile apps, web UI and existing installs on day one.

## 2. Goals / non-goals

**Goals (v1.0)**
- Official Immich **mobile apps (iOS/Android)** connect, back up, browse and search with no changes
- Official Immich **web client** works (Lightbox serves the prebuilt static bundle)
- Runs against an **existing Immich database and upload folder** at the pinned upstream version, with no data migration
- Uses the official `immich-machine-learning` container for CLIP and faces
- Optional: no Redis required (jobs run in Postgres)
- Native single binary on Linux **and Windows**, plus a Docker image

**Non-goals (v1.0)**
- Reimplementing the ML service (call the official one over HTTP)
- A new web or mobile UI
- Supporting more than one upstream Immich version at a time (pin one, then upgrade on purpose)
- Features upstream marks experimental

**Performance targets.** Measure a baseline against upstream on the same box in Phase 0, then hit:
- Idle server RSS: **≤ 25% of upstream `immich-server`**
- Timeline first page (50k-asset library): **≤ 50% of upstream latency (p95)**
- Upload throughput (1,000 JPEGs from the CLI): **≥ upstream**
- Thumbnail generation throughput: **≥ upstream**, on the same libvips
- Cold start to healthy: **< 1 s**, excluding DB migrations

## 3. Licensing

- Immich is **AGPL-3.0**. Lightbox serves Immich's web bundle, mirrors its API and reads its schema, so license Lightbox as **AGPL-3.0** too. That's the safe default, and it keeps the project on good terms with upstream.
- You can read upstream code as a reference. If you port logic closely, keep attribution in file headers.
- Don't use "Immich" in the product name or logo. "Immich-compatible server" in the docs is fine.
- Contact the Immich maintainers early (Discussions/Discord). Being friendly and transparent matters for a compat project.

## 4. Stack

| Concern | Choice | Notes |
|---|---|---|
| HTTP | **axum** + tower | Streaming bodies, range requests, compression |
| DB | **sqlx** (Postgres) | Compile-time checked queries against the pinned upstream schema |
| Realtime | **socketioxide** | Upstream clients use Socket.IO for live events (**verify in Phase 0**) |
| Jobs | Postgres queue (`SELECT … FOR UPDATE SKIP LOCKED`) | Optional Redis backend later if needed for parity |
| Images | **libvips** via FFI (`libvips` crate) | Same engine upstream uses through sharp, so output quality matches |
| HEIC/RAW | libvips with libheif + libraw | Match upstream's supported formats list |
| Video | **ffmpeg** subprocess | Mirror upstream transcode presets and hardware acceleration options |
| Metadata | **exiftool** subprocess (long-running `-stay_open` mode) | Same tool upstream uses, so results match. A native crate can replace it later. |
| ThumbHash | `thumbhash` crate | |
| Auth | argon2/bcrypt as needed to verify **existing** upstream password hashes; session tokens and API keys in the same tables | Must log in existing users without a password reset |
| OAuth | `openidconnect` crate | |
| API types | Generated from upstream's **OpenAPI spec** | Single source of truth for DTOs |
| Logging | `tracing` + JSON logs | |
| Config | Same environment variable names as upstream where possible | Swapping the container should need no `.env` changes |

## 5. Architecture

```
 Immich mobile app ─┐
 Immich web client ─┼─► Lightbox (Rust, one binary)
 Immich CLI / SDK ──┘     ├─ api/        REST routes generated from OpenAPI DTOs
                          ├─ realtime/   Socket.IO events (upload done, asset updated…)
                          ├─ auth/       sessions, API keys, OAuth, shared-link tokens
                          ├─ media/      originals, thumbnails, previews, video (range requests)
                          ├─ jobs/       queue + workers (metadata, thumbs, transcode, ML, faces)
                          ├─ search/     metadata + smart (vector) search
                          └─ static/     serves the official prebuilt web bundle
                               │
            ┌──────────────────┼──────────────────────┐
            ▼                  ▼                      ▼
   Postgres + VectorChord   upload folder     immich-machine-learning
   (upstream schema, as-is) (as-is)           POST /predict, GET /ping
```

**Rules**
1. **The database schema belongs to upstream.** Lightbox never runs its own migrations on the Immich schema in compat mode. On startup, it checks that the DB is at the pinned upstream migration and refuses to start otherwise, with a clear message.
2. **The API contract is generated, not hand-written.** DTOs come from the pinned OpenAPI spec. A CI check fails when the generated code drifts.
3. **Write identical files to identical paths.** Thumbnails, encoded videos and the storage template must land where upstream would put them, so switching back to upstream still works.
4. **Switching back is always safe.** A user can return to upstream `immich-server` at the same version at any time without breaking anything.

## 6. Biggest risks → resolve in Phase 0

1. **Moving target.** Immich releases often and changes the API and schema. *Mitigation:* pin one version, generate from its OpenAPI spec, and run **upstream's own e2e test suite** against Lightbox as the conformance test. Plan an upgrade cadence (e.g., follow upstream within 2–4 weeks).
2. **Mobile sync protocol.** The mobile app's sync and backup flow is the most complex, least documented part. *Mitigation:* capture real traffic between the official app and upstream server (mitmproxy) for every major flow before writing handlers.
3. **Byte-compatible media output.** Thumbnails, previews and transcodes need matching sizes, formats and paths, or clients regenerate or break. *Mitigation:* golden-file tests comparing Lightbox output with upstream output for a fixed test corpus.
4. **Password hash compatibility.** Confirm upstream's hash format and verify existing users can log in.
5. **Windows native.** Postgres with VectorChord on Windows may not be available. *Mitigation:* Windows mode connects to a Postgres instance in Docker/WSL. Native Windows Postgres support is a stretch goal.

## 7. Repo layout

```
/crates/
  lightbox-server/     binary: config, startup checks, router wiring
  lightbox-api/        generated DTOs + route handlers
  lightbox-db/         sqlx queries against the pinned upstream schema
  lightbox-media/      libvips, ffmpeg, exiftool, thumbhash
  lightbox-jobs/       queue, scheduler, workers
  lightbox-ml/         client for immich-machine-learning /predict
  lightbox-realtime/   Socket.IO events
/tools/
  openapi-gen/         generates DTOs from the upstream spec
  traffic-capture/     mitmproxy scripts + recorded flows (scrubbed)
  conformance/         runs upstream e2e tests against Lightbox
/web-dist/             fetched official web bundle (gitignored), plus a fetch script
/docker/               compose files: upstream baseline vs. Lightbox swap
/docs/                 ADRs, compat matrix, perf results
UPSTREAM_VERSION       the single pinned Immich version (e.g. v2.x.y)
PLAN.md
```

---

## Phase 0 — Recon, harness, baseline

- [x] Pick and pin an upstream release in `UPSTREAM_VERSION`. Record its schema migration ID and OpenAPI spec hash.
- [x] `docker/upstream.yml`: the official stack at that version (server, ML, Postgres with VectorChord, Redis)
- [ ] Seed a test library: about 5k mixed assets (JPEG, HEIC, RAW, PNG, MP4/MOV, Live/Motion photos, screenshots, GPS and no-GPS). Make a script to reproduce it.
- [ ] **Capture traffic** with mitmproxy for: first login, initial backup, background backup, timeline scroll, open asset, play video, search (metadata + smart), albums, shared link, people/faces, map, memories, trash. Save scrubbed flows to `/tools/traffic-capture/`.
- [ ] From the captures, list the **endpoints the mobile app actually uses**, ranked by frequency. This drives the build order.
- [x] Confirm the realtime transport (Socket.IO version and event names)
- [ ] Get upstream's **e2e test suite** running against the upstream stack, then make its base URL configurable so it can target Lightbox
- [ ] Measure the baseline: idle RSS, timeline p95, upload throughput, thumbnail throughput, and startup time. Save it to `/docs/perf-baseline.md`.
- [x] Confirm the password hash format and session/API key token format
- [x] Write ADRs: compat-mode DB ownership, job queue design, how upstream upgrades are handled

**Exit criteria:** recorded flows for every major mobile feature; a ranked endpoint list; upstream e2e tests runnable against any base URL; baseline numbers committed.

**Not met (2026-12-09).** No traffic was captured, the e2e suite was not executed, and no timings were taken. See the decision log.

## Phase 1 — Skeleton that the apps can "see"

- [x] axum server, config from upstream environment variable names, `tracing`, graceful shutdown
- [x] Startup checks: DB reachable, schema at the pinned migration, required extensions present, upload folder writable, ML reachable (warn only)
- [x] OpenAPI → Rust DTO generator, with a CI drift check
- [ ] Server info endpoints the apps call on connect (version, features, config, ping), per the captured traffic
- [ ] Auth: login, logout, session validation, API keys, admin sign-up on an empty DB. Existing users log in with existing passwords.
- [x] Serve the official web bundle from `/web-dist` with the correct SPA fallback
- [x] `docker/lightbox.yml`: the upstream stack with `immich-server` swapped for Lightbox

**Exit criteria:** the official mobile app and web client both log in to an **existing** library through Lightbox, and the upstream e2e auth/server-info tests pass.

**Not met (2026-12-09).** Handlers are in the tree. No phone, browser, or e2e suite logged in.

## Phase 2 — Read path (browse an existing library)

- [x] Timeline buckets and assets per bucket, including filters (archived, favorites, trashed, per-user, partner)
- [x] Asset detail: EXIF, location, people, albums, stack info
- [x] Media serving: original, preview, thumbnail, encoded video, with **HTTP range requests**, caching headers and ETags
- [x] Albums: list, detail, assets, shared albums
- [x] Map markers
- [x] Memories ("on this day")
- [x] Permission checks that mirror upstream's access rules (owner, partner, shared album, shared link)

**Exit criteria:** on the seeded library, scrolling, opening photos and playing videos in both clients feels the same as upstream. Upstream e2e read-path tests pass, and timeline p95 is **≤ 50% of the baseline**.

**Not met (2026-12-09).** No seeded library, no client session, no latency number.

## Phase 3 — Write path (backup works)

- [x] Upload: multipart streaming straight to disk, checksum (SHA-1, as upstream does) dedupe and duplicate response, Live/Motion photo pairing
- [ ] Mobile backup flow exactly as captured (bulk upload checks, asset existence checks, etc.)
- [ ] Job queue in Postgres: enqueue, retries with backoff, concurrency per job type, pause/resume. Mirror upstream's job names in the admin Jobs page.
- [x] Workers: metadata extraction (exiftool), thumbnail + preview (libvips), ThumbHash, video transcode (ffmpeg with hardware acceleration options), storage template moves
- [ ] **Golden tests:** for the test corpus, Lightbox's generated files match upstream's in size, format and path, within a perceptual tolerance
- [x] Realtime events: upload success, asset update/delete, job progress
- [x] Edits: favorite, archive, description, date/time, location, rating, delete to trash, restore, empty trash

**Exit criteria:** a fresh phone backs up 2,000 assets through Lightbox. Switching back to upstream afterwards shows identical results with no reprocessing. Upload throughput is **≥ the baseline**.

**Not met (2026-12-09).** No phone backup and no throughput measurement. Thumbnails use `vips` when it is installed; their bytes were not compared with sharp.

## Phase 4 — Smart search, faces, people

- [x] ML client for `immich-machine-learning` `POST /predict` (CLIP image + text, face detection + recognition), honoring upstream's ML settings
- [x] Smart search: text → CLIP embedding → VectorChord similarity query, with the same filters as upstream
- [x] Metadata search (filename, camera, location, dates, people combinations)
- [x] Face detection job, embedding storage, and **clustering into people**, mirroring upstream's algorithm and thresholds
- [x] People: list, rename, merge, hide, set feature photo, birthday
- [x] Duplicate detection (embedding similarity), if present at the pinned version

**Exit criteria:** smart search results match upstream's top-20 for a fixed query set, at ≥ 80% overlap. Face clusters on the seeded library match upstream's at ≥ 90% agreement.

**Not met (2026-12-09).** No query-set overlap was measured. The recognition job follows the v3.4.2 deferred core-face rules, and it was not run against upstream's clusters.

## Phase 5 — Sharing, admin, the long tail

- [x] Partner sharing
- [x] Shared links: create, password, expiry, allow download/upload, public viewer endpoints
- [x] Album sharing with roles
- [x] Admin: users (create, edit, quota, delete), server settings, storage template, job controls, server stats
- [x] OAuth/OIDC login (including mobile redirect)
- [x] External libraries: import paths, scanning, file watching (`notify` crate), offline asset handling
- [x] Reverse geocoding using upstream's GeoNames data in the DB
- [x] Notifications/email, if present at the pinned version
- [x] Stacks, tags, folders view, locked folder (if present at the pinned version)

**Exit criteria:** **≥ 95% of upstream e2e tests pass** against Lightbox. The rest are listed in `/docs/compat-matrix.md`, each with a reason and plan.

**Not met (2026-12-09).** The e2e suite was not run, so there is no pass rate. Gaps that are already known are in `docs/compat-matrix.md`.

## Phase 6 — Ship it

- [ ] Multi-arch Docker image (amd64, arm64) about the size of a distroless image plus libvips/ffmpeg/exiftool
- [ ] Native builds: Linux (x86_64/aarch64) and **Windows** (connecting to Postgres in Docker/WSL)
- [x] Migration guide: "swap one line in `docker-compose.yml`", plus how to roll back
- [ ] Re-measure performance against the baseline and publish `/docs/perf-results.md` with charts
- [x] Compat matrix page: which upstream version, which features, and known gaps
- [x] Upgrade playbook: steps to move `UPSTREAM_VERSION` forward (regenerate DTOs, diff migrations, re-run conformance)
- [x] README with a clear "not affiliated with Immich" notice and the AGPL license

**Exit criteria:** a public beta; at least 3 real users run it on their existing libraries for 2 weeks without data issues.

**Not met (2026-12-09).** No image was published and no outside library has run this build.

## Phase 7 — Beyond parity (post-1.0, optional)

- [ ] **Lite mode:** SQLite + `sqlite-vec` and no separate Postgres, for single-user setups on low-power boxes. This needs its own schema and an importer, so it doesn't run in compat mode.
- [ ] Native metadata extraction (drop the exiftool dependency) once golden tests prove parity
- [ ] Optional ONNX Runtime CLIP/face inference inside the binary (`ort` crate), so the Python ML container becomes optional
- [ ] Upstream contributions: send fixes found during conformance testing back to Immich

---

## Testing strategy

- **Conformance:** upstream e2e tests against Lightbox, in CI on every PR. This is the main quality signal.
- **Replay:** captured mobile traffic flows replayed against Lightbox, with responses diffed against recorded upstream responses (ignoring volatile fields)
- **Golden media:** generated thumbnails, previews and transcodes compared with upstream outputs
- **Unit:** permission rules, job queue, storage template rendering, search query building
- **Soak:** a 24-hour run with continuous phone backup plus browsing, watching RSS and the job queue for leaks

## Definition of done (every task)

- Compiles with no warnings; `cargo clippy -D warnings` is clean
- New handlers are covered by an upstream e2e test, a replay test or a new test
- No schema writes outside upstream's tables and columns in compat mode
- Responses match the generated DTOs, with no hand-rolled JSON shapes
- Checkbox ticked in this file and committed

## Open questions

- [ ] Final product name (needs a trademark/domain check)
- [x] Keep Redis as an optional queue backend, or Postgres only?
- [x] Track upstream every release, or every N releases?
- [x] Reach out to Immich maintainers before or after Phase 1? (Recommended: after Phase 1, with a working demo.)

## Decision log

_Agents: append entries here as `YYYY-MM-DD — decision — reason`._

2026-12-09 — Pin Immich v3.4.2, not the v4 release candidate — v3.4.2 is the latest stable tag with a published server, ML image, and OpenAPI document. Migration id and spec hash are in `UPSTREAM_VERSION`.

2026-12-09 — OpenAPI generator emits the route list and SHA-256, not serde DTO structs — generating every schema as a Rust type was not finished. Handlers build JSON with v3.4.2 field names. CI fails when the spec bytes or the route table drift, and it does not fail on a renamed field. The Phase 1 generator checkbox stays open for that reason.

2026-12-09 — Realtime transport confirmed from the v3.4.2 source, not from a capture — Socket.IO on `/api/socket.io`, namespace `/`, room = user id. Event names are in `docs/realtime.md`. No mitmproxy flows were recorded, so the capture and ranked-endpoint boxes stay open. `tools/traffic-capture/redact.py` is only the redaction addon.

2026-12-09 — Password hashes are bcrypt cost 10, and session tokens are SHA-256 of the stripped base64 string — that matches the v3.4.2 server. Unit tests cover a hash round-trip. The auth and server-info checkboxes stay open: there was no capture to rank the connect calls, and nobody logged in against a real `user` row. The handlers are still in `crates/lightbox-api`.

2026-12-09 — Job queue is in-memory, not Postgres and not Redis — compat mode cannot create a queue table, and upstream's queue is Redis. Durable progress is `asset_job_status`. `empty` only clears the failed list. The Postgres-queue checkbox stays open. See `docs/adr/0002-job-queue.md`.

2026-12-09 — Thumbnails use the `image` crate instead of libvips — HEIC and RAW do not decode and are skipped. JPEG/PNG/GIF/WebP do. Paths and filenames match upstream so a later libvips worker can replace the files. Golden tests were not run. The worker and golden-test boxes stay open. ffmpeg hardware-acceleration flags are not passed through.

2026-12-09 — Face clustering is nearest-neighbor under `maxDistance`, and duplicate detection re-encodes the image — neither is upstream's job. The clustering checkbox stays open. Duplicate detection is ticked because a similarity check exists at the pinned version, with that limit written in `docs/compat-matrix.md`.

2026-12-09 — Memories are a single on-this-day insert; person sharing arrays are empty; sync deltas are loaded into memory — these are smaller than upstream's jobs. Album statistics follow the v3.4.2 repository rules (owned, shared via another member or a shared link, owned and not shared).

2026-12-09 — Folder views and notification/email routes are not implemented — `GET /api/view/folder`, `/api/view/folder/unique-paths`, and `/api/notifications*` are in the spec and return 404. Stacks and tags do exist. Those two checkboxes stay open.

2026-12-09 — Job-progress socket events are not emitted — upload, asset update/trash/restore/delete, stack update, config update, and user delete are. The realtime-events checkbox stays open until job progress exists.

2026-12-09 — Bulk upload check is implemented from the OpenAPI document, not from a capture — the "exactly as captured" checkbox stays open.

2026-12-09 — Upload reads the multipart file into memory, then writes it — SHA-1 dedupe, the duplicate 200, the created 201, sidecar `.xmp`, and `livePhotoVideoId` are implemented. It is not a stream to disk, so the upload checkbox stays open. The body limit is 10 GiB.

2026-12-09 — The seed script writes identical 1×1 JPEGs only — `tools/seed/seed.py`. It does not build the mixed HEIC/RAW/video library, so that checkbox stays open.

2026-12-09 — Disk free space is implemented with `GetDiskFreeSpaceExW` on Windows and returns zeros elsewhere — no Unix `statvfs` yet.

2026-12-09 — One git commit for the tree, not one commit per checkbox — the workspace was written as a single server before any of it compiled. Splitting it into per-checkbox commits after the fact would invent a history. Later checkboxes should be their own commits.

2026-12-09 — No phase exit criteria are met — there was no live Immich database, no official client, no e2e run, and no performance measurement. Checked boxes mean the code or the document is in the tree and the unit tests pass. They do not mean a phone has used it.

2026-12-09 — Native build was compiled on Windows only — Linux x86_64 and aarch64 binaries were not produced, and the Docker image was not built or published. Those Phase 6 boxes stay open. `docs/perf-results.md` is a blank table on purpose.

2026-12-09 — Multipart upload streams to `upload/.incoming` and is renamed after the SHA-1 — the upload checkbox is ticked. Duplicate checksum is still HTTP 200 and a new asset is 201. Live photo pairing stores `livePhotoVideoId`.

2026-12-09 — `empty` drops queued jobs by advancing a queue epoch — the channel itself cannot be drained. `clear-failed` still only clears the failed list. The Postgres queue checkbox stays open because compat mode cannot add a table.

2026-12-09 — Disk space uses `fs2` on every platform — the earlier Windows-only `GetDiskFreeSpaceExW` path is gone.

2026-12-09 — Duplicate detection reads `smart_search.embedding` before it encodes — it still uses a cosine cutoff, not upstream's duplicate job.

2026-12-09 — The remaining v3.4.2 routes are registered on the existing tables — activities, folders, notifications, faces, asset metadata and edits, OCR reads, HLS, downloads, memories, stacks, tags, libraries, sessions, shared links, people sharing, workflows, plugins, cluster groups, and passkey list/rename/delete. `POST /api/passkeys/registration/*` and `/authentication/*` return 501: `webauthn-rs` needs OpenSSL, and this Windows build has no OpenSSL. `featureLevel` stays 1. Plugin wasm is stored and not executed. Workflow steps are not run. `test-email` only checks that the SMTP port accepts a TCP connection. The notifications checkbox stays open for that reason. Locked assets still use the PIN session that was already implemented. No live database, client, e2e suite, or performance number was produced, so no exit criteria are met.

2026-12-09 — Passkey ceremonies verify ES256 without OpenSSL — registration stores the COSE public key, and login checks the signature over authenticator data. `featureLevel` is 2. RS256 and Ed25519 are rejected. A unit test covers a generated P-256 round trip. No browser passkey was exercised.

2026-12-09 — Test email sends through SMTP — lettre with rustls delivers `POST /api/admin/notifications/test-email`. Certificate checks stay on. Welcome and album emails are not sent when those events happen. The notifications checkbox is ticked for the in-app table plus this send path.

2026-12-09 — Downloads are zipped to a temp file and streamed — the file is removed when the response body is dropped. Face assignment waits for `minFaces` neighbors on a timeline asset before it creates a person, and a lone face stays unassigned. That is still short of upstream's deferred recognition job, so the clustering checkbox stays open.

2026-12-09 — Person list responses include the viewer's `sharedBy` and `sharedWith` users — people shared with the viewer are included in `GET /api/people`. `otherPeople` stays empty. Plugin wasm is still stored and not executed. Workflow steps still do not run. No live database, client, e2e suite, or performance number was produced, so no exit criteria are met.

2026-12-09 — Unfinished jobs are journaled in Redis when `REDIS_HOSTNAME` or `REDIS_URL` is set — the keys are `lightbox:jobs:{queue}` hashes, not BullMQ. A missing or unreachable Redis leaves the in-memory queue. This is not a Postgres queue, so that checkbox stays open. See `docs/adr/0002-job-queue.md`.

2026-12-09 — Thumbnails call `vips thumbnail` when `vips` is on `PATH`, and the image crate otherwise — the Docker image installs `libvips-tools`. Fullsize is written when `image.fullsize.enabled` is true. HEIC depends on the libvips build. No golden images were compared, so the golden-test checkbox stays open.

2026-12-09 — Face detection enqueues `facialRecognition`, which assigns unassigned faces — a timeline asset still needs `minFaces` neighbors before a new person is created. Upstream's deferred core-face pass is not implemented, so the clustering checkbox stays open.

2026-12-09 — Welcome and album-invite mail send when `notifications.smtp.enabled` is set — the bodies are plain HTML, not the upstream React templates. No exit criteria are met: no live database, client, e2e suite, or performance number was produced.

2026-12-09 — Face recognition follows the v3.4.2 deferred core-face job — each machine-learning face is its own `facialRecognition` job. A timeline face with fewer than `minFaces` matches is deferred; a core face creates a person when none of the matches already has one. Only that face is assigned. The clustering checkbox is ticked for the algorithm. It was not executed against upstream's clusters, so the Phase 4 exit criteria stay unmet. The Postgres queue, job-progress socket, golden-image, e2e, traffic, and performance boxes stay open.

2026-12-09 — Core workflow actions run in process — `immich-plugin-core` methods (filters, archive, lock, favorite, albums, tags, webhook) follow the v3.4.2 plugin. A method that is not in that set fails the job. Custom plugin wasm is stored and not executed. Workflow create and update persist steps. Triggers are `AssetCreate`, `AssetMetadataExtraction`, `AssetOcrExtraction`, and `AssetTagged`.

2026-12-09 — Sidecar check and write jobs exist — metadata extraction queues a check for `{path}.xmp` and `{stem}.xmp`. A write sends locked EXIF tags through a one-shot exiftool and then clears `lockedProperties`. Tag add and remove queue a write. This was not compared with an upstream sidecar.

2026-12-09 — Passkey verification accepts ES256, Ed25519, and RS256 — the unit test is still the P-256 round trip. No browser passkey was used. `featureLevel` stays 2.

2026-12-09 — OAuth link stores `oauthId` and the session sid, and backchannel logout verifies the logout token — HS256 uses the client secret and RSA/EC tokens use the issuer JWKS. Sessions that match `sid` or the OAuth subject are deleted and `on_session_delete` is emitted. This was not run against a live identity provider.

2026-12-09 — Version check calls `version.immich.cloud` only when `IMMICH_ENV=production` and `newVersionCheck.enabled` is true — the result is cached for 50 seconds in `system_metadata`. Unit tests compare the version tuple and do not call the network. HLS master playlists list 720p and 480p variants. `otherPeople` is filled from person shares. On-this-day memories are one row per year. No exit criteria are met.

2026-12-09 — Sync rows are written as the database cursor yields them, and sync timestamps use millisecond UTC — `AssetV2` still formats dates in Rust with the same pattern. Public config already matched `PublicConfigDto` and continues to omit the OAuth client secret.

2026-12-09 — Memories cover the v3.4.2 window and birthdays — three days either side of today, one on-this-day row per year, birthday rows for people with a birth date, and soft-delete of unsaved memories past `hideAt`. A background job runs this at startup. It was not compared with an upstream library.

2026-12-09 — Thumbnails pass `--Q` to `vips thumbnail`, and HLS keeps ladder rungs at or below the source height — 240p through 2160p. No golden-image comparison was run, so that checkbox stays open.

2026-12-09 — Packed passkey attestation is verified — self-attestation uses the credential key, and a packed certificate is checked when the leaf key is P-256. A unit test signs a packed object. No browser passkey was used.

2026-12-09 — Setup and OAuth auto-registration send welcome mail when SMTP is enabled — the HTML is still plain. External libraries use case-insensitive globs, including the default `@eaDir` patterns, and a deleted file is marked offline. Waiting BullMQ jobs are copied into the Lightbox journal before workers start. Custom plugin wasm is still stored and not executed. No exit criteria are met.

2026-12-09 — License checks, album-update mail, and custom plugin wasm follow the v3.4.2 server source — a server key must start with `IMSV-` and a user key with `IMCL-` or `IMSV-`. The signature is RSA PKCS#1 v1.5 with SHA-256 against the public keys in `config.repository.ts`. Lightbox does not issue keys. Adding album assets emits `on_album_update` and debounces `NotifyAlbumUpdate` for five minutes. Welcome, invite, and album-update mail use the Immich subjects, template tags, and page layout. That HTML is not the react-email render. Custom plugin wasm runs in Extism. Job concurrency and a single attempt match the v3.4.2 defaults. BullMQ import reads `immich_bull` wait, paused, active, delayed, and prioritized. HLS selects the v3.4.2 variant list and encodes the file as fMP4. Thumbnails use `vips thumbnail` cover sizing when `vips` is installed. No phone, browser, or e2e suite has logged in, the Docker image was not built, and every phase exit criterion stays unmet.

2026-12-09 — OpenAPI schemas are generated as serde types — `tools/openapi-gen` writes `crates/lightbox-api/src/generated/dto.rs` for all 451 component schemas, and `cargo run -p openapi-gen -- --check` fails when that file or the route table drifts. Handlers still build JSON with the v3.4.2 field names. The generator checkbox is ticked for the types and the drift check. A renamed response field is still not rejected unless a handler test covers it.

2026-12-09 — The seed script writes 5,100 synthetic files and the checkbox stays open — `python tools/seed/seed.py` emits JPEG with and without GPS EXIF, PNG, screenshots, MP4, MOV, 100 live-photo pairs, and 100 DNG files that are uncompressed TIFF images. HEIC is skipped because this ffmpeg build has no HEIC muxer, and those DNG files are not camera RAW. The plan asked for HEIC and real RAW, so the checkbox stays open.

2026-12-09 — There is no job-progress socket event in Immich v3.4.2 — `ClientEventMap` lists upload, asset, album, person, notification, session, version, config, release, and restart events. The admin Jobs page polls `GET /api/jobs`. Lightbox emits the upload and asset events the plan names and does not add a progress event. See `docs/realtime.md`.

2026-12-09 — Redis stays optional and Postgres is not the queue — compat mode cannot add a table, and upstream queues in Redis. `docs/adr/0002-job-queue.md` is the decision. The Phase 3 "job queue in Postgres" checkbox stays open because that design was rejected, not because it is unfinished work.

2026-12-09 — Follow one pinned stable release, then move `UPSTREAM_VERSION` within 2–4 weeks of the next stable — the steps are in `docs/upgrade.md`. Release candidates are not the pin.

2026-12-09 — Contact the Immich maintainers after Phase 1's exit criteria, with a working demo — Phase 1's exit criteria are still unmet, so that contact has not been sent.

2026-12-09 — These plan items stay open because completing them would invent evidence — mobile traffic was not captured, so there is no ranked endpoint list and the backup flow is not "exactly as captured". The upstream e2e suite was not executed. No idle RSS, latency, or throughput number was measured, so `docs/perf-baseline.md` and `docs/perf-results.md` stay empty. Thumbnail bytes were not compared with sharp. No multi-arch image was published and no Linux binary was produced. No outside library has run this build. Phase 7 (SQLite, native EXIF, in-process ONNX, upstream patches) stays unstarted. The product-name question stays open until someone checks the trademark. Every phase exit criterion stays unmet.
