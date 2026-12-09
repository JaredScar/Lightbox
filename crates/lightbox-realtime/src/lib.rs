//! Socket.IO on `/api/socket.io`, the path official Immich clients use.
//!
//! Clients authenticate with the same cookie or bearer token as the REST API.
//! Each connection joins a room named with the user id so workers can emit
//! `on_upload_success`, `on_asset_update`, and `on_asset_delete`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::Serialize;
use socketioxide::extract::SocketRef;
use socketioxide::layer::SocketIoLayer;
use socketioxide::SocketIo;

pub type TokenLookup =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Option<String>> + Send>> + Send + Sync>;

pub fn pair() -> (SocketIoLayer, SocketIo) {
    SocketIo::builder()
        .req_path("/api/socket.io")
        .max_payload(8 * 1024 * 1024)
        .build_layer()
}

#[derive(Clone)]
pub struct Hub {
    io: SocketIo,
}

impl Hub {
    pub fn new(io: SocketIo) -> Self {
        Self { io }
    }

    pub fn io(&self) -> &SocketIo {
        &self.io
    }

    pub async fn emit_user(&self, user_id: &str, event: &str, data: &impl Serialize) {
        if let Err(error) = self.io.to(user_id.to_owned()).emit(event, data).await {
            tracing::debug!(%error, event, user_id, "socket emit failed");
        }
    }

    pub async fn broadcast(&self, event: &str, data: &impl Serialize) {
        if let Err(error) = self.io.emit(event, data).await {
            tracing::debug!(%error, event, "socket broadcast failed");
        }
    }
}

pub fn register_namespace(io: &SocketIo, lookup: TokenLookup) {
    io.ns("/", move |socket: SocketRef| {
        let lookup = lookup.clone();
        async move {
            let Some(token) = token_from_socket(&socket) else {
                tracing::debug!("socket connection missing credentials");
                let _ = socket.disconnect();
                return;
            };
            let Some(user_id) = lookup(token).await else {
                tracing::debug!("socket connection rejected");
                let _ = socket.disconnect();
                return;
            };
            socket.join(user_id);
        }
    });
}

fn token_from_socket(socket: &SocketRef) -> Option<String> {
    let headers = &socket.req_parts().headers;
    if let Some(value) = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
    {
        if let Some(token) = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
        {
            let token = token.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    for name in ["x-immich-session-token", "x-immich-user-token"] {
        if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    let cookie = headers
        .get("cookie")
        .and_then(|value| value.to_str().ok())?;
    cookie.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == "immich_access_token").then(|| value.to_string())
    })
}
