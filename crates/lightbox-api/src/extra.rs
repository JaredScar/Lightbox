//! Handlers for the Immich v3.4.2 routes that are not in the first router.
//!
//! Responses use the v3.4.2 field names. Custom plugin wasm is executed with Extism.

#![allow(clippy::type_complexity, clippy::too_many_arguments)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use axum::extract::{Multipart, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use base64::Engine;
use lightbox_db::{
    activity_stats, album_asset_ids, album_role, asset_by_id, asset_metadata, assets_by_ids,
    calendar_counts, can_view_asset, clear_duplicate, create_activity, create_memory,
    delete_activity, delete_asset_metadata, delete_face, delete_integrity, delete_memory,
    delete_notifications, delete_passkey, delete_tag, delete_workflow, distinct_places,
    duplicate_groups, folder_asset_ids, folder_paths, insert_notification, iso, library_stats,
    list_activities, list_edits, list_faces, list_integrity, list_notifications, list_ocr,
    list_passkeys, list_plugins, list_stack_ids, list_workflows, mark_notifications, memory_by_id,
    person_shares, random_asset_ids, remove_tag_assets, replace_edits, share_person, stack_assets,
    unshare_person, unstack_asset, update_stack_primary, upsert_asset_metadata, upsert_workflow,
    workflow_logs,
};
use serde_json::{json, Value};
use uuid::Uuid;
use zip::write::SimpleFileOptions;

use crate::auth::{self, AuthUser};
use crate::dto::{self, AssetView};
use crate::error::ApiError;
use crate::files::serve_path;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/activities", get(activities).post(create_activity_route))
        .route("/activities/statistics", get(activity_statistics))
        .route("/activities/{id}", delete(delete_activity_route))
        .route("/admin/config", get(admin_config).put(put_admin_config))
        .route("/admin/config/defaults", get(admin_defaults))
        .route("/config", get(admin_config).put(put_admin_config))
        .route("/config/defaults", get(admin_defaults))
        .route("/public/config/defaults", get(public_defaults))
        .route("/admin/users/{id}/calendar-heatmap", get(admin_heatmap))
        .route(
            "/admin/users/{id}/preferences",
            get(admin_prefs).put(admin_prefs_put),
        )
        .route("/admin/users/{id}/sessions", get(admin_sessions))
        .route("/admin/users/{id}/statistics", get(admin_user_stats))
        .route("/admin/users/{id}/restore", post(restore_user))
        .route("/admin/auth/unlink-all", post(unlink_all))
        .route(
            "/admin/database-backups",
            get(list_backups).delete(delete_backups),
        )
        .route("/admin/database-backups/{filename}", get(download_backup))
        .route("/admin/database-backups/start-restore", post(start_restore))
        .route("/admin/database-backups/upload", post(upload_backup))
        .route("/admin/integrity/report", get(integrity_list))
        .route("/admin/integrity/report/{id}", delete(integrity_delete))
        .route("/admin/integrity/report/{id}/file", get(integrity_file))
        .route("/admin/integrity/report/{kind}/csv", get(integrity_csv))
        .route("/admin/integrity/summary", get(integrity_summary))
        .route("/admin/maintenance/detect-install", get(detect_install))
        .route("/admin/maintenance/status", get(maintenance_status))
        .route("/admin/maintenance", post(maintenance_set))
        .route("/admin/maintenance/login", post(maintenance_login))
        .route("/admin/notifications", post(admin_notify))
        .route(
            "/admin/notifications/templates/{name}",
            post(email_template),
        )
        .route("/admin/notifications/test-email", post(test_email))
        .route(
            "/notifications",
            get(notifications)
                .put(notifications_read)
                .delete(notifications_delete),
        )
        .route(
            "/notifications/{id}",
            get(notification_one)
                .put(notification_read)
                .delete(notification_delete_one),
        )
        .route("/view/folder", get(folder))
        .route("/view/folder/unique-paths", get(folder_unique))
        .route("/duplicates", get(duplicates).delete(duplicates_clear))
        .route("/duplicates/{id}", delete(duplicate_clear))
        .route("/duplicates/resolve", post(duplicate_resolve))
        .route("/faces", get(faces).post(face_create))
        .route("/faces/{id}", put(face_update).delete(face_delete))
        .route(
            "/assets/{id}/metadata",
            get(metadata_list).put(metadata_put),
        )
        .route(
            "/assets/{id}/metadata/{key}",
            get(metadata_one).delete(metadata_delete),
        )
        .route(
            "/assets/metadata",
            put(metadata_bulk).delete(metadata_bulk_delete),
        )
        .route(
            "/assets/{id}/edits",
            get(edits_list).put(edits_put).delete(edits_delete),
        )
        .route("/assets/{id}/ocr", get(ocr_list))
        .route("/assets/jobs", post(asset_jobs))
        .route("/assets/copy", put(copy_assets))
        .route("/asset-files", get(asset_files))
        .route(
            "/asset-files/{id}",
            get(asset_file_one).delete(asset_file_delete),
        )
        .route("/asset-files/{id}/download", get(asset_file_download))
        .route("/assets/{id}/video/stream/main.m3u8", get(hls_master))
        .route(
            "/assets/{id}/video/stream/{session_id}/{variant}/playlist.m3u8",
            get(hls_playlist),
        )
        .route(
            "/assets/{id}/video/stream/{session_id}/{variant}/{filename}",
            get(hls_segment),
        )
        .route("/assets/{id}/video/stream/{session_id}", delete(hls_end))
        .route("/download/info", post(download_info))
        .route("/download/archive", post(download_archive))
        .route("/search/cities", get(search_cities))
        .route("/search/places", get(search_places))
        .route("/search/suggestions", get(search_suggestions))
        .route("/search/person", get(search_person))
        .route("/search/random", post(search_random))
        .route("/search/large-assets", post(search_large))
        .route("/search/statistics", post(search_stats))
        .route("/users/me/calendar-heatmap", get(my_heatmap))
        .route(
            "/users/me/license",
            get(my_license)
                .put(my_license_put)
                .delete(my_license_delete),
        )
        .route("/users/{id}/profile-image", get(profile_image))
        .route(
            "/users/profile-image",
            post(profile_redirect).delete(profile_redirect_delete),
        )
        .route("/memories/statistics", get(memory_stats))
        .route(
            "/memories/{id}/assets",
            put(memory_assets_put).delete(memory_assets_delete),
        )
        .route("/stacks/{id}/assets/{asset_id}", delete(stack_remove_asset))
        .route("/tags/{id}", get(tag_get).put(tag_put).delete(tag_delete))
        .route("/tags/assets", put(tag_assets_put))
        .route("/albums/{id}/map-markers", get(album_markers))
        .route(
            "/albums/{id}/user/{user_id}",
            put(album_user_put).delete(album_user_delete),
        )
        .route("/albums/assets", put(albums_assets))
        .route("/libraries/{id}/statistics", get(library_statistics))
        .route("/libraries/{id}/validate", post(library_validate))
        .route("/api-keys/me", get(my_keys))
        .route("/api-keys/{id}/rotate", post(key_rotate))
        .route("/sessions/{id}/lock", post(session_lock))
        .route("/shared-links/login", post(shared_link_login))
        .route("/people/merge", post(people_merge))
        .route(
            "/people/users",
            get(person_users)
                .put(person_users_put)
                .delete(person_users_delete),
        )
        .route("/people/{id}/statistics", get(person_stats))
        .route("/people/{id}/reassign", put(person_reassign))
        .route("/plugins", get(plugins))
        .route("/plugins/methods", get(plugin_methods))
        .route("/plugins/templates", get(plugin_templates))
        .route("/plugins/{id}", get(plugin_one))
        .route("/workflows", get(workflows).post(workflow_create))
        .route("/workflows/triggers", get(workflow_triggers))
        .route(
            "/workflows/{id}",
            get(workflow_one)
                .put(workflow_update)
                .delete(workflow_delete_route),
        )
        .route("/workflows/{id}/logs", get(workflow_log_list))
        .route("/workflows/{id}/share", get(workflow_share))
        .route(
            "/system-config/storage-template-options",
            get(template_options),
        )
        .route(
            "/system-metadata/admin-onboarding",
            get(admin_onboarding_get).post(admin_onboarding_post),
        )
        .route("/system-metadata/reverse-geocoding-state", get(geo_state))
        .route("/system-metadata/version-check-state", get(version_state))
        .route("/cluster-groups/requests", get(cluster_requests))
        .route(
            "/cluster-groups/requests/{id}",
            delete(cluster_request_delete),
        )
        .route(
            "/cluster-groups/requests/{id}/accept",
            post(cluster_request_accept),
        )
        .route(
            "/cluster-groups/{id}/requests",
            get(cluster_group_requests).put(cluster_request_create),
        )
        .route("/cluster-groups/{id}/users", get(cluster_users))
        .route("/cluster-groups/{id}/leave", post(cluster_leave))
        .route(
            "/cluster-groups/{id}/regenerate-people",
            post(cluster_regenerate),
        )
        .route("/queues", get(queues))
        .route("/passkeys", get(passkeys))
        .route(
            "/passkeys/{id}",
            get(passkey_one)
                .patch(passkey_rename)
                .delete(passkey_delete),
        )
        .route("/passkeys/registration/start", post(passkey_reg_start))
        .route("/passkeys/registration/finish", post(passkey_reg_finish))
        .route("/passkeys/authentication/start", post(passkey_auth_start))
        .route("/passkeys/authentication/finish", post(passkey_auth_finish))
}

fn streams() -> &'static Mutex<HashMap<Uuid, Uuid>> {
    static MAP: OnceLock<Mutex<HashMap<Uuid, Uuid>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn asset_value(asset: &lightbox_db::AssetRecord) -> Value {
    dto::asset_json(AssetView {
        asset,
        people: Vec::new(),
        tags: Vec::new(),
        stack: None,
        owner: true,
        exif: true,
    })
}

fn ids_of(body: &Value, key: &str) -> Vec<Uuid> {
    body.get(key)
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("id").and_then(|id| id.as_str()))
                        .and_then(|text| Uuid::parse_str(text).ok())
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn visible(
    state: &AppState,
    auth: &AuthUser,
    ids: &[Uuid],
) -> Result<Vec<lightbox_db::AssetRecord>, ApiError> {
    let assets = assets_by_ids(&state.pool, ids)
        .await
        .map_err(crate::error::db)?;
    let mut kept = Vec::new();
    for asset in assets {
        let link = auth.link.as_ref().map(|link| link.id);
        if can_view_asset(&state.pool, auth.user.id, asset.id, link)
            .await
            .map_err(crate::error::db)?
        {
            kept.push(asset);
        }
    }
    Ok(kept)
}

async fn activities(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let album_id = query
        .get("albumId")
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| ApiError::bad_request("albumId is required"))?;
    album_role(&state.pool, album_id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::forbidden("missing permission"))?;
    let rows = list_activities(&state.pool, album_id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows)))
}

async fn activity_statistics(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let album_id = query
        .get("albumId")
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| ApiError::bad_request("albumId is required"))?;
    album_role(&state.pool, album_id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::forbidden("missing permission"))?;
    let (comments, likes) = activity_stats(&state.pool, album_id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(json!({ "comments": comments, "likes": likes })))
}

async fn create_activity_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let album_id = body["albumId"]
        .as_str()
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| ApiError::bad_request("albumId is required"))?;
    album_role(&state.pool, album_id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::forbidden("missing permission"))?;
    let liked = body["type"].as_str() == Some("like");
    let comment = body["comment"].as_str().map(str::to_string);
    if !liked && comment.as_deref().unwrap_or("").trim().is_empty() {
        return Err(ApiError::bad_request("comment is required"));
    }
    let asset_id = body["assetId"]
        .as_str()
        .and_then(|value| Uuid::parse_str(value).ok());
    let id = create_activity(
        &state.pool,
        album_id,
        auth.user.id,
        asset_id,
        if liked { None } else { comment },
        liked,
    )
    .await
    .map_err(crate::error::db)?;
    let rows = list_activities(&state.pool, album_id)
        .await
        .map_err(crate::error::db)?;
    let body = rows
        .into_iter()
        .find(|row| row["id"] == json!(id))
        .unwrap_or(json!({ "id": id }));
    Ok((StatusCode::CREATED, Json(body)))
}

async fn delete_activity_route(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_activity(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("activity"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_config(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(state.config().await))
}

async fn put_admin_config(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    lightbox_db::set_system_metadata(&state.pool, "system-config", body.clone())
        .await
        .map_err(crate::error::db)?;
    let _ = state.hub.broadcast("on_config_update", &json!({})).await;
    Ok(Json(state.config().await))
}

async fn admin_defaults(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(dto::default_system_config(&state.settings.ml_url)))
}

async fn public_defaults(State(state): State<AppState>) -> Json<Value> {
    Json(dto::public_config(&dto::default_system_config(
        &state.settings.ml_url,
    )))
}

pub(crate) async fn admin_users(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let users = lightbox_db::list_users(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        users.iter().map(dto::user_admin).collect(),
    )))
}

async fn heatmap_for(
    state: &AppState,
    user_id: Uuid,
    query: &HashMap<String, String>,
) -> Result<Json<Value>, ApiError> {
    let to = query
        .get("to")
        .and_then(|value| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
        .map(|date| date.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc())
        .unwrap_or_else(chrono::Utc::now);
    let from = query
        .get("from")
        .and_then(|value| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
        .map(|date| date.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc())
        .unwrap_or_else(|| to - chrono::Duration::weeks(52));
    let uploaded = query.get("type").map(String::as_str) != Some("asset");
    let counts = calendar_counts(
        &state.pool,
        user_id,
        from,
        to + chrono::Duration::days(1),
        uploaded,
    )
    .await
    .map_err(crate::error::db)?;
    let map: HashMap<_, _> = counts.into_iter().collect();
    let mut series = Vec::new();
    let mut day = from.date_naive();
    let end = to.date_naive();
    let mut total = 0i64;
    while day <= end {
        let key = day.format("%Y-%m-%d").to_string();
        let count = map.get(&key).copied().unwrap_or(0);
        total += count;
        series.push(json!({ "date": key, "count": count }));
        day += chrono::Duration::days(1);
    }
    Ok(Json(json!({
        "from": from.format("%Y-%m-%d").to_string(),
        "to": to.format("%Y-%m-%d").to_string(),
        "series": series,
        "totalCount": total,
    })))
}

async fn my_heatmap(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    heatmap_for(&state, auth.user.id, &query).await
}

async fn admin_heatmap(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    heatmap_for(&state, id, &query).await
}

async fn admin_prefs(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let value = lightbox_db::metadata_value(&state.pool, id, "preferences")
        .await
        .map_err(crate::error::db)?
        .unwrap_or_else(|| json!({}));
    Ok(Json(value))
}

async fn admin_prefs_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    lightbox_db::set_metadata(&state.pool, id, "preferences", body.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(body))
}

async fn admin_sessions(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows = lightbox_db::list_sessions(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows.iter().map(session_json).collect())))
}

fn session_json(row: &lightbox_db::SessionRow) -> Value {
    json!({
        "id": row.id,
        "createdAt": iso(row.created_at),
        "updatedAt": iso(row.updated_at),
        "deviceType": row.device_type,
        "deviceOS": row.device_os,
        "appVersion": row.app_version,
        "isPendingSyncReset": row.is_pending_sync_reset,
    })
}

async fn admin_user_stats(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows = lightbox_db::usage_totals(&state.pool, Some(id))
        .await
        .map_err(crate::error::db)?;
    let row = rows.first();
    Ok(Json(json!({
        "photos": row.map(|row| row.photos).unwrap_or(0),
        "videos": row.map(|row| row.videos).unwrap_or(0),
        "usage": row.map(|row| row.usage).unwrap_or(0),
    })))
}

async fn restore_user(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    sqlx::query(r#"UPDATE "user" SET "deletedAt" = NULL, status = 'active' WHERE id = $1"#)
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink_all(State(state): State<AppState>, auth: AuthUser) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    sqlx::query(r#"UPDATE "user" SET "oauthId" = NULL WHERE "oauthId" IS NOT NULL"#)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

fn backup_dir(state: &AppState) -> PathBuf {
    state.settings.media_location.join("backups")
}

fn safe_name(name: &str) -> Option<&str> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        None
    } else {
        Some(name)
    }
}

async fn list_backups(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let dir = backup_dir(&state);
    let mut files = Vec::new();
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let meta = entry.metadata().ok();
            files.push(json!({
                "filename": entry.file_name().to_string_lossy(),
                "filesize": meta.as_ref().map(|meta| meta.len()).unwrap_or(0),
            }));
        }
    }
    Ok(Json(Value::Array(files)))
}

async fn delete_backups(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    let dir = backup_dir(&state);
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn download_backup(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    UrlPath(filename): UrlPath<String>,
) -> Result<Response, ApiError> {
    auth.require_admin()?;
    let name = safe_name(&filename).ok_or_else(|| ApiError::bad_request("filename"))?;
    serve_path(
        &backup_dir(&state).join(name),
        &headers,
        name,
        "private, no-cache",
    )
    .await
}

async fn start_restore(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    let name = body["filename"]
        .as_str()
        .and_then(safe_name)
        .ok_or_else(|| ApiError::bad_request("filename"))?
        .to_string();
    let path = backup_dir(&state).join(&name);
    if !path.is_file() {
        return Err(ApiError::not_found("backup"));
    }
    state.maintenance.set("restore_database");
    let url = state.settings.database_url.clone();
    let maintenance = state.maintenance.clone();
    tokio::spawn(async move {
        let result = tokio::process::Command::new("pg_restore")
            .arg("--clean")
            .arg("--if-exists")
            .arg("--dbname")
            .arg(&url)
            .arg(&path)
            .status()
            .await;
        match result {
            Ok(status) if status.success() => {
                maintenance.set("end");
            }
            Ok(status) => maintenance.fail(format!("pg_restore exited {status}")),
            Err(error) => maintenance.fail(error.to_string()),
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn upload_backup(
    State(state): State<AppState>,
    auth: AuthUser,
    mut multipart: Multipart,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    let dir = backup_dir(&state);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        let name = field.file_name().unwrap_or("backup.dump").to_string();
        let Some(name) = safe_name(&name).map(str::to_string) else {
            continue;
        };
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        tokio::fs::write(dir.join(name), &bytes)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    Ok(StatusCode::CREATED)
}

async fn integrity_list(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(Value::Array(
        list_integrity(&state.pool)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn integrity_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    if delete_integrity(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("report"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn integrity_file(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Response, ApiError> {
    auth.require_admin()?;
    let rows = list_integrity(&state.pool)
        .await
        .map_err(crate::error::db)?;
    let path = rows
        .iter()
        .find(|row| row["id"] == json!(id))
        .and_then(|row| row["path"].as_str())
        .ok_or_else(|| ApiError::not_found("report"))?;
    serve_path(Path::new(path), &headers, "file", "private, no-cache").await
}

async fn integrity_csv(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(kind): UrlPath<String>,
) -> Result<Response, ApiError> {
    auth.require_admin()?;
    let rows = list_integrity(&state.pool)
        .await
        .map_err(crate::error::db)?;
    let mut csv = String::from("id,type,path,assetId,createdAt\n");
    for row in rows.iter().filter(|row| row["type"] == kind) {
        csv.push_str(&format!(
            "{},{},{},{},{}\n",
            row["id"].as_str().unwrap_or(""),
            row["type"].as_str().unwrap_or(""),
            row["path"].as_str().unwrap_or(""),
            row["assetId"].as_str().unwrap_or(""),
            row["createdAt"].as_str().unwrap_or(""),
        ));
    }
    Ok(([(axum::http::header::CONTENT_TYPE, "text/csv")], csv).into_response())
}

async fn integrity_summary(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows = list_integrity(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(json!({ "total": rows.len(), "reports": rows })))
}

async fn detect_install(State(state): State<AppState>) -> Json<Value> {
    let folders = [
        "upload",
        "thumbs",
        "encoded-video",
        "library",
        "profile",
        "backups",
    ];
    let storage: Vec<Value> = folders
        .iter()
        .map(|folder| {
            let path = state.settings.media_location.join(folder);
            let files = std::fs::read_dir(&path)
                .map(|read| read.count())
                .unwrap_or(0);
            json!({
                "folder": folder,
                "readable": path.is_dir(),
                "writable": path.is_dir(),
                "files": files,
            })
        })
        .collect();
    Json(json!({ "storage": storage }))
}

async fn maintenance_status(State(state): State<AppState>) -> Json<Value> {
    Json(state.maintenance.status())
}

async fn maintenance_set(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let action = body["action"].as_str().unwrap_or("start");
    if action == "restore_database" {
        return start_restore(State(state), auth, Json(body))
            .await
            .map(|_| Json(json!({})));
    }
    let token = state.maintenance.set(action);
    let mut status = state.maintenance.status();
    if let Some(token) = token {
        status["token"] = json!(token);
    }
    Ok(Json(status))
}

async fn maintenance_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let supplied = body["token"].as_str();
    if !state.maintenance.allows(supplied)
        || !state.maintenance.status()["active"]
            .as_bool()
            .unwrap_or(false)
    {
        return Err(ApiError::unauthorized());
    }
    let token = supplied.unwrap_or("");
    let mut response = HeaderMap::new();
    auth::append_cookie(
        &mut response,
        "immich_maintenance_token",
        token,
        true,
        auth::is_https(&headers),
        None,
    );
    Ok((response, Json(json!({ "username": "admin" }))).into_response())
}

async fn admin_notify(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_admin()?;
    let user_id = body["userId"]
        .as_str()
        .and_then(|value| Uuid::parse_str(value).ok());
    let note = insert_notification(
        &state.pool,
        user_id,
        body["level"].as_str().unwrap_or("info"),
        body["type"].as_str().unwrap_or("Custom"),
        body["title"].as_str().unwrap_or("Notice"),
        body["description"].as_str().unwrap_or(""),
        body.get("data"),
    )
    .await
    .map_err(crate::error::db)?;
    if let Some(user_id) = user_id {
        let _ = state
            .hub
            .emit_user(&user_id.to_string(), "on_notification", &note)
            .await;
    }
    Ok((StatusCode::CREATED, Json(note)))
}

async fn email_template(UrlPath(name): UrlPath<String>) -> Json<Value> {
    Json(json!({
        "name": name,
        "html": format!("<p>{name}</p>"),
    }))
}

async fn test_email(
    State(_state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let transport = body.get("transport").cloned().unwrap_or(json!({}));
    let host = transport["host"].as_str().unwrap_or("").to_string();
    let port = transport["port"].as_u64().unwrap_or(587) as u16;
    let from = body["from"].as_str().unwrap_or("").trim();
    if from.is_empty() {
        return Err(ApiError::bad_request("smtp from address is required"));
    }
    let reply_to = body["replyTo"].as_str().unwrap_or("").trim();
    let reply_to = if reply_to.is_empty() { from } else { reply_to };
    let config = _state.config().await;
    let (text, html) = crate::mail::test_message(&config, &auth.user.name);
    let message_id = crate::mail::send(
        &crate::mail::Smtp {
            host,
            port,
            secure: transport["secure"].as_bool().unwrap_or(false),
            username: transport["username"].as_str().unwrap_or("").to_string(),
            password: transport["password"].as_str().unwrap_or("").to_string(),
            ignore_cert: transport["ignoreCert"].as_bool().unwrap_or(false),
        },
        from,
        reply_to,
        &auth.user.email,
        "Test email from Immich",
        &text,
        &html,
        None,
    )
    .await
    .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "messageId": message_id })))
}

async fn notifications(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let unread = query.get("unread").map(|value| value == "true");
    Ok(Json(Value::Array(
        list_notifications(&state.pool, auth.user.id, unread)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn notification_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let rows = list_notifications(&state.pool, auth.user.id, None)
        .await
        .map_err(crate::error::db)?;
    rows.into_iter()
        .find(|row| row["id"] == json!(id))
        .map(Json)
        .ok_or_else(|| ApiError::not_found("notification"))
}

async fn notifications_read(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let ids = ids_of(&body, "ids");
    let read_at = body
        .get("readAt")
        .and_then(|value| value.as_str())
        .and_then(dto::parse_time)
        .or_else(|| Some(chrono::Utc::now()));
    mark_notifications(&state.pool, auth.user.id, &ids, read_at)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn notification_read(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let read_at = body
        .get("readAt")
        .and_then(|value| value.as_str())
        .and_then(dto::parse_time);
    mark_notifications(
        &state.pool,
        auth.user.id,
        &[id],
        read_at.or(Some(chrono::Utc::now())),
    )
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn notifications_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    delete_notifications(&state.pool, auth.user.id, &ids_of(&body, "ids"))
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn notification_delete_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    delete_notifications(&state.pool, auth.user.id, &[id])
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn folder_unique(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let paths = folder_paths(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(json!(paths)))
}

async fn folder(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let path = query.get("path").map(String::as_str).unwrap_or("");
    let ids = folder_asset_ids(&state.pool, auth.user.id, path)
        .await
        .map_err(crate::error::db)?;
    let assets = assets_by_ids(&state.pool, &ids)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(assets.iter().map(asset_value).collect())))
}

async fn duplicates(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    Ok(Json(Value::Array(
        duplicate_groups(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn duplicates_clear(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    sqlx::query(r#"UPDATE asset SET "duplicateId" = NULL WHERE "ownerId" = $1"#)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn duplicate_clear(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    clear_duplicate(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn duplicate_resolve(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("duplicate.delete")?;
    let mut results = Vec::new();
    for group in body["groups"].as_array().cloned().unwrap_or_default() {
        let Some(id) = group
            .get("duplicateId")
            .and_then(|value| value.as_str())
            .and_then(|text| Uuid::parse_str(text).ok())
        else {
            continue;
        };
        let trash = ids_of(&group, "trashAssetIds");
        if !trash.is_empty() {
            lightbox_db::trash_assets(&state.pool, auth.user.id, &trash)
                .await
                .map_err(crate::error::db)?;
        }
        clear_duplicate(&state.pool, auth.user.id, id)
            .await
            .map_err(crate::error::db)?;
        results.push(json!({ "id": id, "success": true }));
    }
    Ok(Json(Value::Array(results)))
}

async fn faces(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let asset_id = query
        .get("id")
        .or_else(|| query.get("assetId"))
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| ApiError::bad_request("asset id is required"))?;
    if !can_view_asset(
        &state.pool,
        auth.user.id,
        asset_id,
        auth.link.as_ref().map(|link| link.id),
    )
    .await
    .map_err(crate::error::db)?
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    Ok(Json(Value::Array(
        list_faces(&state.pool, asset_id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn face_create(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require("asset.update")?;
    let asset_id = body["assetId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::bad_request("assetId"))?;
    let person = body["personId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok());
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO asset_face (
            "assetId", "personGroupId", "imageWidth", "imageHeight",
            "boundingBoxX1", "boundingBoxY1", "boundingBoxX2", "boundingBoxY2", "sourceType"
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'manual'::sourcetype)
        RETURNING id
        "#,
    )
    .bind(asset_id)
    .bind(person)
    .bind(body["imageWidth"].as_i64().unwrap_or(1) as i32)
    .bind(body["imageHeight"].as_i64().unwrap_or(1) as i32)
    .bind(body["x1"].as_i64().unwrap_or(0) as i32)
    .bind(body["y1"].as_i64().unwrap_or(0) as i32)
    .bind(body["x2"].as_i64().unwrap_or(1) as i32)
    .bind(body["y2"].as_i64().unwrap_or(1) as i32)
    .fetch_one(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

async fn face_update(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    let person = body["personId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok());
    sqlx::query(
        r#"UPDATE asset_face SET "personGroupId" = COALESCE($2, "personGroupId") WHERE id = $1"#,
    )
    .bind(id)
    .bind(person)
    .execute(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn face_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    if delete_face(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("face"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn metadata_list(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    Ok(Json(Value::Array(
        asset_metadata(&state.pool, id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn metadata_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, key)): UrlPath<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let rows = asset_metadata(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    rows.into_iter()
        .find(|row| row["key"] == key)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("metadata"))
}

async fn metadata_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    let items = body.as_array().cloned().unwrap_or_else(|| vec![body]);
    for item in items {
        let key = item["key"].as_str().unwrap_or("mobile-app");
        upsert_asset_metadata(
            &state.pool,
            id,
            key,
            item.get("value").cloned().unwrap_or(json!({})),
        )
        .await
        .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn metadata_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, key)): UrlPath<(Uuid, String)>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    delete_asset_metadata(&state.pool, id, &key)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn metadata_bulk(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    for id in ids_of(&body, "assetIds") {
        if let Some(items) = body.get("items").and_then(|value| value.as_array()) {
            for item in items {
                let key = item["key"].as_str().unwrap_or("mobile-app");
                upsert_asset_metadata(
                    &state.pool,
                    id,
                    key,
                    item.get("value").cloned().unwrap_or(json!({})),
                )
                .await
                .map_err(crate::error::db)?;
            }
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn metadata_bulk_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    let key = body["key"].as_str().unwrap_or("mobile-app");
    for id in ids_of(&body, "assetIds") {
        delete_asset_metadata(&state.pool, id, key)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn edits_list(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    Ok(Json(Value::Array(
        list_edits(&state.pool, id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn edits_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    let edits = body.as_array().cloned().unwrap_or_else(|| vec![body]);
    replace_edits(&state.pool, id, &edits)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn edits_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    replace_edits(&state.pool, id, &[])
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn ocr_list(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    Ok(Json(Value::Array(
        list_ocr(&state.pool, id).await.map_err(crate::error::db)?,
    )))
}

async fn asset_jobs(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.update")?;
    let requested = body["name"].as_str().unwrap_or(lightbox_jobs::THUMBNAIL);
    let queue = lightbox_jobs::ALL_QUEUES
        .iter()
        .copied()
        .find(|name| *name == requested)
        .unwrap_or(lightbox_jobs::THUMBNAIL);
    for id in ids_of(&body, "assetIds") {
        state
            .jobs
            .enqueue(lightbox_jobs::Job::new(queue, "manual").asset(id));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn copy_assets(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.upload")?;
    let album_id = body["albumId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok());
    let mut copied = Vec::new();
    for asset in visible(&state, &auth, &ids_of(&body, "assetIds")).await? {
        if asset.owner_id == auth.user.id {
            copied.push(asset.id);
            continue;
        }
        let source = PathBuf::from(&asset.original_path);
        let id = Uuid::new_v4();
        let ext = lightbox_media::extension_of(&asset.original_file_name);
        let dest = lightbox_media::upload_path(
            &state.settings.media_location,
            &auth.user.id.to_string(),
            &id.to_string(),
            &ext,
        );
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?;
        }
        tokio::fs::copy(&source, &dest)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let bytes = tokio::fs::read(&dest)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let checksum = lightbox_db::sha1_bytes(&bytes);
        let _ = lightbox_db::insert_asset(
            &state.pool,
            lightbox_db::NewAsset {
                id,
                owner_id: auth.user.id,
                asset_type: asset.asset_type.clone(),
                original_path: dest.to_string_lossy().to_string(),
                file_created_at: asset.file_created_at,
                file_modified_at: asset.file_modified_at,
                local_date_time: asset.local_date_time,
                is_favorite: false,
                duration: asset.duration,
                checksum: checksum.to_vec(),
                original_file_name: asset.original_file_name.clone(),
                visibility: "timeline".into(),
                library_id: None,
                is_external: false,
                live_photo_video_id: None,
            },
        )
        .await
        .map_err(crate::error::db)?;
        if let Some(album_id) = album_id {
            let added = lightbox_db::add_album_assets(&state.pool, album_id, &[id])
                .await
                .map_err(crate::error::db)?;
            crate::album_notify::assets_added(&state, auth.user.id, album_id, &added).await;
        }
        copied.push(id);
    }
    Ok(Json(json!(copied)))
}

async fn asset_files(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let asset_id = query.get("assetId").and_then(|v| Uuid::parse_str(v).ok());
    let rows: Vec<(Uuid, Uuid, String, String, bool)> = sqlx::query_as(
        r#"
        SELECT f.id, f."assetId", f.type, f.path, f."isEdited"
        FROM asset_file f
        JOIN asset a ON a.id = f."assetId"
        WHERE a."ownerId" = $1 AND ($2::uuid IS NULL OR f."assetId" = $2)
        "#,
    )
    .bind(auth.user.id)
    .bind(asset_id)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, asset_id, kind, path, edited)| {
                json!({ "id": id, "assetId": asset_id, "type": kind, "path": path, "isEdited": edited })
            })
            .collect(),
    )))
}

async fn asset_file_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let row: Option<(Uuid, Uuid, String, String, bool)> = sqlx::query_as(
        r#"
        SELECT f.id, f."assetId", f.type, f.path, f."isEdited"
        FROM asset_file f JOIN asset a ON a.id = f."assetId"
        WHERE f.id = $1 AND a."ownerId" = $2
        "#,
    )
    .bind(id)
    .bind(auth.user.id)
    .fetch_optional(&state.pool)
    .await
    .map_err(crate::error::db)?;
    row.map(|(id, asset_id, kind, path, edited)| {
        Json(json!({ "id": id, "assetId": asset_id, "type": kind, "path": path, "isEdited": edited }))
    })
    .ok_or_else(|| ApiError::not_found("file"))
}

async fn asset_file_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.delete")?;
    sqlx::query(
        r#"DELETE FROM asset_file f USING asset a WHERE f.id = $1 AND a.id = f."assetId" AND a."ownerId" = $2"#,
    )
    .bind(id)
    .bind(auth.user.id)
    .execute(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn asset_file_download(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Response, ApiError> {
    let path: Option<String> = sqlx::query_scalar(
        r#"
        SELECT f.path FROM asset_file f
        JOIN asset a ON a.id = f."assetId"
        WHERE f.id = $1 AND a."ownerId" = $2
        "#,
    )
    .bind(id)
    .bind(auth.user.id)
    .fetch_optional(&state.pool)
    .await
    .map_err(crate::error::db)?;
    let path = path.ok_or_else(|| ApiError::not_found("file"))?;
    serve_path(Path::new(&path), &headers, "file", "private, no-cache").await
}

fn hls_dir(state: &AppState, asset_id: Uuid) -> PathBuf {
    state
        .settings
        .media_location
        .join("encoded-video")
        .join("hls")
        .join(asset_id.to_string())
}

/// Immich v3.4.2 `HLS_VARIANTS`: resolution, codec, bitrate in bits per second.
const HLS_VARIANTS: &[(u32, &str, u64)] = &[
    (480, "av1", 1_000_000),
    (480, "hevc", 1_200_000),
    (480, "h264", 2_500_000),
    (720, "av1", 2_000_000),
    (720, "hevc", 2_500_000),
    (720, "h264", 5_000_000),
    (1080, "av1", 4_000_000),
    (1080, "hevc", 4_500_000),
    (1080, "h264", 8_000_000),
    (1440, "av1", 7_000_000),
    (1440, "hevc", 8_000_000),
    (1440, "h264", 14_000_000),
    (2160, "av1", 12_000_000),
    (2160, "hevc", 14_000_000),
    (2160, "h264", 25_000_000),
];

const H264_LEVELS: &[(u32, u32, &str)] = &[
    (1620, 40_500, "1e"),
    (3600, 108_000, "1f"),
    (5120, 216_000, "20"),
    (8192, 245_760, "28"),
    (8704, 522_240, "2a"),
    (22_080, 589_824, "32"),
    (36_864, 983_040, "33"),
    (36_864, 2_073_600, "34"),
    (139_264, 4_177_920, "3c"),
    (139_264, 8_355_840, "3d"),
    (139_264, 16_711_680, "3e"),
];

fn hls_variant(index: u32) -> Option<(u32, &'static str, u64)> {
    HLS_VARIANTS.get(index as usize).copied()
}

fn selected_variants(min_side: u32, codecs: &[String], resolutions: &[u32]) -> Vec<usize> {
    let target = min_side.max(480);
    HLS_VARIANTS
        .iter()
        .enumerate()
        .filter(|(_, (resolution, codec, _))| {
            *resolution <= target
                && codecs.iter().any(|item| item == *codec)
                && resolutions.contains(resolution)
        })
        .map(|(index, _)| index)
        .collect()
}

fn codec_string(codec: &str, width: u32, height: u32, fps: f64) -> String {
    match codec {
        "h264" => {
            let blocks = width.div_ceil(16) * height.div_ceil(16);
            let token = pick_level(H264_LEVELS, blocks, (blocks as f64 * fps) as u32);
            format!("avc1.6400{token}")
        }
        "hevc" => {
            let samples = width.saturating_mul(height);
            let token = pick_level(
                &[
                    (552_960, 16_588_800, "L90"),
                    (983_040, 33_177_600, "L93"),
                    (2_228_224, 66_846_720, "L120"),
                    (2_228_224, 133_693_440, "L123"),
                    (8_912_896, 267_386_880, "L150"),
                    (8_912_896, 534_773_760, "L153"),
                    (8_912_896, 1_069_547_520, "L156"),
                    (35_651_584, 1_069_547_520, "L180"),
                    (35_651_584, 2_139_095_040, "L183"),
                    (35_651_584, 4_278_190_080, "L186"),
                ],
                samples,
                (samples as f64 * fps) as u32,
            );
            format!("hvc1.1.6.{token}.B0")
        }
        _ => {
            let samples = width.saturating_mul(height);
            let token = pick_level(
                &[
                    (665_856, 19_975_168, "04M"),
                    (1_065_024, 31_950_336, "05M"),
                    (2_359_296, 70_778_880, "08M"),
                    (2_359_296, 141_557_760, "09M"),
                    (8_912_896, 267_386_880, "12M"),
                    (8_912_896, 534_773_760, "13M"),
                    (8_912_896, 1_069_547_520, "14M"),
                    (35_651_584, 1_069_547_520, "16M"),
                    (35_651_584, 2_139_095_040, "17M"),
                    (35_651_584, 4_278_190_080, "18M"),
                ],
                samples,
                (samples as f64 * fps) as u32,
            );
            format!("av01.0.{token}.08")
        }
    }
}

fn pick_level(levels: &[(u32, u32, &str)], frame: u32, rate: u32) -> String {
    levels
        .iter()
        .find(|(max_frame, max_rate, _)| frame <= *max_frame && rate <= *max_rate)
        .map(|(_, _, token)| (*token).to_string())
        .unwrap_or_else(|| {
            levels
                .last()
                .map(|(_, _, token)| (*token).to_string())
                .unwrap_or_else(|| "3e".to_string())
        })
}

fn output_size(width: u32, height: u32, target: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    let short = width.min(height).max(1);
    let factor = long as f64 / short as f64;
    let mut larger = (target as f64 * factor).round() as u32;
    if !larger.is_multiple_of(2) {
        larger = larger.saturating_sub(1);
    }
    if height > width {
        (target, larger.max(2))
    } else {
        (larger.max(2), target)
    }
}

fn video_encoder(accel: &str, codec: &str) -> &'static str {
    match (accel, codec) {
        ("nvenc", "hevc") => "hevc_nvenc",
        ("nvenc", "av1") => "av1_nvenc",
        ("nvenc", _) => "h264_nvenc",
        ("qsv" | "quicksync", "hevc") => "hevc_qsv",
        ("qsv" | "quicksync", "av1") => "av1_qsv",
        ("qsv" | "quicksync", _) => "h264_qsv",
        ("vaapi", "hevc") => "hevc_vaapi",
        ("vaapi", "av1") => "av1_vaapi",
        ("vaapi", _) => "h264_vaapi",
        (_, "hevc") => "libx265",
        (_, "av1") => "libsvtav1",
        _ => "libx264",
    }
}

fn video_probe(path: &Path) -> Option<(u32, u32, f64)> {
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut parts = text.trim().split(',');
    let width = parts.next()?.parse().ok()?;
    let height = parts.next()?.parse().ok()?;
    let rate = parts.next().unwrap_or("30/1");
    let fps = if let Some((num, den)) = rate.split_once('/') {
        let num: f64 = num.parse().ok()?;
        let den: f64 = den.parse().unwrap_or(1.0);
        if den == 0.0 {
            30.0
        } else {
            num / den
        }
    } else {
        rate.parse().unwrap_or(30.0)
    };
    Some((
        width,
        height,
        if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            30.0
        },
    ))
}

async fn hls_master(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Response, ApiError> {
    let asset = asset_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("asset"))?;
    if !can_view_asset(
        &state.pool,
        auth.user.id,
        id,
        auth.link.as_ref().map(|link| link.id),
    )
    .await
    .map_err(crate::error::db)?
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    let config = state.config().await;
    if !dto::bool_at(&config, &["ffmpeg", "realtime", "enabled"], false) {
        return Err(ApiError::bad_request(
            "Real-time transcoding is not enabled",
        ));
    }
    let (width, height, fps) = video_probe(Path::new(&asset.original_path))
        .ok_or_else(|| ApiError::not_found("Asset metadata is not yet ready for streaming"))?;
    let codecs = string_list(
        &config["ffmpeg"]["realtime"]["videoCodecs"],
        &["h264".into(), "hevc".into()],
    );
    let resolutions = number_list(
        &config["ffmpeg"]["realtime"]["resolutions"],
        &[480, 720, 1080],
    );
    let variants = selected_variants(width.min(height), &codecs, &resolutions);
    if variants.is_empty() {
        return Err(ApiError::not_found("No supported variants for this video"));
    }
    let session = Uuid::new_v4();
    streams().lock().expect("hls").insert(session, id);
    let mut body = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for index in variants {
        let (resolution, codec, bitrate) = HLS_VARIANTS[index];
        let (out_width, out_height) = output_size(width, height, resolution);
        let bandwidth = (bitrate as f64 * 1.35).round() as u64;
        let codecs = codec_string(codec, out_width, out_height, fps);
        body.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={bandwidth},RESOLUTION={out_width}x{out_height},CODECS=\"{codecs},mp4a.40.2\",VIDEO-RANGE=SDR,FRAME-RATE={fps:.3}\n{session}/{index}/playlist.m3u8\n"
        ));
    }
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "application/vnd.apple.mpegurl",
        )],
        body,
    )
        .into_response())
}

fn string_list(value: &Value, default: &[String]) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty())
        .unwrap_or_else(|| default.to_vec())
}

fn number_list(value: &Value, default: &[u32]) -> Vec<u32> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_u64().map(|number| number as u32))
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty())
        .unwrap_or_else(|| default.to_vec())
}

async fn hls_playlist(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, session, variant)): UrlPath<(Uuid, Uuid, u32)>,
) -> Result<Response, ApiError> {
    if streams().lock().expect("hls").get(&session) != Some(&id) {
        return Err(ApiError::not_found("stream"));
    }
    if !can_view_asset(
        &state.pool,
        auth.user.id,
        id,
        auth.link.as_ref().map(|link| link.id),
    )
    .await
    .map_err(crate::error::db)?
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    let asset = asset_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("asset"))?;
    let (source_width, source_height, _) =
        video_probe(Path::new(&asset.original_path)).unwrap_or((1280, 720, 30.0));
    let (resolution, codec, bitrate) = hls_variant(variant).unwrap_or(HLS_VARIANTS[2]);
    let (out_width, out_height) = output_size(source_width, source_height, resolution);
    let config = state.config().await;
    let encoder = video_encoder(dto::str_at(&config, &["ffmpeg", "accel"]).as_str(), codec);
    let bitrate = bitrate.to_string();
    let dir = hls_dir(&state, id).join(variant.to_string());
    let playlist = dir.join("index.m3u8");
    if !playlist.is_file() {
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let input = PathBuf::from(asset.original_path);
        let dir_clone = dir.clone();
        let scale = format!("scale={out_width}:{out_height}");
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&input)
                .args(["-vf", &scale, "-c:v", encoder, "-b:v", &bitrate])
                .args([
                    "-preset",
                    "ultrafast",
                    "-c:a",
                    "aac",
                    "-ac",
                    "2",
                    "-f",
                    "hls",
                    "-hls_time",
                    "2",
                    "-hls_list_size",
                    "0",
                    "-hls_segment_type",
                    "fmp4",
                    "-hls_fmp4_init_filename",
                    "init.mp4",
                    "-hls_playlist_type",
                    "vod",
                    "-hls_segment_filename",
                ])
                .arg(dir_clone.join("seg_%d.m4s"))
                .arg(dir_clone.join("index.m3u8"))
                .status()
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
        if !status.success() {
            return Err(ApiError::internal("ffmpeg could not build an HLS playlist"));
        }
    }
    let text = tokio::fs::read_to_string(&playlist)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let rewritten = text
        .lines()
        .map(|line| {
            if line.ends_with(".m4s") || line.ends_with(".mp4") || line.ends_with(".ts") {
                format!("/api/assets/{id}/video/stream/{session}/{variant}/{line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "application/vnd.apple.mpegurl",
        )],
        rewritten,
    )
        .into_response())
}

async fn hls_segment(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    UrlPath((id, session, variant, filename)): UrlPath<(Uuid, Uuid, u32, String)>,
) -> Result<Response, ApiError> {
    if streams().lock().expect("hls").get(&session) != Some(&id) {
        return Err(ApiError::not_found("stream"));
    }
    if !can_view_asset(&state.pool, auth.user.id, id, None)
        .await
        .map_err(crate::error::db)?
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    let Some(name) = safe_name(&filename) else {
        return Err(ApiError::bad_request("filename"));
    };
    if !name.ends_with(".m4s") && !name.ends_with(".mp4") && !name.ends_with(".ts") {
        return Err(ApiError::not_found("segment"));
    }
    serve_path(
        &hls_dir(&state, id).join(variant.to_string()).join(name),
        &headers,
        name,
        "private, max-age=86400",
    )
    .await
}

async fn hls_end(UrlPath((_id, session)): UrlPath<(Uuid, Uuid)>) -> StatusCode {
    streams().lock().expect("hls").remove(&session);
    StatusCode::NO_CONTENT
}

async fn collect_download(
    state: &AppState,
    auth: &AuthUser,
    body: &Value,
) -> Result<Vec<lightbox_db::AssetRecord>, ApiError> {
    let mut ids = ids_of(body, "assetIds");
    if let Some(album) = body["albumId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
    {
        ids.extend(
            album_asset_ids(&state.pool, album)
                .await
                .map_err(crate::error::db)?,
        );
    }
    visible(state, auth, &ids).await
}

async fn download_info(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.download")?;
    let assets = collect_download(&state, &auth, &body).await?;
    let total: i64 = assets.iter().filter_map(|asset| asset.file_size).sum();
    let ids: Vec<Uuid> = assets.iter().map(|asset| asset.id).collect();
    Ok(Json(json!({
        "totalSize": total,
        "archives": [{ "size": total, "assetIds": ids }],
    })))
}

async fn download_archive(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    auth.require("asset.download")?;
    let assets = collect_download(&state, &auth, &body).await?;
    let dir = std::env::temp_dir().join("lightbox-downloads");
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let path = dir.join(format!("{}.zip", Uuid::new_v4()));
    let files: Vec<(String, PathBuf)> = assets
        .iter()
        .map(|asset| {
            let clean: String = asset
                .original_file_name
                .chars()
                .map(|ch| {
                    if ch == '/' || ch == '\\' || ch == '\0' {
                        '_'
                    } else {
                        ch
                    }
                })
                .collect();
            (
                format!("{}_{clean}", asset.id),
                PathBuf::from(&asset.original_path),
            )
        })
        .collect();
    let archive = path.clone();
    tokio::task::spawn_blocking(move || write_zip(&archive, &files))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let name = body["archiveName"].as_str().unwrap_or("immich");
    let body = crate::files::temporary_body(&path).await?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/zip".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}.zip\""),
            ),
        ],
        body,
    )
        .into_response())
}

fn write_zip(path: &Path, files: &[(String, PathBuf)]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut writer = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, source) in files {
        writer
            .start_file(name, options)
            .map_err(|e| e.to_string())?;
        let mut input = std::fs::File::open(source).map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut writer).map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())?;
    Ok(())
}

async fn search_cities(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let cities = distinct_places(&state.pool, auth.user.id, "city")
        .await
        .map_err(crate::error::db)?;
    Ok(Json(json!(cities)))
}

async fn search_places(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"
        SELECT DISTINCT e.city, e.state, e.country
        FROM asset_exif e JOIN asset a ON a.id = e."assetId"
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL
        LIMIT 500
        "#,
    )
    .bind(auth.user.id)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(city, state_name, country)| json!({ "city": city, "state": state_name, "country": country }))
            .collect(),
    )))
}

async fn search_suggestions(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let term = query
        .get("query")
        .or_else(|| query.get("q"))
        .map(String::as_str)
        .unwrap_or("");
    let rows: Vec<String> = sqlx::query_scalar(
        r#"
        SELECT DISTINCT "originalFileName" FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND "originalFileName" ILIKE $2
        ORDER BY "originalFileName" LIMIT 20
        "#,
    )
    .bind(auth.user.id)
    .bind(format!("{term}%"))
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(json!(rows)))
}

async fn search_person(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("person.read")
        .or_else(|_| auth.require("asset.read"))?;
    let name = query
        .get("name")
        .map(|value| format!("%{value}%"))
        .unwrap_or_else(|| "%".into());
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        r#"SELECT "personGroupId", name FROM person WHERE "ownerId" = $1 AND name ILIKE $2 ORDER BY name LIMIT 50"#,
    )
    .bind(auth.user.id)
    .bind(name)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect(),
    )))
}

async fn search_random(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let limit = body["size"].as_i64().unwrap_or(1).clamp(1, 100);
    let ids = random_asset_ids(&state.pool, auth.user.id, limit)
        .await
        .map_err(crate::error::db)?;
    let assets = assets_by_ids(&state.pool, &ids)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(assets.iter().map(asset_value).collect())))
}

async fn search_large(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let min = body["minFileSize"].as_i64().unwrap_or(0);
    let rows: Vec<Uuid> = sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        JOIN asset_exif e ON e."assetId" = a.id
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL AND e."fileSizeInByte" >= $2
        ORDER BY e."fileSizeInByte" DESC
        LIMIT 100
        "#,
    )
    .bind(auth.user.id)
    .bind(min)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    let assets = assets_by_ids(&state.pool, &rows)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(assets.iter().map(asset_value).collect())))
}

async fn search_stats(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.statistics")?;
    let row: (i64,) = sqlx::query_as(
        r#"SELECT count(*)::bigint FROM asset WHERE "ownerId" = $1 AND "deletedAt" IS NULL"#,
    )
    .bind(auth.user.id)
    .fetch_one(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(json!({ "total": row.0 })))
}

async fn my_license(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    lightbox_db::metadata_value(&state.pool, auth.user.id, "license")
        .await
        .map_err(crate::error::db)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("license"))
}

async fn my_license_put(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let license_key = body["licenseKey"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("licenseKey is required"))?;
    let activation_key = body["activationKey"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("activationKey is required"))?;
    if !crate::license::user_license_valid(
        license_key,
        activation_key,
        state.settings.environment == "production",
    ) {
        return Err(ApiError::bad_request("Invalid license key"));
    }
    let stored = json!({
        "licenseKey": license_key,
        "activationKey": activation_key,
        "activatedAt": lightbox_db::iso(chrono::Utc::now()),
    });
    lightbox_db::set_metadata(&state.pool, auth.user.id, "license", stored.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(stored))
}

async fn my_license_delete(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    sqlx::query(r#"DELETE FROM user_metadata WHERE "userId" = $1 AND key = 'license'"#)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn onboarding_delete(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    sqlx::query(r#"DELETE FROM user_metadata WHERE "userId" = $1 AND key = 'onboarding'"#)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn profile_image(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Response, ApiError> {
    let user = lightbox_db::user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let path = user.profile_image_path.clone();
    if path.is_empty() {
        return Err(ApiError::not_found("profile image"));
    }
    let _ = auth;
    serve_path(
        Path::new(&path),
        &headers,
        "profile",
        "private, max-age=86400",
    )
    .await
}

async fn profile_redirect(
    state: State<AppState>,
    auth: AuthUser,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    Ok(crate::routes::upload_profile(state, auth, multipart)
        .await?
        .into_response())
}

async fn profile_redirect_delete(
    state: State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    lightbox_db::set_profile_image(&state.pool, auth.user.id, "")
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn memory_create(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let id = create_memory(
        &state.pool,
        auth.user.id,
        body["type"].as_str().unwrap_or("on_this_day"),
        body.get("data").cloned().unwrap_or_else(|| json!({})),
        &ids_of(&body, "assetIds"),
    )
    .await
    .map_err(crate::error::db)?;
    let memory = memory_by_id(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .unwrap_or(json!({ "id": id }));
    Ok((StatusCode::CREATED, Json(memory)))
}

async fn memory_stats(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let row: (i64,) = sqlx::query_as(
        r#"SELECT count(*)::bigint FROM memory WHERE "ownerId" = $1 AND "deletedAt" IS NULL"#,
    )
    .bind(auth.user.id)
    .fetch_one(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(json!({ "total": row.0 })))
}

pub(crate) async fn memory_get(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    memory_by_id(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("memory"))
}

pub(crate) async fn memory_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_memory(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("memory"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn memory_assets_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    memory_by_id(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("memory"))?;
    for asset_id in ids_of(&body, "ids") {
        sqlx::query(r#"INSERT INTO memory_asset ("memoriesId", "assetId") VALUES ($1, $2) ON CONFLICT DO NOTHING"#)
            .bind(id)
            .bind(asset_id)
            .execute(&state.pool)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn memory_assets_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    memory_by_id(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("memory"))?;
    sqlx::query(r#"DELETE FROM memory_asset WHERE "memoriesId" = $1 AND "assetId" = ANY($2)"#)
        .bind(id)
        .bind(ids_of(&body, "ids"))
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn stacks_list(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let ids = list_stack_ids(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let mut rows = Vec::new();
    for id in ids {
        let assets = stack_assets(&state.pool, id)
            .await
            .map_err(crate::error::db)?;
        rows.push(json!({ "id": id, "assets": assets }));
    }
    Ok(Json(Value::Array(rows)))
}

pub(crate) async fn stacks_delete_all(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    let ids = list_stack_ids(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    for id in ids {
        lightbox_db::delete_stack(&state.pool, id, auth.user.id)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn stack_get(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let assets = stack_assets(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    if assets.is_empty() {
        return Err(ApiError::not_found("stack"));
    }
    let _ = auth;
    Ok(Json(json!({ "id": id, "assets": assets })))
}

pub(crate) async fn stack_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    if let Some(primary) = body["primaryAssetId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
    {
        update_stack_primary(&state.pool, id, auth.user.id, primary)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn stack_remove_asset(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, asset_id)): UrlPath<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    unstack_asset(&state.pool, id, asset_id, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn tag_get(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let tags = lightbox_db::list_tags(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    tags.into_iter()
        .find(|tag| tag.id == id)
        .map(|tag| Json(dto::tag_json(&tag)))
        .ok_or_else(|| ApiError::not_found("tag"))
}

async fn tag_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let color = body
        .get("color")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let value = body
        .get("value")
        .or_else(|| body.get("name"))
        .and_then(|v| v.as_str());
    if let Some(value) = value {
        sqlx::query(r#"UPDATE tag SET value = $3, color = COALESCE($4, color) WHERE id = $1 AND "userId" = $2"#)
            .bind(id)
            .bind(auth.user.id)
            .bind(value)
            .bind(color)
            .execute(&state.pool)
            .await
            .map_err(crate::error::db)?;
    }
    tag_get(State(state), auth, UrlPath(id)).await
}

async fn tag_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_tag(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("tag"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn tag_assets_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let asset_ids = ids_of(&body, "ids");
    remove_tag_assets(&state.pool, id, &asset_ids)
        .await
        .map_err(crate::error::db)?;
    crate::routes::enqueue_asset_tagged(&state, auth.user.id, &asset_ids).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn tag_assets_put(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let asset_ids = ids_of(&body, "assetIds");
    for tag_id in ids_of(&body, "tagIds") {
        lightbox_db::tag_assets(&state.pool, tag_id, &asset_ids)
            .await
            .map_err(crate::error::db)?;
    }
    crate::routes::enqueue_asset_tagged(&state, auth.user.id, &asset_ids).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn album_markers(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::forbidden("missing permission"))?;
    let ids = album_asset_ids(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    let assets = assets_by_ids(&state.pool, &ids)
        .await
        .map_err(crate::error::db)?;
    let markers: Vec<Value> = assets
        .iter()
        .filter_map(|asset| {
            let lat = asset.latitude?;
            let lon = asset.longitude?;
            Some(json!({ "id": asset.id, "lat": lat, "lon": lon }))
        })
        .collect();
    Ok(Json(Value::Array(markers)))
}

async fn album_user_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, user_id)): UrlPath<(Uuid, Uuid)>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    if album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .as_deref()
        != Some("owner")
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    let role = body["role"].as_str().unwrap_or("editor");
    lightbox_db::add_album_user(&state.pool, id, user_id, role)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn album_user_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath((id, user_id)): UrlPath<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    if album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .as_deref()
        != Some("owner")
        && auth.user.id != user_id
    {
        return Err(ApiError::forbidden("missing permission"));
    }
    lightbox_db::remove_album_user(&state.pool, id, user_id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn albums_assets(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let asset_ids = ids_of(&body, "assetIds");
    for album_id in ids_of(&body, "albumIds") {
        let added = lightbox_db::add_album_assets(&state.pool, album_id, &asset_ids)
            .await
            .map_err(crate::error::db)?;
        crate::album_notify::assets_added(&state, auth.user.id, album_id, &added).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn library_statistics(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let (assets, usage) = library_stats(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(json!({ "photos": assets, "usage": usage })))
}

async fn library_validate(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let library = lightbox_db::library_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("library"))?;
    let import_paths: Vec<Value> = library
        .import_paths
        .iter()
        .map(|path| json!({ "path": path, "exists": Path::new(path).is_dir() }))
        .collect();
    Ok(Json(json!({ "importPaths": import_paths })))
}

async fn my_keys(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let keys = lightbox_db::list_api_keys(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(keys.iter().map(|key| json!({
        "id": key.id, "name": key.name, "permissions": key.permissions, "createdAt": iso(key.created_at),
    })).collect())))
}

pub(crate) async fn key_get(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let keys = lightbox_db::list_api_keys(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    keys.into_iter()
        .find(|key| key.id == id)
        .map(|key| Json(json!({ "id": key.id, "name": key.name, "permissions": key.permissions, "createdAt": iso(key.created_at) })))
        .ok_or_else(|| ApiError::not_found("api key"))
}

async fn key_rotate(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let secret = lightbox_db::random_token();
    let hash = lightbox_db::sha256_bytes(&secret);
    let updated = sqlx::query(r#"UPDATE api_key SET key = $3 WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(auth.user.id)
        .bind(hash.as_slice())
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::not_found("api key"));
    }
    Ok(Json(json!({ "secret": secret })))
}

pub(crate) async fn sessions_delete(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    let current = auth.session.as_ref().map(|row| row.id);
    let rows = lightbox_db::list_sessions(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    for row in rows {
        if Some(row.id) != current {
            lightbox_db::delete_session(&state.pool, row.id, auth.user.id)
                .await
                .map_err(crate::error::db)?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn session_put(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    sqlx::query(
        r#"UPDATE session SET "deviceType" = COALESCE($3, "deviceType"), "deviceOS" = COALESCE($4, "deviceOS") WHERE id = $1 AND "userId" = $2"#,
    )
    .bind(id)
    .bind(auth.user.id)
    .bind(body["deviceType"].as_str())
    .bind(body["deviceOS"].as_str())
    .execute(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn session_lock(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    sqlx::query(r#"UPDATE session SET "pinExpiresAt" = now() WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn shared_link_patch(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("sharedLink.update")?;
    sqlx::query(
        r#"
        UPDATE shared_link SET
            description = COALESCE($3, description),
            "allowUpload" = COALESCE($4, "allowUpload"),
            "allowDownload" = COALESCE($5, "allowDownload"),
            "showExif" = COALESCE($6, "showExif")
        WHERE id = $1 AND "userId" = $2
        "#,
    )
    .bind(id)
    .bind(auth.user.id)
    .bind(body["description"].as_str())
    .bind(body["allowUpload"].as_bool())
    .bind(body["allowDownload"].as_bool())
    .bind(body["showExif"].as_bool())
    .execute(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn shared_link_assets_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("sharedLink.update")?;
    sqlx::query(
        r#"DELETE FROM shared_link_asset WHERE "sharedLinkId" = $1 AND "assetId" = ANY($2)"#,
    )
    .bind(id)
    .bind(ids_of(&body, "assetIds"))
    .execute(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn shared_link_login(
    state: State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    body: Json<Value>,
) -> Result<Response, ApiError> {
    crate::routes::link_login(state, headers, auth, body).await
}

pub(crate) async fn person_create(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require("person.create")?;
    let group = lightbox_db::create_person_group(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    if let Some(name) = body["name"].as_str() {
        lightbox_db::update_person(
            &state.pool,
            auth.user.id,
            group,
            Some(name.to_string()),
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .map_err(crate::error::db)?;
    }
    let row = lightbox_db::person_by_id(&state.pool, auth.user.id, group)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("person"))?;
    Ok((
        StatusCode::CREATED,
        Json(crate::routes::person_response(&state.pool, auth.user.id, &row).await?),
    ))
}

pub(crate) async fn people_update(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("person.update")?;
    for id in ids_of(&body, "personIds") {
        lightbox_db::update_person(
            &state.pool,
            auth.user.id,
            id,
            body.get("name")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            None,
            body.get("isHidden").and_then(|v| v.as_bool()),
            body.get("isFavorite").and_then(|v| v.as_bool()),
            None,
            None,
        )
        .await
        .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn people_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("person.delete")?;
    for id in ids_of(&body, "ids") {
        sqlx::query(r#"DELETE FROM person WHERE "ownerId" = $1 AND "personGroupId" = $2"#)
            .bind(auth.user.id)
            .bind(id)
            .execute(&state.pool)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn people_merge(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("person.update")?;
    let ids = ids_of(&body, "ids");
    let Some((target, sources)) = ids.split_first() else {
        return Err(ApiError::bad_request("ids"));
    };
    lightbox_db::merge_people(&state.pool, auth.user.id, *target, sources)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn person_users(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let id = query
        .get("id")
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::bad_request("id"))?;
    let shares = person_shares(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    let users = lightbox_db::list_users(&state.pool)
        .await
        .map_err(crate::error::db)?;
    let mine: Vec<Value> = shares
        .into_iter()
        .filter(|(by, with, _)| *by == auth.user.id || *with == auth.user.id)
        .filter_map(|(by, with, role)| {
            let shared_by = users.iter().find(|user| user.id == by)?;
            let shared_with = users.iter().find(|user| user.id == with)?;
            Some(json!({
                "personId": id,
                "sharedById": by,
                "sharedWithId": with,
                "sharedBy": dto::user_public(shared_by),
                "sharedWith": dto::user_public(shared_with),
                "role": role,
            }))
        })
        .collect();
    Ok(Json(Value::Array(mine)))
}

async fn person_users_put(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let person = body["id"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::bad_request("id"))?;
    for user in ids_of(&body, "userIds") {
        share_person(&state.pool, person, auth.user.id, user)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn person_users_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let _ = auth;
    let person = body["id"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::bad_request("id"))?;
    for user in ids_of(&body, "userIds") {
        unshare_person(&state.pool, person, user)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn person_stats(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row: (i64,) = sqlx::query_as(
        r#"SELECT count(*)::bigint FROM asset_face WHERE "personGroupId" = $1 AND "deletedAt" IS NULL"#,
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await
    .map_err(crate::error::db)?;
    let _ = auth;
    Ok(Json(json!({ "assets": row.0 })))
}

pub(crate) async fn person_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("person.delete")?;
    sqlx::query(r#"DELETE FROM person WHERE "ownerId" = $1 AND "personGroupId" = $2"#)
        .bind(auth.user.id)
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn person_reassign(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require("person.update")?;
    let face = body["id"].as_str().and_then(|v| Uuid::parse_str(v).ok());
    sqlx::query(r#"UPDATE asset_face SET "personGroupId" = $1 WHERE id = COALESCE($2, id) AND "ownerId" = $3"#)
        .bind(id)
        .bind(face)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn plugins(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(Value::Array(
        list_plugins(&state.pool).await.map_err(crate::error::db)?,
    )))
}

async fn plugin_methods(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows: Vec<(Uuid, String, String)> =
        sqlx::query_as(r#"SELECT id, name, "pluginId"::text FROM plugin_method"#)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, name, plugin)| json!({ "id": id, "name": name, "pluginId": plugin }))
            .collect(),
    )))
}

async fn plugin_templates(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows: Vec<Value> = sqlx::query_scalar(r#"SELECT templates FROM plugin"#)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    Ok(Json(Value::Array(rows)))
}

async fn plugin_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    list_plugins(&state.pool)
        .await
        .map_err(crate::error::db)?
        .into_iter()
        .find(|row| row["id"] == json!(id))
        .map(Json)
        .ok_or_else(|| ApiError::not_found("plugin"))
}

async fn workflows(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(Value::Array(
        list_workflows(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn workflow_create(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let id = upsert_workflow(
        &state.pool,
        auth.user.id,
        None,
        body["trigger"].as_str().unwrap_or("AssetCreate"),
        body["name"].as_str().map(str::to_string),
        body["description"].as_str().map(str::to_string),
        body["enabled"].as_bool().unwrap_or(true),
    )
    .await
    .map_err(crate::error::db)?;
    save_workflow_steps(&state, id, &body).await?;
    workflow_one(State(state), auth, UrlPath(id))
        .await
        .map(|json| (StatusCode::CREATED, json))
}

async fn save_workflow_steps(state: &AppState, id: Uuid, body: &Value) -> Result<(), ApiError> {
    let Some(steps) = body["steps"].as_array() else {
        return Ok(());
    };
    if let Err(error) = lightbox_db::ensure_core_plugin(&state.pool).await {
        tracing::warn!(%error, "core workflow plugin was not seeded");
    }
    for step in steps {
        let method = step["method"].as_str().unwrap_or("");
        if lightbox_db::plugin_method_id(&state.pool, method)
            .await
            .map_err(crate::error::db)?
            .is_none()
        {
            return Err(ApiError::bad_request(format!(
                "unknown workflow method {method}"
            )));
        }
    }
    lightbox_db::replace_workflow_steps(&state.pool, id, steps)
        .await
        .map_err(crate::error::db)?;
    Ok(())
}

async fn workflow_triggers() -> Json<Value> {
    Json(json!([
        "AssetCreate",
        "AssetMetadataExtraction",
        "AssetOcrExtraction",
        "AssetTagged"
    ]))
}

async fn workflow_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    list_workflows(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .into_iter()
        .find(|row| row["id"] == json!(id))
        .map(Json)
        .ok_or_else(|| ApiError::not_found("workflow"))
}

async fn workflow_update(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    upsert_workflow(
        &state.pool,
        auth.user.id,
        Some(id),
        body["trigger"].as_str().unwrap_or("AssetCreate"),
        body["name"].as_str().map(str::to_string),
        body["description"].as_str().map(str::to_string),
        body["enabled"].as_bool().unwrap_or(true),
    )
    .await
    .map_err(crate::error::db)?;
    save_workflow_steps(&state, id, &body).await?;
    workflow_one(State(state), auth, UrlPath(id)).await
}

async fn workflow_delete_route(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_workflow(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("workflow"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn workflow_log_list(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let _ = auth;
    Ok(Json(Value::Array(
        workflow_logs(&state.pool, id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn workflow_share(UrlPath(id): UrlPath<Uuid>) -> Json<Value> {
    Json(json!({ "id": id, "shared": false }))
}

async fn template_options() -> Json<Value> {
    Json(json!({
        "dayOptions": ["d", "dd"],
        "hourOptions": ["h", "hh", "H", "HH"],
        "minuteOptions": ["m", "mm"],
        "monthOptions": ["M", "MM", "MMM", "MMMM"],
        "presetOptions": [
            "{{y}}/{{y}}-{{MM}}-{{dd}}/{{filename}}",
            "{{y}}/{{MM}}-{{dd}}/{{filename}}",
            "{{y}}/{{MMMM}}-{{dd}}/{{filename}}",
            "{{y}}/{{MM}}/{{filename}}",
            "{{y}}/{{MMM}}/{{filename}}",
            "{{y}}/{{MMMM}}/{{filename}}",
            "{{y}}/{{MM}}/{{dd}}/{{filename}}",
            "{{y}}/{{MMMM}}/{{dd}}/{{filename}}",
            "{{y}}-{{MM}}-{{dd}}/{{filename}}",
            "{{album}}/{{filename}}"
        ],
        "secondOptions": ["s", "ss", "SSS"],
        "weekOptions": ["W", "WW"],
        "yearOptions": ["y", "yy"]
    }))
}

async fn admin_onboarding_get(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(
        lightbox_db::system_metadata(&state.pool, "admin-onboarding")
            .await
            .map_err(crate::error::db)?
            .unwrap_or(json!({})),
    ))
}

async fn admin_onboarding_post(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    lightbox_db::set_system_metadata(&state.pool, "admin-onboarding", body.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(body))
}

async fn geo_state(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(
        lightbox_db::system_metadata(&state.pool, "reverse-geocoding-state")
            .await
            .map_err(crate::error::db)?
            .unwrap_or(json!({ "lastUpdate": null, "lastImportFileName": null })),
    ))
}

async fn version_state(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(
        lightbox_db::system_metadata(&state.pool, "version-check-state")
            .await
            .map_err(crate::error::db)?
            .unwrap_or(json!({ "checkedAt": null, "releaseVersion": null })),
    ))
}

async fn cluster_requests(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let rows: Vec<(Uuid, Uuid, Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        r#"SELECT id, "clusterGroupId", "userId", "createdAt" FROM cluster_group_request WHERE "userId" = $1"#,
    )
    .bind(auth.user.id)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, group, user, created)| {
                json!({
                    "id": id, "clusterGroupId": group, "userId": user, "createdAt": iso(created),
                })
            })
            .collect(),
    )))
}

async fn cluster_request_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    sqlx::query(r#"DELETE FROM cluster_group_request WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cluster_request_accept(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        r#"SELECT "clusterGroupId", "userId" FROM cluster_group_request WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(crate::error::db)?;
    let Some((group, user)) = row else {
        return Err(ApiError::not_found("request"));
    };
    if user != auth.user.id && !auth.user.is_admin {
        return Err(ApiError::forbidden("missing permission"));
    }
    sqlx::query(r#"UPDATE "user" SET "clusterGroupId" = $2 WHERE id = $1"#)
        .bind(user)
        .bind(group)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    sqlx::query(r#"DELETE FROM cluster_group_request WHERE id = $1"#)
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cluster_group_requests(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let _ = auth;
    let rows: Vec<(Uuid, Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        r#"SELECT id, "userId", "createdAt" FROM cluster_group_request WHERE "clusterGroupId" = $1"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await
    .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows.into_iter().map(|(id, user, created)| json!({ "id": id, "userId": user, "createdAt": iso(created) })).collect())))
}

async fn cluster_request_create(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let user = body["userId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .unwrap_or(auth.user.id);
    sqlx::query(r#"INSERT INTO cluster_group_request ("clusterGroupId", "userId") VALUES ($1, $2) ON CONFLICT DO NOTHING"#)
        .bind(id)
        .bind(user)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cluster_users(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    if auth.user.cluster_group_id != id && !auth.user.is_admin {
        return Err(ApiError::forbidden("missing permission"));
    }
    let users = lightbox_db::list_users(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        users
            .iter()
            .filter(|user| user.cluster_group_id == id)
            .map(dto::user_public)
            .collect(),
    )))
}

async fn cluster_leave(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if auth.user.cluster_group_id != id {
        return Err(ApiError::forbidden("missing permission"));
    }
    let new_group: Uuid =
        sqlx::query_scalar(r#"INSERT INTO cluster_group (name) VALUES (NULL) RETURNING id"#)
            .fetch_one(&state.pool)
            .await
            .map_err(crate::error::db)?;
    sqlx::query(r#"UPDATE "user" SET "clusterGroupId" = $2 WHERE id = $1"#)
        .bind(auth.user.id)
        .bind(new_group)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cluster_regenerate(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if auth.user.cluster_group_id != id && !auth.user.is_admin {
        return Err(ApiError::forbidden("missing permission"));
    }
    state.jobs.enqueue(lightbox_jobs::Job::new(
        lightbox_jobs::FACIAL_RECOGNITION,
        "RegeneratePeople",
    ));
    Ok(StatusCode::NO_CONTENT)
}

async fn queues(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let mut map = serde_json::Map::new();
    for (name, stats) in state.jobs.all_stats() {
        map.insert(
            name.to_string(),
            serde_json::to_value(stats).unwrap_or(json!({})),
        );
    }
    Ok(Json(Value::Object(map)))
}

pub(crate) async fn queue_jobs(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(name): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(Value::Array(state.jobs.failed_jobs(&name))))
}

async fn passkeys(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(Value::Array(
        list_passkeys(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?,
    )))
}

async fn passkey_one(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    list_passkeys(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .into_iter()
        .find(|row| row["id"] == json!(id))
        .map(Json)
        .ok_or_else(|| ApiError::not_found("passkey"))
}

async fn passkey_rename(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let name = body["name"].as_str().unwrap_or("");
    if lightbox_db::rename_passkey(&state.pool, id, auth.user.id, name)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("passkey"));
    }
    passkey_one(State(state), auth, UrlPath(id)).await
}

async fn passkey_delete(
    State(state): State<AppState>,
    auth: AuthUser,
    UrlPath(id): UrlPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_passkey(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("passkey"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn passkey_reg_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    if auth.session.is_none() {
        return Err(ApiError::bad_request(
            "this endpoint can only be used with a session token",
        ));
    }
    let config = state.config().await;
    let rp = passkey_party(&config, &headers)?;
    let exclude = lightbox_db::passkey_credential_ids(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let challenge = passkey_challenge();
    lightbox_db::save_challenge(
        &state.pool,
        "PasskeyRegistration",
        &challenge,
        Some(auth.user.id),
    )
    .await
    .map_err(crate::error::db)?;
    Ok(Json(crate::webauthn::registration_options(
        &rp,
        &auth.user.id.to_string(),
        &auth.user.email,
        &auth.user.name,
        &challenge,
        &exclude,
    )))
}

async fn passkey_reg_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    if auth.session.is_none() {
        return Err(ApiError::bad_request(
            "this endpoint can only be used with a session token",
        ));
    }
    let config = state.config().await;
    let rp = passkey_party(&config, &headers)?;
    let credential = body.get("response").cloned().unwrap_or(json!({}));
    let challenge =
        crate::webauthn::client_challenge(&credential).map_err(ApiError::bad_request)?;
    let consumed = lightbox_db::take_challenge(&state.pool, &challenge)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::bad_request("challenge expired"))?;
    if consumed.0 != "PasskeyRegistration" || consumed.1 != Some(auth.user.id) {
        return Err(ApiError::bad_request("challenge expired"));
    }
    let created = crate::webauthn::verify_registration(&rp, &challenge, &credential)
        .map_err(ApiError::bad_request)?;
    if lightbox_db::passkey_by_credential(&state.pool, &created.credential_id)
        .await
        .map_err(crate::error::db)?
        .is_some()
    {
        return Err(ApiError::bad_request("passkey is already registered"));
    }
    let (device_type, device_os, _) = crate::auth::device(&headers);
    let fallback = [device_type, device_os]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" on ");
    let name = body["name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or(if fallback.is_empty() {
            "Passkey"
        } else {
            &fallback
        })
        .to_string();
    let id = lightbox_db::insert_passkey(
        &state.pool,
        auth.user.id,
        Some(name),
        &created.credential_id,
        &created.public_key,
        created.counter as i64,
        &created.transports,
        created.backed_up,
        &created.device_type,
    )
    .await
    .map_err(crate::error::db)?;
    passkey_one(State(state), auth, UrlPath(id)).await
}

async fn passkey_auth_start(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let config = state.config().await;
    let rp = passkey_party(&config, &headers)?;
    let challenge = passkey_challenge();
    lightbox_db::save_challenge(&state.pool, "PasskeyAuthentication", &challenge, None)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(crate::webauthn::authentication_options(
        &rp, &challenge,
    )))
}

async fn passkey_auth_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let config = state.config().await;
    let rp = passkey_party(&config, &headers)?;
    let credential = body.get("response").cloned().unwrap_or(json!({}));
    let challenge =
        crate::webauthn::client_challenge(&credential).map_err(|_| ApiError::unauthorized())?;
    let consumed = lightbox_db::take_challenge(&state.pool, &challenge)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(ApiError::unauthorized)?;
    if consumed.0 != "PasskeyAuthentication" {
        return Err(ApiError::unauthorized());
    }
    let credential_id = credential["id"].as_str().unwrap_or("");
    let Some((id, user_id, public_key, counter)) =
        lightbox_db::passkey_by_credential(&state.pool, credential_id)
            .await
            .map_err(crate::error::db)?
    else {
        return Err(ApiError::unauthorized());
    };
    if let Some(handle) = credential["response"]["userHandle"].as_str() {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(handle)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        if text != user_id.to_string() {
            return Err(ApiError::unauthorized());
        }
    }
    let next = crate::webauthn::verify_authentication(
        &rp,
        &challenge,
        &public_key,
        u32::try_from(counter).unwrap_or(u32::MAX),
        &credential,
    )
    .map_err(|_| ApiError::unauthorized())?;
    lightbox_db::touch_passkey(&state.pool, id, next as i64)
        .await
        .map_err(crate::error::db)?;
    let user = lightbox_db::user_by_id(&state.pool, user_id)
        .await
        .map_err(crate::error::db)?
        .filter(|user| user.deleted_at.is_none() && user.status != "deleted")
        .ok_or_else(ApiError::unauthorized)?;
    crate::routes::session_response(&state, &headers, &user, "passkey", None, None).await
}

fn passkey_challenge() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(lightbox_db::random_bytes(32))
}

fn passkey_party(
    config: &Value,
    headers: &HeaderMap,
) -> Result<crate::webauthn::RelyingParty, ApiError> {
    if !dto::bool_at(config, &["passkey", "enabled"], false) {
        return Err(ApiError::bad_request("passkeys are disabled"));
    }
    let origin = headers
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if origin.is_empty() {
        return Ok(crate::webauthn::RelyingParty {
            id: crate::webauthn::MOBILE_RP_ID.into(),
            origins: crate::webauthn::mobile_origins(),
        });
    }
    let url = url::Url::parse(origin).map_err(|_| ApiError::bad_request("origin is invalid"))?;
    let hostname = url.host_str().unwrap_or("").to_string();
    let domain = dto::str_at(config, &["passkey", "domain"]);
    if domain.is_empty() {
        return Ok(crate::webauthn::RelyingParty {
            id: hostname,
            origins: vec![origin.to_string()],
        });
    }
    let configured =
        url::Url::parse(&domain).map_err(|_| ApiError::bad_request("passkey domain"))?;
    let rp_id = configured.host_str().unwrap_or("").to_string();
    let additional: Vec<String> = config["passkey"]["additionalDomains"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect();
    let trusted = hostname == rp_id || additional.iter().any(|value| value == origin);
    if !trusted {
        return Err(ApiError::bad_request("origin is not trusted"));
    }
    Ok(crate::webauthn::RelyingParty {
        id: rp_id,
        origins: vec![origin.to_string()],
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_api_router_builds() {
        let _ = crate::routes::api_router();
    }

    #[test]
    fn the_hls_ladder_follows_the_v3_4_2_variant_list() {
        let codecs = vec!["h264".to_string(), "hevc".to_string()];
        let resolutions = vec![480, 720, 1080];
        assert_eq!(
            super::selected_variants(800, &codecs, &resolutions),
            vec![1, 2, 4, 5]
        );
        assert_eq!(
            super::selected_variants(100, &codecs, &resolutions),
            vec![1, 2]
        );
        assert_eq!(super::codec_string("h264", 1280, 720, 30.0), "avc1.64001f");
        assert_eq!(super::output_size(1920, 1080, 720), (1280, 720));
    }
}
