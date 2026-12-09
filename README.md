# Lightbox

Lightbox is an [AGPL-3.0](LICENSE) server that speaks the **Immich v3.4.2** HTTP API. It is a single Rust binary meant to stand in for `immich-server` while you keep the official mobile apps, the official web client, Postgres, the upload folder, and the official machine-learning container.

**Lightbox is not affiliated with, endorsed by, or maintained by the Immich project.** "Immich" is their name. This project uses it only to say which API version it targets.

## What you need

- Postgres from Immich v3.4.2, with VectorChord or pgvector. The image pin is in `UPSTREAM_VERSION`. Lightbox will not start if `kysely_migrations` is not at `1792568637987-AddAssetOwnerIdUpdateIdIndex`.
- `IMMICH_MEDIA_LOCATION` set to an absolute path. On Windows that is a drive path (`C:\immich\library`). `/data` is only absolute inside the container.
- ffmpeg and exiftool on `PATH` for video and metadata. The Docker image installs both.
- Optional: `immich-machine-learning:v3.4.2`. If it is down, startup continues and smart search waits.
- Optional: the web bundle. `web-dist/fetch.sh` copies `/build/www` out of the official server image. The Docker image does that itself.

Redis is not used.

## Run the binary

```sh
cargo build --release -p lightbox-server
```

Set `DB_HOSTNAME`, `DB_PASSWORD`, `DB_USERNAME`, `DB_DATABASE_NAME`, and `IMMICH_MEDIA_LOCATION`. See `.env.example`. Then run `target/release/lightbox-server` (on Windows, `lightbox-server.exe`).

`IMMICH_LOG_LEVEL` accepts upstream's `verbose` and `log` (mapped to `debug` and `info`). `RUST_LOG` overrides it. `IMMICH_LOG_FORMAT=json` switches tracing to JSON.

The process listens on `IMMICH_HOST`:`IMMICH_PORT` (default `0.0.0.0:2283`) and answers `GET /api/server/ping`.

## Docker

`docker/upstream.yml` is the official v3.4.2 stack. `docker/lightbox.yml` is that stack with `immich-server` built from this repo. See `docs/migration.md` for the swap and the rollback.

The Dockerfile has not been built in CI, and it has not been published as a multi-arch image.

## Develop

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p openapi-gen -- --check
```

Tests do not need a database. They do not prove that a phone or the web UI can log in.

Known gaps, including HEIC/RAW, the in-memory job queue, and routes that return 404, are listed in `docs/compat-matrix.md`.

## License

GNU Affero General Public License v3.0 only. See `LICENSE` and `NOTICE`.
