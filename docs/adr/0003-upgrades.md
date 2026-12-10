# ADR 0003 — One pinned Immich version at a time

## Status

Accepted, 2026-12-09. Current pin: v3.4.2 (`b6b4b80df113656bfa4872cab31c7319e89438a9`).

## Decision

Lightbox reports server version 3.4.2 so official clients enable the matching feature set. `featureLevel` is **2**, which is the passkey level in v3.4.2. `/.well-known/webauthn` returns 404 until passkeys are enabled and `passkey.domain` is set.

The OpenAPI document is stored at `open-api/immich-openapi-specs.json`. Its SHA-256 is `5f107d6fb464351992d18eff2540ce6ef21e150ed6510ca0bf2a4d7646b79a77` (1,009,532 bytes). `tools/openapi-gen` writes `crates/lightbox-api/src/generated/routes.rs` with that hash, the route count, and every HTTP method/path. CI runs `cargo run -p openapi-gen -- --check`.

The generator does **not** emit serde DTO structs. Handlers build JSON with the v3.4.2 field names. A spec change that only renames a field will not fail CI until a handler is updated. The route list and the hash will fail CI if the file drifts.

An upgrade is a deliberate edit of `UPSTREAM_VERSION`, a new spec, a migration diff, and a regeneration. There is no multi-version runtime.

## Consequences

Clients newer or older than v3.4.2 are unsupported. The version-check endpoint does not call GitHub; it returns `isAvailable: false`. License activation is refused: Lightbox does not accept Immich license keys.
