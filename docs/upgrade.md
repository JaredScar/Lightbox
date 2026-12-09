# Moving `UPSTREAM_VERSION` forward

Do this on purpose. The binary understands one Immich release.

1. Read the upstream changelog between the current pin and the target tag. Note API, schema, and job-name changes.
2. Check out that tag of immich-app/immich and copy `open-api/immich-openapi-specs.json` over this repo's copy.
3. Diff `server/src/schema/migrations`. The new pin's latest `kysely_migrations` name (filename without `.ts`) replaces `migration=` in `UPSTREAM_VERSION`.
4. Record `version=`, `git=`, the new OpenAPI SHA-256, and the image tags in `UPSTREAM_VERSION`.
5. Run `cargo run -p openapi-gen` and commit `crates/lightbox-api/src/generated/routes.rs`.
6. Update handlers whose JSON fields changed. CI only checks the route list and the spec hash. Field renames are a manual diff of the spec.
7. Adjust `crates/lightbox-db` if columns or enums changed. Still do not add a migration.
8. Point `docs/compat-matrix.md`, the Dockerfile `COPY --from` web image, and `web-dist/fetch.sh` at the new tag.
9. Run `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
10. Run upstream's e2e suite with `PLAYWRIGHT_BASE_URL` aimed at Lightbox (`tools/conformance/README.md`). That suite has not been run in this workspace.

Refuse startup until the database has been migrated by the official server to the new pin. Lightbox will not migrate it.
