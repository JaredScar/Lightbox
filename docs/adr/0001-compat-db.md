# ADR 0001 — The Immich schema stays upstream's

## Status

Accepted, 2026-12-09. Pinned to Immich v3.4.2, migration `1792568637987-AddAssetOwnerIdUpdateIdIndex`.

## Decision

Lightbox does not ship SQL migrations. On startup it reads `kysely_migrations` and refuses to serve if the latest migration name is not the pin. It also requires `uuid-ossp`, `unaccent`, `cube`, `earthdistance`, `pg_trgm`, and either `vector` or `vchord`.

Queries use the existing tables and columns only. Startup does not insert into `version_history`. Enum values are cast in SQL (`$1::asset_visibility_enum` and the same pattern for other enums).

`sqlx` is used at runtime (`query` / `QueryBuilder`), not `query!`. Compile-time query checking needs a live database of this schema, and this workspace does not have one.

## Consequences

A database created or migrated by Immich v3.4.2 can be pointed at Lightbox and later pointed back at `immich-server:v3.4.2`. Any other schema version is a startup error, not a best-effort boot.

Switching versions means changing `UPSTREAM_VERSION`, regenerating the route table, and diffing upstream migrations. See `docs/upgrade.md`.
