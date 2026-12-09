# Auth formats (Immich v3.4.2)

Confirmed from the v3.4.2 server source and covered by `lightbox_db::crypto` unit tests. Not confirmed by logging into a live database.

| Item | Format |
|---|---|
| Password | bcrypt, cost 10. Missing accounts are checked against a fixed dummy hash so the timing is similar. |
| Session and API key | 32 random bytes, standard base64, then every non-word character removed. The SHA-256 of that UTF-8 string is stored as `bytea`. Lookup is by hash. |
| Shared-link key | Raw bytes in `bytea`. The API returns base64url. A 100-character hex key is decoded as hex; otherwise base64url, then standard base64. |
| Shared-link password cookie | `immich_shared_link_token` = hex(SHA-256(password hash bytes \|\| key bytes)). The key alone does not produce the cookie. |
| Cookies | `immich_access_token` (HttpOnly), `immich_auth_type`, `immich_is_authenticated=true`, `immich_shared_link_token`. SameSite Lax, Path `/`. `Secure` when `x-forwarded-proto` is `https`. |
| Headers | `x-api-key`, `x-immich-user-token`, `x-immich-session-token`, `x-immich-share-key`, `x-immich-share-slug`, `x-immich-checksum`, `x-correlation-id`. |
| Query | `key`, `slug`, `apiKey`, `sessionKey`. |

Auth order: share key, share slug, explicit session (header, query, or bearer), cookie session, API key. A cookie-only request with `Sec-Fetch-Site: cross-site` is rejected with 403.

Sessions carry full user rights. API keys are limited to `all` or the listed permissions. Shared links can see only that link's assets or album. Originals and videos are blocked when `allowDownload` is false. Album editors can add and remove album assets. Metadata edits stay with the owner.

The first user must be an admin and needs a `cluster_group` row (`clusterGroupId` is NOT NULL). Admin sign-up is allowed only when no admin exists and `IMMICH_ALLOW_SETUP` is true (the default).

PIN codes are 6 digits, stored with bcrypt. Values that do not start with `$2` are compared as plaintext. Unlock sets the PIN expiry 15 minutes ahead. Lock sets it to now.
