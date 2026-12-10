# Swap the server, and how to roll back

Lightbox is a replacement for the `immich-server` container at Immich **v3.4.2** only. The database, upload folder, and machine-learning container stay.

## Swap

1. Stop the stack. Do not upgrade Immich past v3.4.2 first. Lightbox refuses to start on any other migration.
2. Keep `UPLOAD_LOCATION`, `DB_DATA_LOCATION`, and `DB_PASSWORD`.
3. In `docker-compose.yml`, replace the `immich-server` image with a build of this repo, or use `docker/lightbox.yml`.
4. Leave `immich-machine-learning` on `ghcr.io/immich-app/immich-machine-learning:v3.4.2` with `MACHINE_LEARNING_MODEL_REVISION=v2`.
5. Start the stack. The healthy check is `GET /api/server/ping`.

`IMMICH_MEDIA_LOCATION` must be an absolute path. In the container that is `/data`. On Windows, a path such as `C:\immich\library` is absolute; `/data` is not, and startup fails.

The official web UI is served from `LIGHTBOX_WEB_ROOT`, or from `/build/www` inside the image. For a native binary, run `web-dist/fetch.sh` and leave the files in `web-dist/`.

## Roll back

1. Stop Lightbox.
2. Point `immich-server` back at `ghcr.io/immich-app/immich-server:v3.4.2`.
3. Start the official stack against the same database and upload folder.

Lightbox does not write `version_history` and does not add tables. Files follow the upstream layout (`upload`, `thumbs`, `encoded-video`, `library`, `profile`, `backups`). Thumbnail names are `{id}_thumbnail.webp`, `{id}_preview.jpeg`, and `{id}_fullsize.jpeg`.

What rollback does not undo:

- Jobs that Lightbox finished are recorded on `asset_job_status` the same way upstream records them.
- Thumbnails come from `vips thumbnail` when `vips` is installed, and from the `image` crate otherwise. They were not compared byte for byte with sharp. HEIC and RAW need a `vips` build that can read them.
- Face rows follow the v3.4.2 deferred core-face job. They were not compared with an upstream library's clusters. People created by Lightbox stay in the database after rollback.
