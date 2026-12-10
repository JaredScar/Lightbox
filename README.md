# Lightbox

Lightbox is an [AGPL-3.0-only](LICENSE) server that speaks the **Immich v3.4.2** HTTP API. It is a single Rust process meant to stand in for `immich-server` while the official mobile apps, the official web client, Postgres, the upload folder, and the official machine-learning container stay where they are.

**Lightbox is not affiliated with, endorsed by, or maintained by the Immich project.** "Immich" is their name. This project uses it only to name the API version it targets. The OpenAPI document under `open-api/` and the web bundle copied from the official server image are Immich's. See [NOTICE](NOTICE).

The pin is in [`UPSTREAM_VERSION`](UPSTREAM_VERSION):

| | |
|---|---|
| Release | Immich v3.4.2 |
| Git | `b6b4b80df113656bfa4872cab31c7319e89438a9` |
| Migration | `1792568637987-AddAssetOwnerIdUpdateIdIndex` |
| OpenAPI SHA-256 | `b5e0f4cfb68471edd5d57e2fc481cac1f4fb9e1e67124574f9c8f4e0e13d1be4` |
| Routes | 287 method/path pairs, without the `/api` prefix |

`GET /api/server/version` reports major 3, minor 4, patch 2, `featureLevel` 2. `GET /api/server/about` identifies this process as Lightbox. `licensed` is true when a verified server license is stored.

## What this is for

Use Lightbox when you want the Immich v3.4.2 API from a Rust binary and you already have, or are willing to run:

- Postgres with the Immich v3.4.2 schema, including VectorChord or pgvector
- the upload folder (`upload`, `thumbs`, `encoded-video`, `library`, `profile`, `backups`)
- `ghcr.io/immich-app/immich-machine-learning:v3.4.2` with `MACHINE_LEARNING_MODEL_REVISION=v2`
- the official web bundle, if you want the web UI

Lightbox does not create tables and does not write `version_history`. It refuses to start when `kysely_migrations` is not at the pin above. Pointing it at a newer or older Immich database is not supported. Roll back by starting `ghcr.io/immich-app/immich-server:v3.4.2` against the same database and folder. See [docs/migration.md](docs/migration.md).

## What you need

- Rust 1.97 or newer. The locked Wasmtime build requires it. CI, releases, and the Docker image use 1.100.1.
- Postgres from the Immich v3.4.2 image pin in `UPSTREAM_VERSION`.
- `IMMICH_MEDIA_LOCATION` set to an absolute path. On Windows that is a drive path (`C:\immich\library`). `/data` is absolute only inside the container.
- `ffmpeg` and `exiftool` on `PATH` for video and metadata. The Docker image installs both.
- Optional: `vips` on `PATH` for thumbnails, including HEIC when that build can read it. Without `vips`, JPEG, PNG, GIF, and WebP still render through the `image` crate. The Docker image installs `libvips-tools`.
- Optional: the machine-learning container. If it is down, startup continues and smart search waits.
- Optional: the web bundle. `web-dist/fetch.sh` copies `/build/www` out of the official server image. The Docker image does that itself. The bundle is not stored in git.
- Optional: Redis (Valkey). Set `REDIS_HOSTNAME` or `REDIS_URL` and unfinished jobs survive a restart. Leave it unset and the queue stays in memory.

## Run the binary

```sh
cargo build --release -p lightbox-server
```

Copy `.env.example` to `.env` and set `DB_HOSTNAME`, `DB_USERNAME`, `DB_PASSWORD`, `DB_DATABASE_NAME`, and `IMMICH_MEDIA_LOCATION`. Then run `target/release/lightbox-server` (on Windows, `lightbox-server.exe`).

The process listens on `IMMICH_HOST`:`IMMICH_PORT` (default `0.0.0.0:2283`). A live process answers `GET /api/server/ping`. It reads `.env` beside the binary, then `.env` in the current directory. Keys in the current directory replace keys from beside the binary. Process environment wins over both files.

## Install a release

[GitHub Releases](https://github.com/JaredScar/Lightbox/releases) are built by [`.github/workflows/release.yml`](.github/workflows/release.yml) when a `vMAJOR.MINOR.PATCH` tag is pushed. Rust 1.100.1 compiles `lightbox-server` on GitHub-hosted runners. The workflow does not publish a container image.

| File | What it does |
|---|---|
| `Lightbox-Setup-<version>-windows-x64.exe` | Installs `lightbox-server.exe` under `C:\Program Files\Lightbox`, creates `C:\ProgramData\Lightbox\library`, and writes `.env` beside the binary when that file is missing. Adds the install directory to the system `PATH` when that task is left checked. |
| `lightbox_<version>_amd64.deb` | Installs `/usr/bin/lightbox-server` on Debian and Ubuntu, creates a `lightbox` system user, writes `/etc/lightbox.env` when that file is missing, and installs a systemd unit. The unit is not enabled. |
| `lightbox-<version>-linux-x64.tar.gz` | The Linux binary alone, for a host that is not Debian. |

The Windows installer does not bundle Postgres, `ffmpeg`, `exiftool`, or `vips`. The `.deb` depends on `ffmpeg` and `libimage-exiftool-perl` and recommends `libvips-tools`. Edit the installed env file so `DB_HOSTNAME` and `DB_PASSWORD` point at your Postgres, then start the binary. On Linux, `systemctl enable --now lightbox` after that edit. The library path in a fresh install is `C:\ProgramData\Lightbox\library` or `/var/lib/lightbox`.

A release contains that tag's server binary. It is not a claim that an official Immich client has logged in.

`IMMICH_ENV` defaults to `production`. In production, and when `newVersionCheck.enabled` is true, the process requests `https://version.immich.cloud/version`. Set `IMMICH_ENV=development` to skip that request. Development also enables CORS. Production does not.

`IMMICH_LOG_LEVEL` accepts `verbose` and `log` (mapped to `debug` and `info`). `RUST_LOG` overrides it. `IMMICH_LOG_FORMAT=json` switches tracing to JSON.

### Environment

| Variable | Default | Role |
|---|---|---|
| `DB_URL` | built from the `DB_*` parts | Postgres connection string |
| `DB_HOSTNAME` | `database` | Postgres host when `DB_URL` is unset |
| `DB_PORT` | `5432` | Postgres port |
| `DB_USERNAME` / `DB_PASSWORD` | `postgres` | Postgres login |
| `DB_DATABASE_NAME` | `immich` | Database name |
| `IMMICH_HOST` | `0.0.0.0` | Bind address |
| `IMMICH_PORT` | `2283` | Bind port |
| `IMMICH_MEDIA_LOCATION` | required, absolute | Library root. `/data` inside the container |
| `IMMICH_MACHINE_LEARNING_URL` | `http://immich-machine-learning:3003` | ML container |
| `IMMICH_ENV` | `production` | `development` enables CORS and skips the version check |
| `IMMICH_ALLOW_SETUP` | `true` | First-admin setup route |
| `IMMICH_LOG_LEVEL` | `log` | `verbose` or `log` |
| `IMMICH_LOG_FORMAT` | console | `json` for JSON lines |
| `REDIS_HOSTNAME` or `REDIS_URL` | unset | Unfinished jobs and BullMQ import. Unset keeps the queue in memory |
| `REDIS_PORT` / `REDIS_DBINDEX` | `6379` / `0` | Used with `REDIS_HOSTNAME` |
| `LIGHTBOX_WEB_ROOT` | `/build/www` if that directory exists, else `./web-dist` | Official web bundle |
| `LIGHTBOX_JOB_SWEEP` | `true` | Queue missing metadata, thumbnails, clips, and faces at startup |

Password hashes are bcrypt cost 10. Session and API-key tokens are random 32-byte values, stored as the SHA-256 of the UTF-8 string. The cookie after a password login is the hex SHA-256 of `password_hash || key_bytes`. Cookie names match Immich: `immich_access_token`, `immich_auth_type`, `immich_is_authenticated`, `immich_shared_link_token`, `immich_maintenance_token`.

## Docker

`docker/upstream.yml` is the official v3.4.2 stack. `docker/lightbox.yml` is that stack with `immich-server` built from this repo and Redis (Valkey 9) for the job journal.

```sh
docker compose --env-file .env.example -f docker/lightbox.yml up --build
```

The image installs `ffmpeg`, `exiftool`, and `libvips-tools`, and copies `/build/www` from `ghcr.io/immich-app/immich-server:v3.4.2`. It runs as `nobody` and health-checks `GET /api/server/ping`.

The Dockerfile has not been built in CI, and no multi-arch image has been published.

## Develop

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p openapi-gen -- --check
```

CI (`.github/workflows/ci.yml`) runs those four commands on Ubuntu with Rust 1.100.1. The release workflow runs the same checks before it packages a tag. Tests do not need a database. They do not log in with the official mobile app or the web client.

`tools/openapi-gen` reads `open-api/immich-openapi-specs.json` and writes `crates/lightbox-api/src/generated/routes.rs`. `--check` fails when the spec bytes or the route table drift. Do not edit the generated file by hand.

## Compatibility

Handlers exist for all 287 v3.4.2 routes. The behavior that was matched against the v3.4.2 server source, and the places that still differ, are listed in [docs/compat-matrix.md](docs/compat-matrix.md). Short version:

- Auth, sessions, API keys, OAuth (authorization code, PKCE, linking, backchannel logout), and passkeys (ES256, Ed25519, RS256, packed attestation) are implemented. `featureLevel` 2 means the ceremonies exist. No browser passkey was used.
- Uploads stream to `upload/.incoming` while the SHA-1 is computed, then rename. A duplicate checksum is HTTP 200. A new asset is HTTP 201.
- Sync streams `application/jsonlines+json` from database cursors. Timestamps are millisecond UTC.
- Jobs use the v3.4.2 queue names and default concurrency, with one attempt. Redis stores unfinished work under Lightbox keys. On startup, waiting, paused, active, delayed, and prioritized jobs under the `immich_bull` prefix are copied into that journal.
- Custom plugin WebAssembly runs in Extism. Core plugin actions run in process. Host functions are `searchAlbums`, `createAlbum`, `addAssetsToAlbum`, `addAssetsToAlbums`, `bulkTagAssets`, and `httpRequest`.
- License `PUT` checks an RSA SHA-256 signature with the public keys published in Immich v3.4.2. Server keys use the `IMSV-` prefix. User keys use `IMCL-` or `IMSV-`. Lightbox does not issue keys.
- Memories, external-library globs, sidecar XMP, facial recognition, and album update mail follow the v3.4.2 rules described in the matrix.

These are still different from a byte-for-byte Immich server, and they are called out so a public checkout does not over-claim:

- No official client has logged in. There is no Playwright run, no traffic capture, and no timing table. `docs/perf-results.md` is empty on purpose. The exit criteria in `PLAN.md` are not met.
- HLS selects the v3.4.2 variant list and writes fMP4 with `ffmpeg`. It is one file encode, not Immich's packet session worker.
- Thumbnails use `vips thumbnail` (cover, quality, chroma, progressive) or the `image` crate. They are not sharp's linear-light pipeline, and the bytes were not compared.
- Mail uses Immich's subjects, template tags, and page layout. The HTML is not the react-email render.
- The plugin host has not been executed against a published plugin module.
- The admin job page reads Lightbox counters. It does not speak BullMQ.

## Layout

| Path | What it is |
|---|---|
| `crates/lightbox-server` | Process entrypoint |
| `crates/lightbox-api` | HTTP API, workers, mail, licenses, plugins |
| `crates/lightbox-db` | SQL against the existing Immich schema |
| `crates/lightbox-media` | Thumbnails, ffmpeg, exiftool |
| `crates/lightbox-jobs` | In-process queue and the Redis journal |
| `crates/lightbox-ml` | Client for the official ML container |
| `crates/lightbox-realtime` | Socket.IO on `/api/socket.io` |
| `tools/openapi-gen` | Route table generator |
| `docs/` | Compatibility, auth, realtime, migration, ADRs |
| `docker/` | Official stack and the Lightbox stack |

## License

GNU Affero General Public License v3.0 only. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
