# Lightbox server image. Not distroless: ffmpeg and exiftool are subprocesses.
# libvips is intentionally absent. Thumbnails are produced by the Rust `image` crate.
# Multi-arch buildx was not run for this tree.

FROM rust:1.91-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lightbox-server

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg libimage-exiftool-perl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/lightbox-server /usr/local/bin/lightbox-server
COPY --from=ghcr.io/immich-app/immich-server:v3.4.2 /build/www /build/www
ENV IMMICH_PORT=2283 \
    IMMICH_MEDIA_LOCATION=/data \
    LIGHTBOX_WEB_ROOT=/build/www
EXPOSE 2283
HEALTHCHECK CMD curl -fsS http://127.0.0.1:2283/api/server/ping || exit 1
USER nobody
CMD ["lightbox-server"]
