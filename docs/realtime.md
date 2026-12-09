# Realtime transport

Confirmed from Immich v3.4.2 source, not from a packet capture.

Clients use Socket.IO. Lightbox mounts socketioxide at `/api/socket.io` with an 8 MiB payload limit. The namespace is `/`.

A connection is accepted when `Authorization: Bearer`, `x-immich-session-token`, `x-immich-user-token`, or the `immich_access_token` cookie resolves to a user. The socket joins a room named with that user's id. Otherwise it is disconnected.

Workers emit:

- `on_upload_success`
- `on_asset_update`
- `on_asset_trash`
- `on_asset_restore`
- `on_asset_delete`
- `on_asset_stack_update`
- `on_config_update`
- `on_user_delete`

`on_config_update` is broadcast. Asset events go to the owner's room.
