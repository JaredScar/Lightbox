# Upstream e2e against Lightbox

Not run. This workspace has not cloned the Immich e2e suite and has not started Playwright.

Immich v3.4.2's server e2e listens on port 2285. The suite reads `PLAYWRIGHT_BASE_URL` and defaults to `http://127.0.0.1:2285`.

To point it at Lightbox once both are running:

```sh
set PLAYWRIGHT_BASE_URL=http://127.0.0.1:2283
```

On a Unix shell, `export PLAYWRIGHT_BASE_URL=http://127.0.0.1:2283`.

The database must already be at migration `1792568637987-AddAssetOwnerIdUpdateIdIndex`. Lightbox will not migrate it. Machine learning can stay disabled for the auth and server-info tests; smart-search tests need the official ML container.

Do not treat a green unit-test run as this suite. The exit criteria in `PLAN.md` stay unmet until the Playwright run is recorded.
