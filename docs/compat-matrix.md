# Compatibility matrix

Pinned upstream: **Immich v3.4.2** (server package 3.4.2, git `b6b4b80df113656bfa4872cab31c7319e89438a9`).

`GET /api/server/version` returns major 3, minor 4, patch 2, `featureLevel` 1. `GET /api/server/about` identifies this server as Lightbox and `licensed: false`.

Nothing below was verified with an official mobile app, the web client, or the upstream e2e suite. The handlers exist and the workspace passes `cargo test` and `cargo clippy -D warnings`.

| Area | State | Gap |
|---|---|---|
| Server info, public config, features, ping | Implemented | Public config is a partial and does not include the OAuth client secret. Version check does not phone home (`isAvailable: false`). |
| License | Refused | `GET` is 404 when no key is stored. `PUT` is always 400. Lightbox does not activate Immich license keys. |
| Auth, sessions, API keys, PIN, admin sign-up | Implemented | Password format is unit-tested. No live login against an existing Immich user was run. |
| Passkeys | Absent | `featureLevel` stays 1. `/.well-known/webauthn` is 404. |
| Web UI | Serves a prebuilt bundle | `web-dist/fetch.sh` or the Docker image's `/build/www`. The bundle is not vendored in git. |
| Timeline, asset detail, albums, map, memories | Implemented | Album statistics count owned albums, shared albums (other members or a shared link), and owned albums that are not shared. Memory generation inserts one "on this day" row; it is not upstream's memory job. |
| Sync stream | Implemented for the main v1/v2 types | `POST /api/sync/stream` is `application/jsonlines+json`. The delta is loaded into memory. JSON from `json_build_object` may not be strict ISO-8601 milliseconds; `AssetV2` is built in Rust. Deprecated sync types are ignored, then `SyncCompleteV1` is sent. |
| Upload and checksum | SHA-1, matching paths | Duplicate checksum returns 200 with the existing asset. Created assets return 201. |
| Thumbnails and previews | `image` crate, not libvips | JPEG, PNG, GIF, and WebP decode. HEIC and RAW do not. Output bytes will not match sharp. No golden-image test was run. |
| Video | ffmpeg subprocess | Missing ffmpeg fails the job after retries. Hardware acceleration flags are not wired. |
| Metadata | exiftool `-stay_open`, one-shot fallback | A failed exiftool read still stores the file size and marks metadata extracted, so the sweep does not loop. |
| Jobs | In-memory | See `docs/adr/0002-job-queue.md`. `empty` does not drop queued work. OCR, workflow, integrity, sidecar, and notification queues accept jobs and have no full worker. |
| Machine learning | HTTP client | `POST {IMMICH_MACHINE_LEARNING_URL}/predict` and `GET /ping`. Ping failure is a warning. |
| Smart search and duplicates | Vector distance | Duplicates re-encode the image and compare cosine distance to 0.01. They do not read a stored embedding first. |
| Faces and people | Nearest face under `maxDistance` (default 0.5) | Not upstream's clustering. Person responses send empty `otherPeople`, `sharedBy`, and `sharedWith`. |
| Partners, shared links, album roles, stacks, tags | Implemented | |
| OAuth | Authorization code + PKCE, userinfo via the bearer token | Discovery is `{issuer}/.well-known/openid-configuration`. Mobile redirect is `app.immich:///oauth-callback`. Linking an already-signed-in user returns 400; sign in with OAuth instead. Backchannel logout is 204 and does nothing. |
| External libraries | Scan plus `notify` watch | Exclusions are substring filters after stripping `*`, `/`, and `\`. The watcher is best-effort. |
| Reverse geocode | `earthdistance` within 25 km | The country field may be a code, depending on the imported places row. |
| Folders | Not implemented | `GET /api/view/folder` and `/api/view/folder/unique-paths` are in the spec and have no handler (404). |
| Notifications and email | Not implemented | `/api/notifications` and the admin template/test-email routes are in the spec and have no handler. `features.email` reflects `notifications.smtp.enabled` only. |
| Disk statistics | Windows only | `GetDiskFreeSpaceExW` on Windows. Other platforms report zeros. |
| Storage template | Token move when enabled | Tokens: `y`, `MM`, `dd`, `HH`, `mm`, `ss`, `filename`, `ext`, `assetId`. `.` and `..` are stripped. External library assets are not moved. |

`GET /api/server/media-types` returns extension keys (`.jpg`), not MIME types, matching v3.4.2.
