//! Album update fan-out from Immich v3.4.2 `notification.service.ts`.
//!
//! Every album member gets `on_album_update` immediately. A new asset also
//! queues `NotifyAlbumUpdate` for the other members. A later add within five
//! minutes replaces the earlier one, matching the BullMQ job id
//! `{albumId}/{recipientId}`.

use std::time::Duration;

use lightbox_db::{
    album_by_id, album_users, asset_file_path, metadata_value, note_album_assets_added,
    refresh_album_thumbnail, user_by_id,
};
use lightbox_jobs::{Job, NOTIFICATION};
use serde_json::json;
use uuid::Uuid;

use crate::state::AppState;

const ALBUM_UPDATE_DELAY: Duration = Duration::from_secs(300);

pub async fn assets_added(state: &AppState, actor: Uuid, album_id: Uuid, added: &[Uuid]) {
    let Some(first) = added.first().copied() else {
        return;
    };
    if let Err(error) = note_album_assets_added(&state.pool, album_id, first).await {
        tracing::warn!(?error, %album_id, "album timestamp was not updated");
    }
    broadcast(state, album_id).await;
    schedule(state, actor, album_id).await;
}

pub async fn assets_removed(state: &AppState, album_id: Uuid, removed: u64) {
    if removed == 0 {
        return;
    }
    if let Err(error) = refresh_album_thumbnail(&state.pool, album_id).await {
        tracing::warn!(?error, %album_id, "album thumbnail was not refreshed");
    }
    broadcast(state, album_id).await;
}

async fn broadcast(state: &AppState, album_id: Uuid) {
    let users = match album_users(&state.pool, album_id).await {
        Ok(users) => users,
        Err(error) => {
            tracing::warn!(?error, %album_id, "album members were not loaded");
            return;
        }
    };
    let payload = album_id.to_string();
    for user in users {
        state
            .hub
            .emit_user(&user.user_id.to_string(), "on_album_update", &payload)
            .await;
    }
}

async fn schedule(state: &AppState, actor: Uuid, album_id: Uuid) {
    let users = match album_users(&state.pool, album_id).await {
        Ok(users) => users,
        Err(error) => {
            tracing::warn!(?error, %album_id, "album mail recipients were not loaded");
            return;
        }
    };
    for user in users {
        if user.user_id == actor {
            continue;
        }
        let generation = state.album_mail.bump(album_id, user.user_id);
        let state = state.clone();
        let recipient = user.user_id;
        tokio::spawn(async move {
            tokio::time::sleep(ALBUM_UPDATE_DELAY).await;
            if state.album_mail.current(album_id, recipient) != generation {
                return;
            }
            state.jobs.enqueue(
                Job::new(NOTIFICATION, "NotifyAlbumUpdate").with_data(json!({
                    "id": album_id,
                    "recipientId": recipient,
                })),
            );
        });
    }
}

pub async fn invite(state: &AppState, album_id: Uuid, user_id: Uuid, sender_name: &str) {
    let Ok(Some(album)) = album_by_id(&state.pool, album_id).await else {
        return;
    };
    let Ok(Some(person)) = user_by_id(&state.pool, user_id).await else {
        return;
    };
    if person.deleted_at.is_some() {
        return;
    }
    let preferences = metadata_value(&state.pool, user_id, "preferences")
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}));
    let Ok(note) = lightbox_db::insert_notification(
        &state.pool,
        Some(user_id),
        "success",
        "AlbumInvite",
        "Shared Album Invitation",
        &format!("{sender_name} shared an album ({}) with you", album.name),
        Some(&json!({ "albumId": album.id })),
    )
    .await
    else {
        return;
    };
    state
        .hub
        .emit_user(&user_id.to_string(), "on_notification", &note)
        .await;
    if !crate::mail::email_allowed(&preferences, "albumInvite") {
        return;
    }
    let (text_body, html) = crate::mail::album_invite(
        &state.config().await,
        &album.name,
        &album.id.to_string(),
        sender_name,
        &person.name,
    );
    crate::mail::spawn_configured(
        state.config().await,
        person.email,
        format!("You have been added to a shared album - {}", album.name),
        text_body,
        html,
    );
}

pub async fn notify_album_update(state: &AppState, album_id: Uuid, recipient_id: Uuid) {
    let Ok(Some(album)) = album_by_id(&state.pool, album_id).await else {
        return;
    };
    let Ok(Some(recipient)) = user_by_id(&state.pool, recipient_id).await else {
        return;
    };
    if recipient.deleted_at.is_some() {
        return;
    }
    let description = format!("New media has been added to the album ({})", album.name);
    let Ok(note) = lightbox_db::insert_notification(
        &state.pool,
        Some(recipient_id),
        "info",
        "AlbumUpdate",
        "Shared Album Update",
        &description,
        Some(&json!({ "albumId": album.id })),
    )
    .await
    else {
        return;
    };
    state
        .hub
        .emit_user(&recipient_id.to_string(), "on_notification", &note)
        .await;

    let preferences = metadata_value(&state.pool, recipient_id, "preferences")
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}));
    if !crate::mail::email_allowed(&preferences, "albumUpdate") {
        return;
    }
    let image = album_thumbnail(state, album.thumbnail_asset_id).await;
    let (text, html) = crate::mail::album_update(
        &state.config().await,
        &album.name,
        &album.id.to_string(),
        &recipient.name,
        image.is_some(),
    );
    crate::mail::spawn_message(
        state.config().await,
        recipient.email,
        format!("New media has been added to an album - {}", album.name),
        text,
        html,
        image,
    );
}

async fn album_thumbnail(state: &AppState, asset_id: Option<Uuid>) -> Option<(String, Vec<u8>)> {
    let asset_id = asset_id?;
    let path = asset_file_path(&state.pool, asset_id, "thumbnail", false)
        .await
        .ok()
        .flatten()?;
    let bytes = tokio::fs::read(&path).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((path, bytes))
}
