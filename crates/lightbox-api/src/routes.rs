use std::collections::HashMap;
use std::path::PathBuf;

use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post, put};
use axum::Json;
use axum::Router;
use bytes::Bytes;
use futures_util::TryStreamExt;
use lightbox_db::{
    add_album_assets, add_album_user, add_quota_usage, add_shared_link_assets, admin_exists,
    album_asset_ids, album_by_id, album_role, album_statistics, album_users, asset_by_id,
    asset_file_path, asset_file_paths, assets_by_ids, b64url, can_view_asset, checkpoints,
    create_album, create_api_key, create_library, create_partner, create_session,
    create_shared_link, create_stack, create_user, delete_album, delete_api_key, delete_assets,
    delete_checkpoints, delete_library, delete_partner, delete_session, delete_session_by_token,
    delete_shared_link, delete_stack, delete_system_metadata, delete_user, find_checksum,
    hash_password, insert_asset, iso, library_by_id, list_albums, list_api_keys, list_libraries,
    list_memories, list_partners, list_people, list_sessions, list_shared_links,
    list_shared_people, list_tags, list_users, lock_exif, map_markers, memory_assets, merge_people,
    metadata_value, people_for_assets, person_by_id, random_bytes, random_token,
    remove_album_assets, remove_album_user, restore_assets, reverse_geocode, search_assets,
    session_by_id, set_metadata, set_password, set_pin, set_pin_expires, set_profile_image,
    set_sync_reset, set_system_metadata, sha256_bytes, share_cookie, shared_link_asset_ids,
    shared_link_by_id, smart_search, sync_assets_cursor, sync_deletes_cursor, sync_json_cursor,
    system_metadata, tag_assets, tags_for_assets, timeline_bucket, timeline_buckets, trash_assets,
    update_album, update_api_key, update_asset_fields, update_library, update_memory,
    update_partner, update_person, update_user_profile, upsert_checkpoint, upsert_tag,
    usage_totals, user_by_email, user_by_id, user_by_oauth, user_count, verify_password,
    version_history, AssetSearch, AssetWrite, NewAsset, NewSession, NewUser, TimelineFilter,
};
use lightbox_jobs::{Job, ALL_QUEUES};
use lightbox_media::{
    decode_checksum, encoded_video_path, extension_of, formats, kind_of, preview_path, profile_dir,
    sanitize_filename, thumbnail_path, upload_path,
};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::auth::{self, AuthUser};
use crate::dto::{self, AssetView};
use crate::error::ApiError;
use crate::files::{self, serve_path};
use crate::state::AppState;

pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/server/ping", get(ping))
        .route("/server/version", get(version))
        .route("/server/about", get(about))
        .route("/server/features", get(features))
        .route("/server/config", get(server_config))
        .route("/server/statistics", get(statistics))
        .route("/server/media-types", get(media_types))
        .route("/server/storage", get(storage))
        .route("/server/version-history", get(versions))
        .route("/server/apk-links", get(apk_links))
        .route(
            "/server/license",
            get(get_license).put(put_license).delete(delete_license),
        )
        .route("/server/version-check", get(version_check))
        .route("/public/config", get(public_config))
        .route("/system-config", get(get_system).put(put_system))
        .route("/system-config/defaults", get(system_defaults))
        .route("/auth/login", post(login))
        .route("/auth/admin-sign-up", post(signup))
        .route("/auth/logout", post(logout))
        .route("/auth/validateToken", post(validate_token))
        .route("/auth/change-password", post(change_password))
        .route("/auth/status", get(auth_status))
        .route(
            "/auth/pin-code",
            post(set_pin_code).put(change_pin).delete(clear_pin),
        )
        .route("/auth/session/lock", post(lock_session))
        .route("/auth/session/unlock", post(unlock_session))
        .route(
            "/sessions",
            get(list_session)
                .post(create_session_route)
                .delete(crate::extra::sessions_delete),
        )
        .route(
            "/sessions/{id}",
            put(crate::extra::session_put).delete(delete_session_route),
        )
        .route("/api-keys", get(list_keys).post(create_key))
        .route(
            "/api-keys/{id}",
            get(crate::extra::key_get)
                .put(update_key)
                .delete(delete_key),
        )
        .route("/users", get(list_user))
        .route("/users/me", get(me).put(update_me))
        .route("/users/me/preferences", get(get_prefs).put(put_prefs))
        .route(
            "/users/me/onboarding",
            get(get_onboarding)
                .put(put_onboarding)
                .delete(crate::extra::onboarding_delete),
        )
        .route(
            "/users/me/profile-image",
            post(upload_profile).delete(delete_profile),
        )
        .route("/users/{id}", get(get_user))
        .route(
            "/admin/users",
            get(crate::extra::admin_users).post(admin_create_user),
        )
        .route(
            "/admin/users/{id}",
            get(admin_get_user)
                .put(admin_update_user)
                .delete(admin_delete_user),
        )
        .route(
            "/assets",
            post(upload).put(update_assets).delete(delete_asset_route),
        )
        .route("/assets/statistics", get(asset_stats))
        .route("/assets/bulk-upload-check", post(bulk_check))
        .route(
            "/assets/{id}",
            get(get_asset)
                .put(update_one)
                .patch(update_one)
                .delete(delete_one),
        )
        .route("/assets/{id}/original", get(original))
        .route("/assets/{id}/thumbnail", get(thumbnail))
        .route("/assets/{id}/video/playback", get(playback))
        .route("/timeline/buckets", get(buckets))
        .route("/timeline/bucket", get(bucket))
        .route("/albums", get(albums).post(create_album_route))
        .route("/albums/statistics", get(album_stats))
        .route(
            "/albums/{id}",
            get(get_album)
                .put(update_album_route)
                .patch(update_album_route)
                .delete(delete_album_route),
        )
        .route("/albums/{id}/assets", put(album_add).delete(album_remove))
        .route(
            "/albums/{id}/users",
            put(album_add_users).delete(album_remove_user),
        )
        .route("/partners", get(partners).post(create_partner_route))
        .route(
            "/partners/{id}",
            post(create_partner_deprecated)
                .put(update_partner_route)
                .delete(delete_partner_route),
        )
        .route(
            "/people",
            get(people)
                .post(crate::extra::person_create)
                .put(crate::extra::people_update)
                .delete(crate::extra::people_delete),
        )
        .route(
            "/people/{id}",
            get(get_person)
                .put(update_person_route)
                .delete(crate::extra::person_delete),
        )
        .route("/people/{id}/merge", post(merge_person_route))
        .route("/people/{id}/thumbnail", get(person_thumb))
        .route("/search/metadata", post(search_metadata))
        .route("/search/smart", post(search_smart))
        .route("/search/explore", get(search_explore))
        .route("/map/markers", get(markers))
        .route("/map/reverse-geocode", get(geocode))
        .route("/memories", get(memories).post(crate::extra::memory_create))
        .route(
            "/memories/{id}",
            get(crate::extra::memory_get)
                .put(update_memory_route)
                .delete(crate::extra::memory_delete),
        )
        .route("/shared-links", get(links).post(create_link))
        .route("/shared-links/me", get(link_me))
        .route("/shared-links/me/login", post(link_login))
        .route(
            "/shared-links/{id}",
            get(get_link)
                .patch(crate::extra::shared_link_patch)
                .delete(delete_link),
        )
        .route(
            "/shared-links/{id}/assets",
            put(link_assets).delete(crate::extra::shared_link_assets_delete),
        )
        .route("/sync/stream", post(sync_stream))
        .route(
            "/sync/ack",
            get(sync_ack_get)
                .post(sync_ack_post)
                .delete(sync_ack_delete),
        )
        .route("/jobs", get(jobs).post(run_job))
        .route("/jobs/{name}", put(job_command))
        .route("/queues/{name}", get(queue_get).put(queue_put))
        .route(
            "/queues/{name}/jobs",
            get(crate::extra::queue_jobs).delete(queue_clear),
        )
        .route("/libraries", get(libraries).post(create_library_route))
        .route(
            "/libraries/{id}",
            get(get_library)
                .put(update_library_route)
                .delete(delete_library_route),
        )
        .route("/libraries/{id}/scan", post(scan_library))
        .route("/tags", get(tags).post(create_tag).put(upsert_tags))
        .route(
            "/tags/{id}/assets",
            put(tag_add).delete(crate::extra::tag_assets_delete),
        )
        .route(
            "/stacks",
            get(crate::extra::stacks_list)
                .post(create_stack_route)
                .delete(crate::extra::stacks_delete_all),
        )
        .route(
            "/stacks/{id}",
            get(crate::extra::stack_get)
                .put(crate::extra::stack_put)
                .delete(delete_stack_route),
        )
        .route("/trash/empty", post(empty_trash))
        .route("/trash/restore", post(restore_trash))
        .route("/trash/restore/assets", post(restore_trash))
        .route("/oauth/authorize", post(oauth_authorize))
        .route("/oauth/callback", post(oauth_callback))
        .route("/oauth/mobile-redirect", get(oauth_mobile))
        .route("/oauth/link", post(oauth_link))
        .route("/oauth/unlink", post(oauth_unlink))
        .route("/oauth/backchannel-logout", post(oauth_backchannel))
        .route("/system-metadata/{key}", get(get_meta).put(put_meta))
        .merge(crate::extra::router())
        .fallback(api_missing)
}

pub async fn well_known() -> Json<Value> {
    Json(json!({ "api": { "endpoint": "/api" } }))
}

pub async fn webauthn(State(state): State<AppState>) -> Response {
    let config = state.config().await;
    let enabled = dto::bool_at(&config, &["passkey", "enabled"], false);
    let domain = dto::str_at(&config, &["passkey", "domain"]);
    if !enabled || domain.is_empty() {
        return ApiError::not_found("passkeys are disabled").into_response();
    }
    let mut origins = Vec::new();
    for value in std::iter::once(domain).chain(
        config["passkey"]["additionalDomains"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.as_str().map(str::to_string)),
    ) {
        if let Ok(url) = url::Url::parse(&value) {
            origins.push(url.origin().ascii_serialization());
        }
    }
    Json(json!({ "origins": origins })).into_response()
}

pub async fn favicon() -> StatusCode {
    StatusCode::NO_CONTENT
}

pub async fn spa_fallback(
    State(state): State<AppState>,
    request: axum::extract::Request,
) -> Response {
    files::spa(&state, request).await
}

async fn api_missing(request: axum::extract::Request) -> Response {
    tracing::debug!(path = request.uri().path(), "unhandled api route");
    ApiError::not_found(request.uri().path()).into_response()
}

async fn ping() -> Json<Value> {
    Json(json!({ "res": "pong" }))
}

fn version_body() -> Value {
    json!({ "major": 3, "minor": 4, "patch": 2, "prerelease": null, "featureLevel": 2 })
}

async fn version() -> Json<Value> {
    Json(version_body())
}

async fn about(State(state): State<AppState>) -> Json<Value> {
    let licensed = system_metadata(&state.pool, "license")
        .await
        .ok()
        .flatten()
        .is_some_and(|value| {
            value
                .get("licenseKey")
                .and_then(|key| key.as_str())
                .is_some()
        });
    Json(json!({
        "version": "3.4.2",
        "versionUrl": "https://github.com/immich-app/immich/releases/tag/v3.4.2",
        "licensed": licensed,
        "repository": "lightbox",
        "sourceRef": "v3.4.2",
        "ffmpeg": lightbox_media::tool_version("ffmpeg", &["-version"]),
        "exiftool": lightbox_media::tool_version("exiftool", &["-ver"]),
    }))
}

async fn features(State(state): State<AppState>) -> Json<Value> {
    let config = state.config().await;
    Json(json!({
        "smartSearch": dto::bool_at(&config, &["machineLearning", "enabled"], true) && dto::bool_at(&config, &["machineLearning", "clip", "enabled"], true),
        "duplicateDetection": dto::bool_at(&config, &["machineLearning", "duplicateDetection", "enabled"], true),
        "configFile": false,
        "facialRecognition": dto::bool_at(&config, &["machineLearning", "facialRecognition", "enabled"], true),
        "map": dto::bool_at(&config, &["map", "enabled"], true),
        "backups": dto::bool_at(&config, &["backup", "beta"], false),
        "trash": dto::bool_at(&config, &["trash", "enabled"], true),
        "reverseGeocoding": dto::bool_at(&config, &["reverseGeocoding", "enabled"], true),
        "importFaces": dto::bool_at(&config, &["metadata", "faces", "import"], false),
        "oauth": dto::bool_at(&config, &["oauth", "enabled"], false),
        "oauthAutoLaunch": dto::bool_at(&config, &["oauth", "autoLaunch"], false),
        "passwordLogin": dto::bool_at(&config, &["passwordLogin", "enabled"], true),
        "sidecar": true,
        "search": true,
        "email": dto::bool_at(&config, &["notifications", "smtp", "enabled"], false),
        "ocr": dto::bool_at(&config, &["machineLearning", "ocr", "enabled"], true),
        "passkey": dto::bool_at(&config, &["passkey", "enabled"], false),
        "realtimeTranscoding": dto::bool_at(&config, &["ffmpeg", "realtime", "enabled"], false),
    }))
}

async fn server_config(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let config = state.config().await;
    let onboarded = system_metadata(&state.pool, "admin-onboarding")
        .await
        .map_err(crate::error::db)?
        .unwrap_or(json!({}));
    let initialized = admin_exists(&state.pool).await.map_err(crate::error::db)?;
    Ok(Json(json!({
        "oauthButtonText": dto::str_at(&config, &["oauth", "buttonText"]),
        "loginPageMessage": dto::str_at(&config, &["server", "loginPageMessage"]),
        "trashDays": dto::i64_at(&config, &["trash", "days"], 30),
        "userDeleteDelay": dto::i64_at(&config, &["user", "deleteDelay"], 7),
        "isInitialized": initialized,
        "isOnboarded": onboarded.get("isOnboarded").and_then(|v| v.as_bool()).unwrap_or(false),
        "externalDomain": dto::str_at(&config, &["server", "externalDomain"]),
        "publicUsers": dto::bool_at(&config, &["server", "publicUsers"], true),
        "oauthAccountManagementUrl": dto::str_at(&config, &["oauth", "accountManagementUrl"]),
        "mapDarkStyleUrl": dto::str_at(&config, &["map", "darkStyle"]),
        "mapLightStyleUrl": dto::str_at(&config, &["map", "lightStyle"]),
        "maintenanceMode": state.maintenance.status()["active"].as_bool().unwrap_or(false),
        "minFaces": dto::i64_at(&config, &["machineLearning", "facialRecognition", "minFaces"], 3),
    })))
}

async fn public_config(State(state): State<AppState>) -> Json<Value> {
    Json(dto::public_config(&state.config().await))
}

async fn system_defaults(State(state): State<AppState>) -> Json<Value> {
    Json(dto::default_system_config(&state.settings.ml_url))
}

async fn get_system(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(state.config().await))
}

async fn put_system(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    set_system_metadata(&state.pool, "system-config", body)
        .await
        .map_err(crate::error::db)?;
    let config = state.config().await;
    let _ = state.hub.broadcast("on_config_update", &config).await;
    Ok(Json(config))
}

async fn statistics(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    usage_body(&state, None).await
}

async fn asset_stats(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.statistics")?;
    usage_body(&state, Some(auth.user.id)).await
}

async fn usage_body(state: &AppState, owner: Option<Uuid>) -> Result<Json<Value>, ApiError> {
    let rows = usage_totals(&state.pool, owner)
        .await
        .map_err(crate::error::db)?;
    let photos = rows.iter().map(|row| row.photos).sum::<i64>();
    let videos = rows.iter().map(|row| row.videos).sum::<i64>();
    let usage = rows.iter().map(|row| row.usage).sum::<i64>();
    Ok(Json(json!({
        "photos": photos,
        "videos": videos,
        "usage": usage,
        "usagePhotos": rows.iter().map(|row| row.usage_photos).sum::<i64>(),
        "usageVideos": rows.iter().map(|row| row.usage_videos).sum::<i64>(),
        "usageByUser": rows.iter().map(|row| json!({
            "userId": row.user_id,
            "userName": row.user_name,
            "photos": row.photos,
            "videos": row.videos,
            "usage": row.usage,
            "usagePhotos": row.usage_photos,
            "usageVideos": row.usage_videos,
            "quotaSizeInBytes": row.quota_size_in_bytes,
        })).collect::<Vec<_>>(),
    })))
}

async fn media_types() -> Json<Value> {
    Json(json!({
        "image": formats::IMAGE,
        "video": formats::VIDEO,
        "sidecar": formats::SIDECAR,
    }))
}

async fn storage(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let (total, used, free) = disk_space(&state.settings.media_location);
    let pct = if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) * 100.0
    };
    Ok(Json(json!({
        "diskSize": human(total),
        "diskUse": human(used),
        "diskAvailable": human(free),
        "diskSizeRaw": total,
        "diskUseRaw": used,
        "diskAvailableRaw": free,
        "diskUsagePercentage": pct,
    })))
}

async fn versions(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows = version_history(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, created, version)| {
                json!({
                    "id": id, "createdAt": iso(created), "version": version,
                })
            })
            .collect(),
    )))
}

async fn apk_links() -> Json<Value> {
    Json(json!({
        "arm64v8a": "https://github.com/immich-app/immich/releases/download/v3.4.2/app-arm64-v8a-release.apk",
        "armeabiv7a": "https://github.com/immich-app/immich/releases/download/v3.4.2/app-armeabi-v7a-release.apk",
        "universal": "https://github.com/immich-app/immich/releases/download/v3.4.2/app-release.apk",
        "x86_64": "https://github.com/immich-app/immich/releases/download/v3.4.2/app-x86_64-release.apk",
    }))
}

async fn get_license(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    system_metadata(&state.pool, "license")
        .await
        .map_err(crate::error::db)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("license"))
}

async fn put_license(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let license_key = text(&body, "licenseKey")?;
    let activation_key = text(&body, "activationKey")?;
    if !crate::license::server_license_valid(
        &license_key,
        &activation_key,
        state.settings.environment == "production",
    ) {
        return Err(ApiError::bad_request("Invalid license key"));
    }
    let stored = json!({
        "licenseKey": license_key,
        "activationKey": activation_key,
        "activatedAt": iso(chrono::Utc::now()),
    });
    set_system_metadata(&state.pool, "license", stored.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(stored))
}

async fn delete_license(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    delete_system_metadata(&state.pool, "license")
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn version_check(State(state): State<AppState>) -> Json<Value> {
    Json(refresh_version(&state.pool, &state.config().await).await)
}

pub(crate) async fn refresh_version(pool: &sqlx::PgPool, config: &Value) -> Value {
    if !dto::bool_at(config, &["newVersionCheck", "enabled"], true) {
        return version_status(None);
    }
    let cached = system_metadata(pool, "server.versionCheck")
        .await
        .ok()
        .flatten();
    if let Some(cached) = cached.as_ref() {
        if let Some(checked) = cached["checkedAt"].as_str() {
            if let Ok(when) = chrono::DateTime::parse_from_rfc3339(checked) {
                if chrono::Utc::now().signed_duration_since(when).num_seconds() < 50 {
                    return version_status(Some(cached));
                }
            }
        }
    }
    let channel = dto::str_at(config, &["newVersionCheck", "channel"]);
    let url = if channel == "releaseCandidate" {
        "https://version.immich.cloud/version?channel=rc"
    } else {
        "https://version.immich.cloud/version?channel=stable"
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok();
    if let Some(client) = client {
        if let Ok(response) = client.get(url).send().await {
            if let Ok(body) = response.json::<Value>().await {
                let release = body["version"].as_str().unwrap_or("").to_string();
                if !release.is_empty() {
                    let meta = json!({
                        "checkedAt": iso(chrono::Utc::now()),
                        "releaseVersion": release,
                    });
                    let _ = set_system_metadata(pool, "server.versionCheck", meta.clone()).await;
                    return version_status(Some(&meta));
                }
            }
        }
    }
    version_status(cached.as_ref())
}

fn version_status(meta: Option<&Value>) -> Value {
    let release = meta
        .and_then(|item| item["releaseVersion"].as_str())
        .unwrap_or("v3.4.2");
    let checked = meta
        .and_then(|item| item["checkedAt"].as_str())
        .unwrap_or("");
    json!({
        "isAvailable": release_is_newer(release),
        "checkedAt": if checked.is_empty() { Value::Null } else { json!(checked) },
        "serverVersion": version_body(),
        "releaseVersion": semver_json(release),
        "type": release_diff(release),
    })
}

pub(crate) fn release_is_newer(release: &str) -> bool {
    semver_parts(release)
        .map(|parts| parts > (3, 4, 2))
        .unwrap_or(false)
}

fn semver_parts(release: &str) -> Option<(u64, u64, u64)> {
    let text = release.trim().trim_start_matches('v');
    let numbers = text.split('-').next().unwrap_or(text);
    let mut parts = numbers.split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
    ))
}

fn semver_json(release: &str) -> Value {
    let (major, minor, patch) = semver_parts(release).unwrap_or((3, 4, 2));
    let pre = release
        .trim()
        .trim_start_matches('v')
        .split_once('-')
        .map(|(_, pre)| pre);
    json!({
        "major": major,
        "minor": minor,
        "patch": patch,
        "prerelease": pre,
    })
}

fn release_diff(release: &str) -> Value {
    let Some((major, minor, patch)) = semver_parts(release) else {
        return Value::Null;
    };
    if (major, minor, patch) <= (3, 4, 2) {
        return Value::Null;
    }
    let kind = if major > 3 {
        "major"
    } else if minor > 4 {
        "minor"
    } else {
        "patch"
    };
    json!(kind)
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let email = body["email"].as_str().unwrap_or("");
    let password = body["password"].as_str().unwrap_or("");
    let user = user_by_email(&state.pool, email)
        .await
        .map_err(crate::error::db)?;
    let hash = user.as_ref().and_then(|user| user.password.as_deref());
    if !verify_password(password, hash) {
        return Err(ApiError::unauthorized());
    }
    let user = user.ok_or_else(ApiError::unauthorized)?;
    if user.password.is_none() {
        return Err(ApiError::unauthorized());
    }
    session_response(&state, &headers, &user, "password", None, None).await
}

async fn signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    if !state.settings.allow_setup || admin_exists(&state.pool).await.map_err(crate::error::db)? {
        return Err(ApiError::bad_request("setup is closed"));
    }
    let email = text(&body, "email")?;
    let password = text(&body, "password")?;
    let name = text(&body, "name").unwrap_or_else(|_| email.clone());
    let user = create_user(
        &state.pool,
        NewUser {
            email,
            password_hash: Some(
                hash_password(&password).map_err(|e| ApiError::internal(e.to_string()))?,
            ),
            name,
            is_admin: true,
            should_change_password: false,
            oauth_id: None,
            storage_label: None,
            quota_size_in_bytes: None,
        },
    )
    .await
    .map_err(crate::error::db)?;
    let mailed = user.email.clone();
    let greeted = user.name.clone();
    let config = state.config().await;
    let (text_body, html) = crate::mail::welcome(&config, &greeted, &mailed, Some(&password));
    crate::mail::spawn_configured(
        config,
        mailed.clone(),
        "Welcome to Immich".to_string(),
        text_body,
        html,
    );
    session_response(&state, &headers, &user, "password", None, None).await
}

pub(crate) async fn session_response(
    state: &AppState,
    headers: &HeaderMap,
    user: &lightbox_db::UserRecord,
    auth_type: &str,
    oauth_sid: Option<&str>,
    oauth_token: Option<&str>,
) -> Result<Response, ApiError> {
    let token = random_token();
    let (device_type, device_os, app_version) = auth::device(headers);
    let session = create_session(
        state.pool(),
        NewSession {
            user_id: user.id,
            token_hash: sha256_bytes(&token).to_vec(),
            device_type,
            device_os,
            app_version,
        },
    )
    .await
    .map_err(crate::error::db)?;
    if oauth_sid.is_some() || oauth_token.is_some() {
        lightbox_db::set_session_oauth(&state.pool, session.id, oauth_sid, oauth_token)
            .await
            .map_err(crate::error::db)?;
    }
    let onboarded = metadata_value(&state.pool, user.id, "onboarding")
        .await
        .map_err(crate::error::db)?;
    let body = json!({
        "accessToken": token,
        "userId": user.id,
        "userEmail": user.email,
        "name": user.name,
        "profileImagePath": user.profile_image_path,
        "isAdmin": user.is_admin,
        "shouldChangePassword": user.should_change_password,
        "isOnboarded": onboarded.as_ref().and_then(|v| v.get("isOnboarded")).and_then(|v| v.as_bool()).unwrap_or(false),
    });
    let cookies = auth::auth_cookies(&token, auth_type, auth::is_https(headers));
    Ok((cookies, Json(body)).into_response())
}

trait PoolExt {
    fn pool(&self) -> &sqlx::PgPool;
}
impl PoolExt for AppState {
    fn pool(&self) -> &sqlx::PgPool {
        &self.pool
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let cookies = auth::cookie_map(&headers);
    let token = headers
        .get("x-immich-session-token")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| cookies.get("immich_access_token").cloned());
    if let Some(token) = token {
        delete_session_by_token(&state.pool, &sha256_bytes(&token))
            .await
            .map_err(crate::error::db)?;
    }
    let cookies = auth::clear_auth_cookies(auth::is_https(&headers));
    Ok((
        cookies,
        Json(json!({"successful": true, "redirectUri": "/auth/login?autoLaunch=0"})),
    )
        .into_response())
}

async fn validate_token(auth: AuthUser) -> Json<Value> {
    Json(json!({ "authStatus": true, "user": dto::user_admin(&auth.user) }))
}

async fn change_password(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let current = body["password"].as_str().unwrap_or("");
    let new_password = body["newPassword"].as_str().unwrap_or("");
    if new_password.len() < 8 || !verify_password(current, auth.user.password.as_deref()) {
        return Err(ApiError::bad_request("password change rejected"));
    }
    let hash = hash_password(new_password).map_err(|e| ApiError::internal(e.to_string()))?;
    set_password(&state.pool, auth.user.id, &hash)
        .await
        .map_err(crate::error::db)?;
    if body["invalidateSessions"].as_bool().unwrap_or(false) {
        let current = auth.session.as_ref().map(|session| session.id);
        for session in list_sessions(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?
        {
            if Some(session.id) != current {
                let _ = delete_session(&state.pool, session.id, auth.user.id).await;
            }
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn auth_status(auth: AuthUser) -> Json<Value> {
    let pin_expires = auth
        .session
        .as_ref()
        .and_then(|session| session.pin_expires_at);
    let elevated =
        auth.user.pin_code.is_none() || pin_expires.is_some_and(|time| time > chrono::Utc::now());
    Json(json!({
        "pinCode": auth.user.pin_code.is_some(),
        "password": auth.user.password.is_some(),
        "isElevated": elevated,
        "expiresAt": auth.session.as_ref().and_then(|s| s.expires_at).map(iso),
        "pinExpiresAt": pin_expires.map(iso),
    }))
}

async fn set_pin_code(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let pin = text(&body, "pinCode")?;
    if pin.len() != 6 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::bad_request("pin must be 6 digits"));
    }
    let hash = hash_password(&pin).map_err(|e| ApiError::internal(e.to_string()))?;
    set_pin(&state.pool, auth.user.id, Some(&hash))
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_pin(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let stored = auth
        .user
        .pin_code
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("no pin"))?;
    let current = body["pinCode"]
        .as_str()
        .or(body["password"].as_str())
        .unwrap_or("");
    if !pin_matches(current, stored) && !verify_password(current, auth.user.password.as_deref()) {
        return Err(ApiError::bad_request("pin change rejected"));
    }
    let pin = text(&body, "newPinCode")?;
    let hash = hash_password(&pin).map_err(|e| ApiError::internal(e.to_string()))?;
    set_pin(&state.pool, auth.user.id, Some(&hash))
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_pin(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let password = body["password"].as_str().unwrap_or("");
    if !verify_password(password, auth.user.password.as_deref()) {
        return Err(ApiError::bad_request("password rejected"));
    }
    set_pin(&state.pool, auth.user.id, None)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

fn pin_matches(pin: &str, stored: &str) -> bool {
    if stored.starts_with("$2") {
        verify_password(pin, Some(stored))
    } else {
        stored == pin
    }
}

async fn lock_session(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    let session = auth
        .session
        .as_ref()
        .ok_or_else(|| ApiError::bad_request("session required"))?;
    set_pin_expires(&state.pool, session.id, Some(chrono::Utc::now()))
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlock_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let session = auth
        .session
        .as_ref()
        .ok_or_else(|| ApiError::bad_request("session required"))?;
    let stored = auth
        .user
        .pin_code
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("no pin"))?;
    let pin = body["pinCode"].as_str().unwrap_or("");
    if !pin_matches(pin, stored) {
        return Err(ApiError::bad_request("pin rejected"));
    }
    set_pin_expires(
        &state.pool,
        session.id,
        Some(chrono::Utc::now() + chrono::Duration::minutes(15)),
    )
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

fn session_json(
    session: &lightbox_db::SessionRow,
    current: Option<Uuid>,
    token: Option<&str>,
) -> Value {
    let mut body = json!({
        "id": session.id,
        "createdAt": iso(session.created_at),
        "updatedAt": iso(session.updated_at),
        "expiresAt": session.expires_at.map(iso),
        "current": Some(session.id) == current,
        "deviceType": session.device_type,
        "deviceOS": session.device_os,
        "appVersion": session.app_version,
        "isPendingSyncReset": session.is_pending_sync_reset,
    });
    if let Some(token) = token {
        body["token"] = json!(token);
    }
    body
}

async fn list_session(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("auth.session.read")
        .or_else(|_| auth.require("all"))?;
    if auth.permissions.is_some() && !auth.allows("all") && !auth.allows("auth.session.read") {
        return Err(ApiError::forbidden("missing permission"));
    }
    let current = auth.session.as_ref().map(|session| session.id);
    let rows = list_sessions(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.iter()
            .map(|session| session_json(session, current, None))
            .collect(),
    )))
}

async fn create_session_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("all")?;
    let token = random_token();
    let (device_type, device_os, app_version) = auth::device(&headers);
    let session = create_session(
        &state.pool,
        NewSession {
            user_id: auth.user.id,
            token_hash: sha256_bytes(&token).to_vec(),
            device_type,
            device_os,
            app_version,
        },
    )
    .await
    .map_err(crate::error::db)?;
    Ok(Json(session_json(
        &session,
        auth.session.as_ref().map(|s| s.id),
        Some(&token),
    )))
}

async fn delete_session_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_session(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("session"));
    }
    Ok(StatusCode::NO_CONTENT)
}

fn key_json(key: &lightbox_db::ApiKeyRow, secret: Option<&str>) -> Value {
    let mut body = json!({
        "id": key.id,
        "name": key.name,
        "permissions": key.permissions,
        "createdAt": iso(key.created_at),
        "updatedAt": iso(key.updated_at),
    });
    if let Some(secret) = secret {
        body["secret"] = json!(secret);
        body["apiKey"] = json!({ "id": key.id, "name": key.name, "permissions": key.permissions });
    }
    body
}

async fn list_keys(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require("apiKey.read")?;
    let rows = list_api_keys(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.iter().map(|key| key_json(key, None)).collect(),
    )))
}

async fn create_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require("apiKey.create")?;
    let name = text(&body, "name")?;
    let permissions = strings(&body["permissions"]);
    if permissions.is_empty() {
        return Err(ApiError::bad_request("permissions required"));
    }
    let secret = random_token();
    let key = create_api_key(
        &state.pool,
        auth.user.id,
        &name,
        &sha256_bytes(&secret),
        &permissions,
    )
    .await
    .map_err(crate::error::db)?;
    Ok((StatusCode::CREATED, Json(key_json(&key, Some(&secret)))))
}

async fn update_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("apiKey.update")?;
    let permissions = if body.get("permissions").is_some() {
        Some(strings(&body["permissions"]))
    } else {
        None
    };
    update_api_key(
        &state.pool,
        id,
        auth.user.id,
        body.get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        permissions,
    )
    .await
    .map_err(crate::error::db)?;
    let key = lightbox_db::api_key_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("api key"))?;
    Ok(Json(key_json(&key, None)))
}

async fn delete_key(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require("apiKey.delete")?;
    if delete_api_key(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("api key"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn me(auth: AuthUser) -> Json<Value> {
    Json(dto::user_admin(&auth.user))
}

async fn list_user(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require("user.read")?;
    let config = state.config().await;
    let users = if auth.user.is_admin || dto::bool_at(&config, &["server", "publicUsers"], true) {
        list_users(&state.pool).await.map_err(crate::error::db)?
    } else {
        vec![auth.user.clone()]
    };
    Ok(Json(Value::Array(
        users.iter().map(dto::user_public).collect(),
    )))
}

async fn get_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    if auth.user.id != id && !auth.user.is_admin {
        return Err(ApiError::forbidden("missing permission"));
    }
    let user = user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(if auth.user.is_admin {
        dto::user_admin(&user)
    } else {
        dto::user_public(&user)
    }))
}

async fn update_me(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    update_user_profile(
        &state.pool,
        auth.user.id,
        body.get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("email")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("avatarColor")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        None,
        None,
        None,
        None,
    )
    .await
    .map_err(crate::error::db)?;
    let user = user_by_id(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .expect("user");
    Ok(Json(dto::user_admin(&user)))
}

async fn admin_create_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_admin()?;
    let email = text(&body, "email")?;
    let password = text(&body, "password")?;
    let password_plain = password.clone();
    let name = body["name"].as_str().unwrap_or(&email).to_string();
    let user = create_user(
        &state.pool,
        NewUser {
            email,
            password_hash: Some(
                hash_password(&password).map_err(|e| ApiError::internal(e.to_string()))?,
            ),
            name,
            is_admin: body["isAdmin"].as_bool().unwrap_or(false),
            should_change_password: body["shouldChangePassword"].as_bool().unwrap_or(true),
            oauth_id: None,
            storage_label: body
                .get("storageLabel")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            quota_size_in_bytes: body.get("quotaSizeInBytes").and_then(|v| v.as_i64()),
        },
    )
    .await
    .map_err(crate::error::db)?;
    let mailed = user.email.clone();
    let greeted = user.name.clone();
    let config = state.config().await;
    let (text_body, html) = crate::mail::welcome(&config, &greeted, &mailed, Some(&password_plain));
    crate::mail::spawn_configured(
        config,
        mailed.clone(),
        "Welcome to Immich".to_string(),
        text_body,
        html,
    );
    Ok((StatusCode::CREATED, Json(dto::user_admin(&user))))
}

async fn admin_get_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let user = user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(dto::user_admin(&user)))
}

async fn admin_update_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let storage = if body.get("storageLabel").is_some() {
        Some(
            body.get("storageLabel")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        )
    } else {
        None
    };
    let quota = if body.get("quotaSizeInBytes").is_some() {
        Some(body["quotaSizeInBytes"].as_i64())
    } else {
        None
    };
    update_user_profile(
        &state.pool,
        id,
        body.get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("email")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        None,
        storage,
        quota,
        body.get("isAdmin").and_then(|v| v.as_bool()),
        body.get("shouldChangePassword").and_then(|v| v.as_bool()),
    )
    .await
    .map_err(crate::error::db)?;
    if let Some(password) = body.get("password").and_then(|v| v.as_str()) {
        let hash = hash_password(password).map_err(|e| ApiError::internal(e.to_string()))?;
        set_password(&state.pool, id, &hash)
            .await
            .map_err(crate::error::db)?;
    }
    let user = user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(dto::user_admin(&user)))
}

async fn admin_delete_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    if id == auth.user.id {
        return Err(ApiError::bad_request("cannot delete the current admin"));
    }
    delete_user(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    let _ = state
        .hub
        .broadcast("on_user_delete", &json!({"id": id}))
        .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_prefs(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        metadata_value(&state.pool, auth.user.id, "preferences")
            .await
            .map_err(crate::error::db)?
            .unwrap_or(json!({})),
    ))
}

async fn put_prefs(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    set_metadata(&state.pool, auth.user.id, "preferences", body.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(body))
}

async fn get_onboarding(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        metadata_value(&state.pool, auth.user.id, "onboarding")
            .await
            .map_err(crate::error::db)?
            .unwrap_or(json!({"isOnboarded": false})),
    ))
}

async fn put_onboarding(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    set_metadata(&state.pool, auth.user.id, "onboarding", body.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(body))
}

pub(crate) async fn upload_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let dir = profile_dir(&state.settings.media_location, &auth.user.id.to_string());
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let mut written = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        let name = field.file_name().unwrap_or("profile.jpg").to_string();
        let ext = extension_of(&name);
        let path = dir.join(format!("profile{ext}"));
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(e.to_string()))?;
        tokio::fs::write(&path, &bytes)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        written = Some(path);
    }
    let path = written.ok_or_else(|| ApiError::bad_request("file required"))?;
    set_profile_image(&state.pool, auth.user.id, &path.to_string_lossy())
        .await
        .map_err(crate::error::db)?;
    let user = user_by_id(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .expect("user");
    Ok(Json(dto::user_admin(&user)))
}

async fn delete_profile(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    set_profile_image(&state.pool, auth.user.id, "")
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    mut multipart: Multipart,
) -> Result<Response, ApiError> {
    if let Some(link) = auth.link.as_ref() {
        if !link.allow_upload || !auth.link_unlocked {
            return Err(ApiError::forbidden("upload is not allowed"));
        }
    } else {
        auth.require("asset.upload")?;
    }
    let mut form = HashMap::new();
    let mut file_name = String::from("asset");
    let mut incoming: Option<(PathBuf, [u8; 20], u64)> = None;
    let mut sidecar_temp: Option<PathBuf> = None;
    let incoming_dir = state
        .settings
        .media_location
        .join("upload")
        .join(".incoming");
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "assetData" || name == "sidecarData" {
            let original = field.file_name().unwrap_or("asset").to_string();
            let dest = incoming_dir.join(Uuid::new_v4().to_string());
            let (checksum, size) = stream_to_file(field, &dest).await?;
            if name == "assetData" {
                file_name = sanitize_filename(&original);
                incoming = Some((dest, checksum, size));
            } else {
                sidecar_temp = Some(dest);
            }
        } else {
            let text = field.text().await.unwrap_or_default();
            form.insert(name, text);
        }
    }
    let (temp, checksum, size) =
        incoming.ok_or_else(|| ApiError::bad_request("assetData is required"))?;
    if let Some(header) = headers
        .get("x-immich-checksum")
        .and_then(|v| v.to_str().ok())
    {
        if decode_checksum(header).as_deref() != Some(checksum.as_slice()) {
            let _ = tokio::fs::remove_file(&temp).await;
            if let Some(side) = sidecar_temp {
                let _ = tokio::fs::remove_file(side).await;
            }
            return Err(ApiError::bad_request("checksum does not match"));
        }
    }
    let user = user_by_id(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(ApiError::unauthorized)?;
    if let Some(limit) = user.quota_size_in_bytes {
        if user.quota_usage_in_bytes.saturating_add(size as i64) > limit {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(ApiError::bad_request("quota exceeded"));
        }
    }
    if let Some((id, _)) = find_checksum(&state.pool, auth.user.id, &checksum, None)
        .await
        .map_err(crate::error::db)?
    {
        let _ = tokio::fs::remove_file(&temp).await;
        if let Some(side) = sidecar_temp {
            let _ = tokio::fs::remove_file(side).await;
        }
        return Ok((
            StatusCode::OK,
            Json(json!({"id": id, "status": "duplicate"})),
        )
            .into_response());
    }
    let id = Uuid::new_v4();
    let ext = extension_of(&file_name);
    let path = upload_path(
        &state.settings.media_location,
        &auth.user.id.to_string(),
        &id.to_string(),
        &ext,
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
    }
    tokio::fs::rename(&temp, &path)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let now = chrono::Utc::now();
    let created =
        dto::parse_time(form.get("fileCreatedAt").map(String::as_str).unwrap_or("")).unwrap_or(now);
    let modified = dto::parse_time(form.get("fileModifiedAt").map(String::as_str).unwrap_or(""))
        .unwrap_or(created);
    let visibility = form
        .get("visibility")
        .map(|v| v.to_ascii_lowercase())
        .unwrap_or_else(|| "timeline".into());
    let kind = kind_of(&file_name);
    let written = insert_asset(
        &state.pool,
        NewAsset {
            id,
            owner_id: auth.user.id,
            asset_type: kind.as_db().to_string(),
            original_path: path.to_string_lossy().to_string(),
            file_created_at: created,
            file_modified_at: modified,
            local_date_time: created,
            is_favorite: form.get("isFavorite").is_some_and(|v| v == "true"),
            duration: form.get("duration").and_then(|v| v.parse().ok()),
            checksum: checksum.to_vec(),
            original_file_name: file_name,
            visibility,
            library_id: None,
            is_external: false,
            live_photo_video_id: form
                .get("livePhotoVideoId")
                .and_then(|v| Uuid::parse_str(v).ok()),
        },
    )
    .await
    .map_err(crate::error::db)?;
    match written {
        AssetWrite::Duplicate { id, .. } => {
            let _ = tokio::fs::remove_file(path).await;
            Ok((
                StatusCode::OK,
                Json(json!({"id": id, "status": "duplicate"})),
            )
                .into_response())
        }
        AssetWrite::Created(id) => {
            add_quota_usage(&state.pool, auth.user.id, size as i64)
                .await
                .map_err(crate::error::db)?;
            if let Some(sidecar) = sidecar_temp {
                let side = path.with_extension("xmp");
                let _ = tokio::fs::rename(&sidecar, &side).await;
                let _ = lightbox_db::upsert_asset_file(
                    &state.pool,
                    id,
                    "sidecar",
                    &side.to_string_lossy(),
                    false,
                )
                .await;
            }
            state
                .jobs
                .enqueue(Job::new(lightbox_jobs::METADATA, "AssetExtractMetadata").asset(id));
            if let Ok(workflows) =
                lightbox_db::workflows_for_trigger(&state.pool, auth.user.id, "AssetCreate").await
            {
                for workflow_id in workflows {
                    state.jobs.enqueue(
                        Job::new(lightbox_jobs::WORKFLOW, "WorkflowAssetTrigger")
                            .asset(id)
                            .with_data(
                                json!({"workflowId": workflow_id, "trigger": "AssetCreate"}),
                            ),
                    );
                }
            }
            let _ = state
                .hub
                .emit_user(
                    &auth.user.id.to_string(),
                    "on_upload_success",
                    &json!({"id": id, "ownerId": auth.user.id}),
                )
                .await;
            Ok((
                StatusCode::CREATED,
                Json(json!({"id": id, "status": "created"})),
            )
                .into_response())
        }
    }
}

async fn bulk_check(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.upload")?;
    let mut results = Vec::new();
    for item in body["assets"].as_array().cloned().unwrap_or_default() {
        let id = item["id"].as_str().unwrap_or("").to_string();
        let checksum = item["checksum"].as_str().and_then(decode_checksum);
        let Some(checksum) = checksum else {
            results.push(json!({"id": id, "action": "reject", "reason": "unsupported-format"}));
            continue;
        };
        match find_checksum(&state.pool, auth.user.id, &checksum, None).await.map_err(crate::error::db)? {
            Some((asset_id, trashed)) => results.push(json!({
                "id": id, "action": "reject", "reason": "duplicate", "assetId": asset_id, "isTrashed": trashed,
            })),
            None => results.push(json!({"id": id, "action": "accept"})),
        }
    }
    Ok(Json(json!({"results": results})))
}

async fn get_asset(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    load_visible(&state, &auth, id).await?;
    let assets = assets_json(&state, &[id], auth.link.is_none(), show_exif(&auth)).await?;
    assets
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::not_found("asset"))
        .map(Json)
}

async fn update_assets(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.update")?;
    Ok(Json(Value::Array(
        apply_update(&state, &auth, &uuids(&body["ids"]), &body).await?,
    )))
}

async fn update_one(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.update")?;
    let mut items = apply_update(&state, &auth, &[id], &body).await?;
    items
        .pop()
        .map(Json)
        .ok_or_else(|| ApiError::not_found("asset"))
}

async fn apply_update(
    state: &AppState,
    auth: &AuthUser,
    ids: &[Uuid],
    body: &Value,
) -> Result<Vec<Value>, ApiError> {
    if let Some(rating) = body.get("rating") {
        if rating.as_i64() == Some(0) {
            return Err(ApiError::bad_request("rating 0 is invalid"));
        }
    }
    let lat = body.get("latitude").and_then(|v| v.as_f64());
    let lon = body.get("longitude").and_then(|v| v.as_f64());
    if lat.is_some() != lon.is_some()
        && !(body.get("latitude").is_some_and(|v| v.is_null())
            && body.get("longitude").is_some_and(|v| v.is_null()))
    {
        return Err(ApiError::bad_request(
            "latitude and longitude are set together",
        ));
    }
    let mut locks = Vec::new();
    if body.get("description").is_some() {
        locks.push("description".to_string());
    }
    if body.get("dateTimeOriginal").is_some() {
        locks.push("dateTimeOriginal".to_string());
    }
    if body.get("latitude").is_some() {
        locks.push("latitude".to_string());
        locks.push("longitude".to_string());
    }
    if body.get("rating").is_some() {
        locks.push("rating".to_string());
    }
    if body.get("timeZone").is_some() {
        locks.push("timeZone".to_string());
    }
    let mut results = Vec::new();
    for id in ids {
        if asset_by_id(&state.pool, *id)
            .await
            .map_err(crate::error::db)?
            .is_none_or(|asset| asset.owner_id != auth.user.id)
        {
            results.push(json!({"id": id, "success": false, "error": "no_permission"}));
            continue;
        }
        update_asset_fields(
            &state.pool,
            *id,
            body.get("isFavorite").and_then(|v| v.as_bool()),
            body.get("visibility")
                .and_then(|v| v.as_str())
                .map(|v| v.to_ascii_lowercase()),
            if body.get("livePhotoVideoId").is_some() {
                Some(
                    body["livePhotoVideoId"]
                        .as_str()
                        .and_then(|v| Uuid::parse_str(v).ok()),
                )
            } else {
                None
            },
            if body.get("duplicateId").is_some() {
                Some(
                    body["duplicateId"]
                        .as_str()
                        .and_then(|v| Uuid::parse_str(v).ok()),
                )
            } else {
                None
            },
            None,
        )
        .await
        .map_err(crate::error::db)?;
        if !locks.is_empty() {
            lock_exif(
                &state.pool,
                *id,
                body.get("description")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                body.get("dateTimeOriginal")
                    .and_then(|v| v.as_str())
                    .and_then(dto::parse_time),
                lat,
                lon,
                if body.get("rating").is_some() {
                    Some(body["rating"].as_i64().map(|n| n as i32))
                } else {
                    None
                },
                body.get("timeZone")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                &locks,
            )
            .await
            .map_err(crate::error::db)?;
        }
        let _ = state
            .hub
            .emit_user(
                &auth.user.id.to_string(),
                "on_asset_update",
                &json!({"id": id}),
            )
            .await;
        results.push(json!({"id": id, "success": true}));
    }
    Ok(results)
}

async fn delete_asset_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.delete")?;
    Ok(Json(Value::Array(
        remove_assets(
            &state,
            &auth,
            &uuids(&body["ids"]),
            body["force"].as_bool().unwrap_or(false),
        )
        .await?,
    )))
}

async fn delete_one(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.delete")?;
    remove_assets(
        &state,
        &auth,
        &[id],
        query.get("force").is_some_and(|v| v == "true"),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_assets(
    state: &AppState,
    auth: &AuthUser,
    ids: &[Uuid],
    force: bool,
) -> Result<Vec<Value>, ApiError> {
    let mut results = Vec::new();
    if force {
        for id in ids {
            let Some(asset) = asset_by_id(&state.pool, *id)
                .await
                .map_err(crate::error::db)?
            else {
                results.push(json!({"id": id, "success": false, "error": "not_found"}));
                continue;
            };
            if asset.owner_id != auth.user.id {
                results.push(json!({"id": id, "success": false, "error": "no_permission"}));
                continue;
            }
            for path in asset_file_paths(&state.pool, *id)
                .await
                .map_err(crate::error::db)?
            {
                let _ = std::fs::remove_file(path);
            }
            let _ = std::fs::remove_file(&asset.original_path);
            if let Some(size) = asset.file_size {
                let _ = add_quota_usage(&state.pool, auth.user.id, -size).await;
            }
            results.push(json!({"id": id, "success": true}));
        }
        let owned: Vec<Uuid> = ids.to_vec();
        let _ = delete_assets(&state.pool, auth.user.id, &owned)
            .await
            .map_err(crate::error::db)?;
    } else {
        let trashed = trash_assets(&state.pool, auth.user.id, ids)
            .await
            .map_err(crate::error::db)?;
        for id in ids {
            let ok = trashed.contains(id);
            if ok {
                let _ = state
                    .hub
                    .emit_user(
                        &auth.user.id.to_string(),
                        "on_asset_trash",
                        &json!({"id": id}),
                    )
                    .await;
            }
            results.push(json!({"id": id, "success": ok, "error": if ok { Value::Null } else { json!("not_found") }}));
        }
    }
    if force {
        let _ = state
            .hub
            .emit_user(
                &auth.user.id.to_string(),
                "on_asset_delete",
                &json!({"ids": ids}),
            )
            .await;
    }
    Ok(results)
}

async fn empty_trash(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    auth.require("asset.delete")?;
    let rows = lightbox_db::trashed_assets(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let ids: Vec<Uuid> = rows.iter().map(|(id, _)| *id).collect();
    remove_assets(&state, &auth, &ids, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_trash(
    State(state): State<AppState>,
    auth: AuthUser,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.update")?;
    let ids = body
        .as_ref()
        .map(|Json(body)| uuids(&body["ids"]))
        .unwrap_or_default();
    let ids = if ids.is_empty() {
        lightbox_db::trashed_assets(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else {
        ids
    };
    let restored = restore_assets(&state.pool, auth.user.id, &ids)
        .await
        .map_err(crate::error::db)?;
    for id in &restored {
        let _ = state
            .hub
            .emit_user(
                &auth.user.id.to_string(),
                "on_asset_restore",
                &json!({"id": id}),
            )
            .await;
    }
    Ok(Json(Value::Array(
        ids.into_iter()
            .map(|id| json!({"id": id, "success": restored.contains(&id)}))
            .collect(),
    )))
}

async fn original(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    serve_asset(&state, &auth, &headers, id, "original").await
}

async fn thumbnail(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let size = query.get("size").map(String::as_str).unwrap_or("thumbnail");
    if size == "original" {
        return serve_asset(&state, &auth, &headers, id, "original").await;
    }
    serve_asset(&state, &auth, &headers, id, size).await
}

async fn playback(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    serve_asset(&state, &auth, &headers, id, "video").await
}

async fn serve_asset(
    state: &AppState,
    auth: &AuthUser,
    headers: &HeaderMap,
    id: Uuid,
    kind: &str,
) -> Result<Response, ApiError> {
    let asset = load_visible(state, auth, id).await?;
    if let Some(link) = &auth.link {
        if (kind == "original" || kind == "video") && !link.allow_download {
            return Err(ApiError::forbidden("download is not allowed"));
        }
    } else if kind == "original" || kind == "video" {
        auth.require("asset.download")?;
    } else {
        auth.require("asset.view")
            .or_else(|_| auth.require("asset.read"))?;
    }
    let owner = asset.owner_id.to_string();
    let asset_id = asset.id.to_string();
    let path = match kind {
        "thumbnail" => asset_file_path(&state.pool, id, "thumbnail", false)
            .await
            .map_err(crate::error::db)?
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                thumbnail_path(&state.settings.media_location, &owner, &asset_id, false)
            }),
        "preview" => asset_file_path(&state.pool, id, "preview", false)
            .await
            .map_err(crate::error::db)?
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                preview_path(&state.settings.media_location, &owner, &asset_id, false)
            }),
        "fullsize" => {
            let generated = asset_file_path(&state.pool, id, "fullsize", false)
                .await
                .map_err(crate::error::db)?
                .map(PathBuf::from);
            if let Some(path) = generated {
                path
            } else {
                return Box::pin(serve_asset(state, auth, headers, id, "original")).await;
            }
        }
        "video" => asset_file_path(&state.pool, id, "encoded_video", false)
            .await
            .map_err(crate::error::db)?
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                encoded_video_path(&state.settings.media_location, &owner, &asset_id)
            }),
        _ => PathBuf::from(&asset.original_path),
    };
    let cache = if kind == "thumbnail" || kind == "preview" {
        "private, max-age=86400"
    } else {
        "private, no-cache"
    };
    if !path.is_file() && kind == "video" {
        return Box::pin(serve_asset(state, auth, headers, id, "original")).await;
    }
    serve_path(&path, headers, &asset.original_file_name, cache).await
}

async fn buckets(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let filter = timeline_filter(&auth, &query, None)?;
    let rows = timeline_buckets(&state.pool, &filter)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|row| json!({"timeBucket": row.bucket, "count": row.count}))
            .collect(),
    )))
}

async fn bucket(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let time = query
        .get("timeBucket")
        .and_then(|v| dto::parse_time(v))
        .ok_or_else(|| ApiError::bad_request("timeBucket required"))?;
    let filter = timeline_filter(&auth, &query, Some(time))?;
    let rows = timeline_bucket(&state.pool, &filter)
        .await
        .map_err(crate::error::db)?;
    let with_coords = flag(&query, "withCoordinates").unwrap_or(false);
    let with_stacked = flag(&query, "withStacked").unwrap_or(false);
    let mut body = json!({
        "id": rows.iter().map(|row| row.id.to_string()).collect::<Vec<_>>(),
        "ownerId": rows.iter().map(|row| row.owner_id.to_string()).collect::<Vec<_>>(),
        "ratio": rows.iter().map(|row| match (row.width, row.height) {
            (Some(w), Some(h)) if h > 0 => w as f64 / h as f64,
            _ => 1.0,
        }).collect::<Vec<_>>(),
        "isFavorite": rows.iter().map(|row| row.is_favorite).collect::<Vec<_>>(),
        "visibility": rows.iter().map(|row| row.visibility.clone()).collect::<Vec<_>>(),
        "isTrashed": rows.iter().map(|row| row.is_trashed).collect::<Vec<_>>(),
        "isImage": rows.iter().map(|row| row.is_image).collect::<Vec<_>>(),
        "thumbhash": rows.iter().map(|row| row.thumbhash.as_deref().map(lightbox_media::encode_b64)).collect::<Vec<_>>(),
        "createdAt": rows.iter().map(|row| iso(row.created_at)).collect::<Vec<_>>(),
        "fileCreatedAt": rows.iter().map(|row| iso(row.file_created_at)).collect::<Vec<_>>(),
        "localOffsetHours": rows.iter().map(|row| (row.local_date_time - row.file_created_at).num_minutes() as f64 / 60.0).collect::<Vec<_>>(),
        "duration": rows.iter().map(|row| row.duration).collect::<Vec<_>>(),
        "projectionType": rows.iter().map(|row| row.projection_type.clone()).collect::<Vec<_>>(),
        "livePhotoVideoId": rows.iter().map(|row| row.live_photo_video_id.map(|id| id.to_string())).collect::<Vec<_>>(),
    });
    if with_stacked {
        body["stack"] = Value::Array(
            rows.iter()
                .map(|row| match (row.stack_id, row.stack_count) {
                    (Some(id), Some(count)) => json!([id.to_string(), count.to_string()]),
                    _ => Value::Null,
                })
                .collect(),
        );
    }
    if with_coords {
        body["city"] = json!(rows.iter().map(|row| row.city.clone()).collect::<Vec<_>>());
        body["country"] = json!(rows
            .iter()
            .map(|row| row.country.clone())
            .collect::<Vec<_>>());
        body["latitude"] = json!(rows.iter().map(|row| row.latitude).collect::<Vec<_>>());
        body["longitude"] = json!(rows.iter().map(|row| row.longitude).collect::<Vec<_>>());
    }
    Ok(Json(body))
}

fn timeline_filter(
    auth: &AuthUser,
    query: &HashMap<String, String>,
    bucket: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<TimelineFilter, ApiError> {
    if auth.link.is_some()
        && query.get("albumId").is_none()
        && auth.link.as_ref().and_then(|link| link.album_id).is_none()
    {
        return Err(ApiError::forbidden("shared link timeline is album scoped"));
    }
    let album_id = query
        .get("albumId")
        .and_then(|v| Uuid::parse_str(v).ok())
        .or_else(|| auth.link.as_ref().and_then(|link| link.album_id));
    Ok(TimelineFilter {
        user_id: auth.user.id,
        owner_id: query.get("userId").and_then(|v| Uuid::parse_str(v).ok()),
        album_id,
        person_id: query.get("personId").and_then(|v| Uuid::parse_str(v).ok()),
        tag_id: query.get("tagId").and_then(|v| Uuid::parse_str(v).ok()),
        is_favorite: flag(query, "isFavorite"),
        trashed: flag(query, "isTrashed").unwrap_or(false),
        with_stacked: flag(query, "withStacked").unwrap_or(false),
        with_partners: flag(query, "withPartners").unwrap_or(false),
        order_desc: query
            .get("order")
            .map(|v| v.eq_ignore_ascii_case("desc"))
            .unwrap_or(true),
        order_by_created: query
            .get("orderBy")
            .is_some_and(|v| v.eq_ignore_ascii_case("createdAt")),
        visibility: query.get("visibility").map(|v| v.to_ascii_lowercase()),
        bucket,
        bbox: query.get("bbox").and_then(|value| {
            let parts: Vec<f64> = value
                .split(',')
                .filter_map(|part| part.parse().ok())
                .collect();
            (parts.len() == 4).then(|| (parts[0], parts[1], parts[2], parts[3]))
        }),
    })
}

async fn albums(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require("album.read")?;
    let rows = list_albums(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let mut out = Vec::new();
    for album in rows {
        out.push(album_body(&state, &album).await?);
    }
    Ok(Json(Value::Array(out)))
}

async fn album_body(state: &AppState, album: &lightbox_db::AlbumRow) -> Result<Value, ApiError> {
    let users = album_users(&state.pool, album.id)
        .await
        .map_err(crate::error::db)?;
    let mut members = Vec::new();
    for user in &users {
        if let Some(member) = user_by_id(&state.pool, user.user_id)
            .await
            .map_err(crate::error::db)?
        {
            members.push(member);
        }
    }
    Ok(dto::album_json(album, &users, &members))
}

async fn create_album_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require("album.create")?;
    let name = text(&body, "albumName")?;
    let description = body
        .get("description")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty());
    let id = create_album(
        &state.pool,
        auth.user.id,
        &name,
        description,
        &uuids(&body["assetIds"]),
    )
    .await
    .map_err(crate::error::db)?;
    let album = album_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .expect("album");
    Ok((StatusCode::CREATED, Json(album_body(&state, &album).await?)))
}

async fn get_album(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_album(&state, &auth, id, false).await?;
    let album = album_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("album"))?;
    let mut body = album_body(&state, &album).await?;
    let ids = album_asset_ids(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    body["assets"] = Value::Array(assets_json(&state, &ids, true, true).await?);
    Ok(Json(body))
}

async fn update_album_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    require_album(&state, &auth, id, true).await?;
    update_album(
        &state.pool,
        id,
        body.get("albumName")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("description")
            .map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string)),
        if body.get("albumThumbnailAssetId").is_some() {
            Some(
                body["albumThumbnailAssetId"]
                    .as_str()
                    .and_then(|v| Uuid::parse_str(v).ok()),
            )
        } else {
            None
        },
        body.get("isActivityEnabled").and_then(|v| v.as_bool()),
        body.get("order")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    )
    .await
    .map_err(crate::error::db)?;
    let album = album_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .expect("album");
    Ok(Json(album_body(&state, &album).await?))
}

async fn delete_album_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let role = album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    if role.as_deref() != Some("owner") {
        return Err(ApiError::forbidden("album owner required"));
    }
    delete_album(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn album_add(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    require_album(&state, &auth, id, true).await?;
    let ids = uuids(&body["ids"]);
    let added = add_album_assets(&state.pool, id, &ids)
        .await
        .map_err(crate::error::db)?;
    crate::album_notify::assets_added(&state, auth.user.id, id, &added).await;
    Ok(Json(Value::Array(
        ids.into_iter()
            .map(|id| json!({"id": id, "success": true}))
            .collect(),
    )))
}

async fn album_remove(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    require_album(&state, &auth, id, true).await?;
    let ids = uuids(&body["ids"]);
    let removed = remove_album_assets(&state.pool, id, &ids)
        .await
        .map_err(crate::error::db)?;
    crate::album_notify::assets_removed(&state, id, removed).await;
    Ok(Json(Value::Array(
        ids.into_iter()
            .map(|id| json!({"id": id, "success": true}))
            .collect(),
    )))
}

async fn album_add_users(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    if album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .as_deref()
        != Some("owner")
    {
        return Err(ApiError::forbidden("album owner required"));
    }
    let mut added = Vec::new();
    for user in body["albumUsers"].as_array().cloned().unwrap_or_default() {
        if let Some(user_id) = user["userId"]
            .as_str()
            .and_then(|v| Uuid::parse_str(v).ok())
        {
            let role = user["role"].as_str().unwrap_or("viewer");
            add_album_user(&state.pool, id, user_id, role)
                .await
                .map_err(crate::error::db)?;
            added.push(user_id);
        }
    }
    let album = album_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .expect("album");
    let owner_name = auth.user.name.clone();
    for user_id in added {
        crate::album_notify::invite(&state, id, user_id, &owner_name).await;
    }
    Ok(Json(album_body(&state, &album).await?))
}

async fn album_remove_user(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    if album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .as_deref()
        != Some("owner")
    {
        return Err(ApiError::forbidden("album owner required"));
    }
    for user_id in uuids(&body["ids"]).into_iter().chain(
        body["userId"]
            .as_str()
            .and_then(|v| Uuid::parse_str(v).ok()),
    ) {
        remove_album_user(&state.pool, id, user_id)
            .await
            .map_err(crate::error::db)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn album_stats(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    auth.require("album.statistics")?;
    let (owned, shared, not_shared) = album_statistics(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(
        json!({"owned": owned, "shared": shared, "notShared": not_shared}),
    ))
}

async fn require_album(
    state: &AppState,
    auth: &AuthUser,
    id: Uuid,
    write: bool,
) -> Result<(), ApiError> {
    if let Some(link) = &auth.link {
        if link.album_id == Some(id) && auth.link_unlocked && !write {
            return Ok(());
        }
        return Err(ApiError::forbidden("shared link cannot edit this album"));
    }
    let role = album_role(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    match role.as_deref() {
        Some("owner") | Some("editor") => Ok(()),
        Some("viewer") if !write => Ok(()),
        Some(_) if !write => Ok(()),
        _ => Err(ApiError::forbidden("album access denied")),
    }
}

async fn partners(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    auth.require("partner.read").or(Ok(()))?;
    let direction = query
        .get("direction")
        .map(String::as_str)
        .unwrap_or("shared-by");
    let rows = list_partners(&state.pool, auth.user.id, direction)
        .await
        .map_err(crate::error::db)?;
    let mut out = Vec::new();
    for row in rows {
        let other = if direction == "shared-with" {
            row.shared_by_id
        } else {
            row.shared_with_id
        };
        if let Some(user) = user_by_id(&state.pool, other)
            .await
            .map_err(crate::error::db)?
        {
            let mut body = dto::user_public(&user);
            body["inTimeline"] = json!(row.in_timeline);
            out.push(body);
        }
    }
    Ok(Json(Value::Array(out)))
}

async fn create_partner_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let shared_with = Uuid::parse_str(text(&body, "sharedWithId")?.as_str())
        .map_err(|_| ApiError::bad_request("user id"))?;
    create_partner(&state.pool, auth.user.id, shared_with)
        .await
        .map_err(crate::error::db)?;
    let user = user_by_id(&state.pool, shared_with)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let mut body = dto::user_public(&user);
    body["inTimeline"] = json!(false);
    Ok((StatusCode::CREATED, Json(body)))
}

async fn create_partner_deprecated(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    create_partner(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?;
    let user = user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let mut body = dto::user_public(&user);
    body["inTimeline"] = json!(false);
    Ok((StatusCode::CREATED, Json(body)))
}

async fn update_partner_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let in_timeline = body["inTimeline"].as_bool().unwrap_or(false);
    update_partner(&state.pool, auth.user.id, id, in_timeline)
        .await
        .map_err(crate::error::db)?;
    let user = user_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    let mut body = dto::user_public(&user);
    body["inTimeline"] = json!(in_timeline);
    Ok(Json(body))
}

async fn delete_partner_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    delete_partner(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?;
    delete_partner(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn people(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require("person.read").or(Ok(()))?;
    let config = state.config().await;
    let min_faces = dto::i64_at(
        &config,
        &["machineLearning", "facialRecognition", "minFaces"],
        3,
    );
    let mut rows = list_people(&state.pool, auth.user.id, min_faces)
        .await
        .map_err(crate::error::db)?;
    for person in list_shared_people(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
    {
        if !rows.iter().any(|row| row.id == person.id) {
            rows.push(person);
        }
    }
    let mut people = Vec::new();
    for person in &rows {
        people.push(person_response(&state.pool, auth.user.id, person).await?);
    }
    Ok(Json(
        json!({"people": people, "total": people.len(), "hidden": 0, "hasNextPage": false}),
    ))
}

pub(crate) async fn person_response(
    pool: &sqlx::PgPool,
    viewer: Uuid,
    person: &lightbox_db::PersonRow,
) -> Result<Value, ApiError> {
    let mut body = dto::person_json(person);
    let shares = lightbox_db::person_shares(pool, person.id)
        .await
        .map_err(crate::error::db)?;
    let others = lightbox_db::other_people(pool, viewer, person.id)
        .await
        .map_err(crate::error::db)?;
    body["otherPeople"] = Value::Array(
        others
            .into_iter()
            .map(|(shared_by, name, birth_date, role)| {
                json!({
                    "sharedById": shared_by,
                    "name": name,
                    "birthDate": birth_date,
                    "role": role,
                })
            })
            .collect(),
    );
    if shares.is_empty() {
        return Ok(body);
    }
    let users = list_users(pool).await.map_err(crate::error::db)?;
    let mut shared_by = Vec::new();
    let mut shared_with = Vec::new();
    for (by, with, role) in shares {
        if with == viewer {
            if let Some(user) = users.iter().find(|user| user.id == by) {
                let mut value = dto::user_public(user);
                value["role"] = json!(role);
                shared_by.push(value);
            }
        }
        if by == viewer {
            if let Some(user) = users.iter().find(|user| user.id == with) {
                let mut value = dto::user_public(user);
                value["role"] = json!(role);
                shared_with.push(value);
            }
        }
    }
    body["sharedBy"] = Value::Array(shared_by);
    body["sharedWith"] = Value::Array(shared_with);
    Ok(body)
}

async fn get_person(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let person = person_by_id(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?;
    let person = match person {
        Some(person) => person,
        None => list_shared_people(&state.pool, auth.user.id)
            .await
            .map_err(crate::error::db)?
            .into_iter()
            .find(|person| person.id == id)
            .ok_or_else(|| ApiError::not_found("person"))?,
    };
    Ok(Json(
        person_response(&state.pool, auth.user.id, &person).await?,
    ))
}

async fn update_person_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    if let Some(date) = body.get("birthDate").and_then(|v| v.as_str()) {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        if date.starts_with('+') || date > today.as_str() {
            return Err(ApiError::bad_request("birth date cannot be in the future"));
        }
    }
    update_person(
        &state.pool,
        auth.user.id,
        id,
        body.get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("birthDate")
            .map(|v| v.as_str().map(str::to_string)),
        body.get("isHidden").and_then(|v| v.as_bool()),
        body.get("isFavorite").and_then(|v| v.as_bool()),
        body.get("color").map(|v| v.as_str().map(str::to_string)),
        body.get("featureFaceAssetId")
            .map(|v| v.as_str().and_then(|s| Uuid::parse_str(s).ok())),
    )
    .await
    .map_err(crate::error::db)?;
    let person = person_by_id(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("person"))?;
    Ok(Json(
        person_response(&state.pool, auth.user.id, &person).await?,
    ))
}

async fn merge_person_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut ids = uuids(&body["ids"]);
    if ids.is_empty() {
        ids = uuids(&body);
    }
    ids.retain(|item| item != &id);
    merge_people(&state.pool, auth.user.id, id, &ids)
        .await
        .map_err(crate::error::db)?;
    let person = person_by_id(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("person"))?;
    Ok(Json(
        person_response(&state.pool, auth.user.id, &person).await?,
    ))
}

async fn person_thumb(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let person = person_by_id(&state.pool, auth.user.id, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("person"))?;
    if person.thumbnail_path.is_empty() {
        return Err(ApiError::not_found("thumbnail"));
    }
    serve_path(
        std::path::Path::new(&person.thumbnail_path),
        &headers,
        "person.webp",
        "private, max-age=86400",
    )
    .await
}

async fn search_metadata(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let page = body["page"].as_u64().unwrap_or(1).max(1) as i64;
    let size = body["size"].as_u64().unwrap_or(250).clamp(1, 1000) as i64;
    let search = AssetSearch {
        user_id: auth.user.id,
        file_name_like: like_filter(&body["originalFileName"]),
        description_like: like_filter(&body["description"]),
        city: eq_filter(&body["city"]),
        make: eq_filter(&body["make"]),
        model: eq_filter(&body["model"]),
        country: eq_filter(&body["country"]),
        types: body["type"].get("in").map(strings).unwrap_or_else(|| {
            body.get("type")
                .and_then(|v| v.as_str())
                .map(|v| vec![v.to_string()])
                .unwrap_or_default()
        }),
        is_favorite: body["isFavorite"]
            .get("eq")
            .and_then(|v| v.as_bool())
            .or(body["isFavorite"].as_bool()),
        visibility: body["visibility"]
            .get("eq")
            .and_then(|v| v.as_str())
            .or(body["visibility"].as_str())
            .map(|v| v.to_ascii_lowercase()),
        taken_after: body["takenAfter"]
            .as_str()
            .or(body["takenAt"].get("gte").and_then(|v| v.as_str()))
            .and_then(dto::parse_time),
        taken_before: body["takenBefore"]
            .as_str()
            .or(body["takenAt"].get("lte").and_then(|v| v.as_str()))
            .and_then(dto::parse_time),
        person_ids: body.get("personIds").map(uuids).unwrap_or_default(),
        limit: size,
        offset: (page - 1) * size,
    };
    let (total, items) = search_assets(&state.pool, &search)
        .await
        .map_err(crate::error::db)?;
    let ids: Vec<Uuid> = items.iter().map(|asset| asset.id).collect();
    let assets = assets_json(&state, &ids, true, true).await?;
    Ok(Json(search_response(total, assets, page, size)))
}

async fn search_smart(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.read")?;
    let query = body["query"].as_str().unwrap_or("");
    let size = body["size"].as_i64().unwrap_or(100).clamp(1, 1000);
    let vector = state
        .ml
        .encode_text(query, "en")
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let ids = smart_search(&state.pool, auth.user.id, &vector, size)
        .await
        .map_err(crate::error::db)?;
    let assets = assets_json(&state, &ids, true, true).await?;
    Ok(Json(search_response(assets.len() as i64, assets, 1, size)))
}

fn search_response(total: i64, assets: Vec<Value>, page: i64, size: i64) -> Value {
    json!({
        "albums": { "total": 0, "count": 0, "items": [], "facets": [] },
        "assets": {
            "total": total,
            "count": assets.len(),
            "items": assets,
            "facets": [],
            "nextPage": if (page * size) < total { Some(page + 1) } else { None::<i64> },
        },
    })
}

async fn search_explore() -> Json<Value> {
    Json(json!({ "fieldName": "exifInfo.city", "items": [] }))
}

async fn markers(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let rows = map_markers(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows.into_iter().map(|row| json!({
        "id": row.id, "lat": row.latitude, "lon": row.longitude, "city": row.city, "state": row.state, "country": row.country,
    })).collect())))
}

async fn geocode(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let lat: f64 = query
        .get("lat")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiError::bad_request("lat"))?;
    let lon: f64 = query
        .get("lon")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| ApiError::bad_request("lon"))?;
    match reverse_geocode(&state.pool, lat, lon).await {
        Ok(Some((city, state_name, country))) => Ok(Json(
            json!({"city": city, "state": state_name, "country": country}),
        )),
        Ok(None) => Ok(Json(json!({"city": null, "state": null, "country": null}))),
        Err(error) => {
            tracing::warn!(%error, "reverse geocode unavailable");
            Ok(Json(json!({"city": null, "state": null, "country": null})))
        }
    }
}

async fn memories(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let rows = list_memories(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let mut out = Vec::new();
    for memory in rows {
        let ids = memory_assets(&state.pool, memory.id)
            .await
            .map_err(crate::error::db)?;
        out.push(json!({
            "id": memory.id,
            "type": memory.memory_type,
            "data": memory.data,
            "isSaved": memory.is_saved,
            "memoryAt": iso(memory.memory_at),
            "seenAt": memory.seen_at.map(iso),
            "createdAt": iso(memory.created_at),
            "assets": assets_json(&state, &ids, true, true).await?,
        }));
    }
    Ok(Json(Value::Array(out)))
}

async fn update_memory_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    update_memory(
        &state.pool,
        id,
        auth.user.id,
        body.get("isSaved").and_then(|v| v.as_bool()),
        body.get("seenAt").is_some() || body["isSeen"].as_bool().unwrap_or(false),
    )
    .await
    .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

fn link_json(link: &lightbox_db::SharedLinkRow, reveal_password: bool) -> Value {
    json!({
        "id": link.id,
        "description": link.description,
        "userId": link.user_id,
        "key": b64url(&link.key),
        "type": link.link_type,
        "albumId": link.album_id,
        "allowUpload": link.allow_upload,
        "allowDownload": link.allow_download,
        "showExif": link.show_exif,
        "password": if reveal_password { link.password.clone() } else if link.password.is_some() { Some("********".into()) } else { None },
        "expiresAt": link.expires_at.map(iso),
        "slug": link.slug,
        "createdAt": iso(link.created_at),
    })
}

async fn links(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require("sharedLink.read")?;
    let rows = list_shared_links(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(
        rows.iter().map(|link| link_json(link, true)).collect(),
    )))
}

async fn create_link(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require("sharedLink.create")?;
    let album_id = body["albumId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok());
    let link_type = if album_id.is_some() {
        "ALBUM"
    } else {
        "INDIVIDUAL"
    };
    let password = body
        .get("password")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty());
    let password_hash = password
        .map(hash_password)
        .transpose()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let key = random_bytes(32);
    let link = create_shared_link(
        &state.pool,
        auth.user.id,
        &key,
        link_type,
        album_id,
        body["allowUpload"].as_bool().unwrap_or(false),
        body["allowDownload"].as_bool().unwrap_or(true),
        body["showExif"].as_bool().unwrap_or(true),
        body.get("description")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        password_hash,
        body.get("expiresAt")
            .and_then(|v| v.as_str())
            .and_then(dto::parse_time),
        body.get("slug")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    )
    .await
    .map_err(crate::error::db)?;
    let ids = uuids(&body["assetIds"]);
    if !ids.is_empty() {
        add_shared_link_assets(&state.pool, link.id, &ids)
            .await
            .map_err(crate::error::db)?;
    }
    Ok((StatusCode::CREATED, Json(link_json(&link, true))))
}

async fn get_link(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let link = shared_link_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("shared link"))?;
    if link.user_id != auth.user.id {
        return Err(ApiError::forbidden("missing permission"));
    }
    Ok(Json(link_json(&link, true)))
}

async fn delete_link(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if delete_shared_link(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?
        == 0
    {
        return Err(ApiError::not_found("shared link"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn link_assets(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let link = shared_link_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("shared link"))?;
    if link.user_id != auth.user.id {
        return Err(ApiError::forbidden("missing permission"));
    }
    add_shared_link_assets(&state.pool, id, &uuids(&body["assetIds"]))
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn link_me(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let link = auth
        .link
        .as_ref()
        .ok_or_else(|| ApiError::bad_request("shared link key required"))?;
    if !auth.link_unlocked {
        return Err(ApiError::unauthorized());
    }
    let mut body = link_json(link, false);
    body["password"] = Value::Null;
    let ids = if let Some(album) = link.album_id {
        album_asset_ids(&state.pool, album)
            .await
            .map_err(crate::error::db)?
    } else {
        shared_link_asset_ids(&state.pool, link.id)
            .await
            .map_err(crate::error::db)?
    };
    body["assets"] = Value::Array(assets_json(&state, &ids, false, link.show_exif).await?);
    Ok(Json(body))
}

pub(crate) async fn link_login(
    State(_state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let link = auth
        .link
        .clone()
        .ok_or_else(|| ApiError::bad_request("shared link key required"))?;
    let password = body["password"].as_str().unwrap_or("");
    let Some(hash) = link.password.as_deref() else {
        return Ok(Json(link_json(&link, false)).into_response());
    };
    if !verify_password(password, Some(hash)) {
        return Err(ApiError::unauthorized());
    }
    let mut response_headers = HeaderMap::new();
    auth::append_cookie(
        &mut response_headers,
        "immich_shared_link_token",
        &share_cookie(hash, &link.key),
        true,
        auth::is_https(&headers),
        None,
    );
    Ok((response_headers, Json(link_json(&link, false))).into_response())
}

async fn sync_stream(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let session_id = auth::require_session(&auth)?;
    let session = session_by_id(&state.pool, session_id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(ApiError::unauthorized)?;
    let now = Uuid::now_v7();
    if session.is_pending_sync_reset && !body["reset"].as_bool().unwrap_or(false) {
        let line = json_line(
            "SyncResetV1",
            json!({"ids": ["reset"]}),
            &dto::ack("SyncResetV1", Uuid::nil()),
        );
        return Ok(jsonl(line));
    }
    if body["reset"].as_bool().unwrap_or(false) {
        delete_checkpoints(&state.pool, session_id)
            .await
            .map_err(crate::error::db)?;
        set_sync_reset(&state.pool, session_id, false)
            .await
            .map_err(crate::error::db)?;
    }
    let stored = checkpoints(&state.pool, session_id)
        .await
        .map_err(crate::error::db)?;
    let mut map = HashMap::new();
    for (kind, ack) in stored {
        map.insert(kind, ack);
    }
    let types = strings(&body["types"]);
    let user_id = auth.user.id;
    let (tx, rx) = tokio::sync::mpsc::channel(32);
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(error) = write_sync(&state, user_id, &map, now, &types, &tx).await {
            tracing::warn!(error = ?error, "sync stream stopped");
        }
    });
    Ok(jsonl_stream(rx))
}

async fn write_sync(
    state: &AppState,
    user_id: Uuid,
    map: &HashMap<String, String>,
    now: Uuid,
    types: &[String],
    tx: &tokio::sync::mpsc::Sender<String>,
) -> Result<(), ApiError> {
    for kind in types {
        match kind.as_str() {
            "AssetsV2" => {
                let after = dto::ack_id(map.get("AssetV2").map(String::as_str).unwrap_or(""));
                let mut rows = sync_assets_cursor(&state.pool, user_id, after, now);
                while let Some(asset) = rows.try_next().await.map_err(crate::error::db)? {
                    let data = json!({
                        "id": asset.id, "ownerId": asset.owner_id, "originalFileName": asset.original_file_name,
                        "thumbhash": asset.thumbhash.as_deref().map(lightbox_media::encode_b64),
                        "checksum": lightbox_media::encode_b64(&asset.checksum),
                        "fileCreatedAt": iso(asset.file_created_at), "fileModifiedAt": iso(asset.file_modified_at),
                        "createdAt": iso(asset.created_at), "localDateTime": iso(asset.local_date_time),
                        "duration": asset.duration, "type": asset.asset_type, "deletedAt": asset.deleted_at.map(iso),
                        "isFavorite": asset.is_favorite, "visibility": asset.visibility,
                        "livePhotoVideoId": asset.live_photo_video_id, "stackId": asset.stack_id,
                        "libraryId": asset.library_id, "width": asset.width, "height": asset.height, "isEdited": asset.is_edited,
                    });
                    if tx
                        .send(json_line(
                            "AssetV2",
                            data,
                            &dto::ack("AssetV2", asset.update_id),
                        ))
                        .await
                        .is_err()
                    {
                        return Ok(());
                    }
                }
                let after_delete =
                    dto::ack_id(map.get("AssetDeleteV1").map(String::as_str).unwrap_or(""));
                let mut rows = sync_deletes_cursor(&state.pool, user_id, after_delete, now);
                while let Some((audit_id, asset_id)) =
                    rows.try_next().await.map_err(crate::error::db)?
                {
                    if tx
                        .send(json_line(
                            "AssetDeleteV1",
                            json!({"assetId": asset_id}),
                            &dto::ack("AssetDeleteV1", audit_id),
                        ))
                        .await
                        .is_err()
                    {
                        return Ok(());
                    }
                }
            }
            "AssetExifsV1" => {
                send_sync_kind(state, user_id, map, now, "AssetExifV1", ASSET_EXIF_SQL, tx).await?
            }
            "AuthUsersV2" => {
                send_sync_kind(state, user_id, map, now, "AuthUserV2", AUTH_USER_SQL, tx).await?
            }
            "AlbumsV2" => {
                send_sync_kind(state, user_id, map, now, "AlbumV2", ALBUM_SQL, tx).await?
            }
            "AlbumUsersV1" => {
                send_sync_kind(state, user_id, map, now, "AlbumUserV1", ALBUM_USER_SQL, tx).await?
            }
            "AlbumToAssetsV1" => {
                send_sync_kind(
                    state,
                    user_id,
                    map,
                    now,
                    "AlbumToAssetV1",
                    ALBUM_ASSET_SQL,
                    tx,
                )
                .await?
            }
            "PeopleV1" => {
                send_sync_kind(state, user_id, map, now, "PersonV1", PERSON_SQL, tx).await?
            }
            "AssetFacesV3" => {
                send_sync_kind(state, user_id, map, now, "AssetFaceV3", FACE_SQL, tx).await?
            }
            "PartnersV1" => {
                send_sync_kind(state, user_id, map, now, "PartnerV1", PARTNER_SQL, tx).await?
            }
            "StacksV1" => {
                send_sync_kind(state, user_id, map, now, "StackV1", STACK_SQL, tx).await?
            }
            "UserMetadataV1" => {
                send_sync_kind(state, user_id, map, now, "UserMetadataV1", METADATA_SQL, tx).await?
            }
            _ => {}
        }
    }
    let _ = tx
        .send(json_line(
            "SyncCompleteV1",
            json!({}),
            &dto::ack("SyncCompleteV1", now),
        ))
        .await;
    Ok(())
}

async fn send_sync_kind(
    state: &AppState,
    owner: Uuid,
    map: &HashMap<String, String>,
    now: Uuid,
    entity: &str,
    sql: &str,
    tx: &tokio::sync::mpsc::Sender<String>,
) -> Result<(), ApiError> {
    let after = dto::ack_id(map.get(entity).map(String::as_str).unwrap_or(""));
    let mut rows = sync_json_cursor(&state.pool, sql, owner, after, now);
    while let Some((id, data)) = rows.try_next().await.map_err(crate::error::db)? {
        if tx
            .send(json_line(entity, data, &dto::ack(entity, id)))
            .await
            .is_err()
        {
            return Ok(());
        }
    }
    Ok(())
}

fn json_line(kind: &str, data: Value, ack: &str) -> String {
    format!("{}\n", json!({"type": kind, "data": data, "ack": ack}))
}

fn jsonl(body: String) -> Response {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/jsonlines+json",
        )],
        body,
    )
        .into_response()
}

fn jsonl_stream(rx: tokio::sync::mpsc::Receiver<String>) -> Response {
    use tokio_stream::StreamExt;
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx)
        .map(|line| Ok::<Bytes, std::convert::Infallible>(Bytes::from(line)));
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/jsonlines+json",
        )],
        Body::from_stream(stream),
    )
        .into_response()
}

async fn sync_ack_get(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let session_id = auth::require_session(&auth)?;
    let rows = checkpoints(&state.pool, session_id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(
        json!({"acks": rows.into_iter().map(|(_, ack)| ack).collect::<Vec<_>>()}),
    ))
}

async fn sync_ack_post(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let session_id = auth::require_session(&auth)?;
    let acks = strings(&body["acks"]);
    if acks.len() > 1000 {
        return Err(ApiError::bad_request("too many acks"));
    }
    for ack in acks {
        let kind = ack.split('|').next().unwrap_or("");
        if !kind.is_empty() {
            upsert_checkpoint(&state.pool, session_id, kind, &ack)
                .await
                .map_err(crate::error::db)?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn sync_ack_delete(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    let session_id = auth::require_session(&auth)?;
    delete_checkpoints(&state.pool, session_id)
        .await
        .map_err(crate::error::db)?;
    set_sync_reset(&state.pool, session_id, true)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn jobs(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let mut map = serde_json::Map::new();
    for (name, stats) in state.jobs.all_stats() {
        map.insert(name.to_string(), json!({
            "queueStatus": { "isActive": stats.active > 0 && !stats.is_paused, "isPaused": stats.is_paused },
            "jobCounts": {
                "active": stats.active, "completed": stats.completed, "failed": stats.failed,
                "delayed": stats.delayed, "waiting": stats.waiting, "paused": stats.paused,
            }
        }));
    }
    Ok(Json(Value::Object(map)))
}

async fn job_command(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    if !ALL_QUEUES.contains(&name.as_str()) {
        return Err(ApiError::not_found("queue"));
    }
    match body["command"].as_str().unwrap_or("") {
        "pause" => state.jobs.set_paused(&name, true),
        "resume" | "start" => state.jobs.set_paused(&name, false),
        "empty" => state.jobs.empty(&name),
        "clear-failed" => state.jobs.clear_failed(&name),
        _ => return Err(ApiError::bad_request("unknown command")),
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn run_job(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    let name = text(&body, "name")?;
    if name == "library" {
        for library in list_libraries(&state.pool)
            .await
            .map_err(crate::error::db)?
        {
            state
                .jobs
                .enqueue(Job::new(lightbox_jobs::LIBRARY, "LibraryScan").library(library.id));
        }
    } else {
        state.sweep().await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn queue_get(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let stats = state
        .jobs
        .stats(&name)
        .ok_or_else(|| ApiError::not_found("queue"))?;
    Ok(Json(
        json!({"name": name, "isPaused": stats.is_paused, "jobCounts": stats}),
    ))
}

async fn queue_put(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    if state.jobs.stats(&name).is_none() {
        return Err(ApiError::not_found("queue"));
    }
    state
        .jobs
        .set_paused(&name, body["isPaused"].as_bool().unwrap_or(false));
    queue_get(State(state), auth, Path(name)).await
}

async fn queue_clear(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    state.jobs.clear_failed(&name);
    Ok(StatusCode::NO_CONTENT)
}

async fn libraries(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let rows = list_libraries(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows.iter().map(library_json).collect())))
}

fn library_json(library: &lightbox_db::LibraryRow) -> Value {
    json!({
        "id": library.id, "name": library.name, "ownerId": library.owner_id,
        "importPaths": library.import_paths, "exclusionPatterns": library.exclusion_patterns,
        "refreshedAt": library.refreshed_at.map(iso), "createdAt": iso(library.created_at), "updatedAt": iso(library.updated_at),
    })
}

async fn create_library_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    auth.require_admin()?;
    let owner = body["ownerId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .unwrap_or(auth.user.id);
    let id = create_library(
        &state.pool,
        owner,
        &text(&body, "name")?,
        &strings(&body["importPaths"]),
        &library_exclusions(&body["exclusionPatterns"]),
    )
    .await
    .map_err(crate::error::db)?;
    let library = library_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .expect("library");
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn get_library(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    let library = library_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("library"))?;
    Ok(Json(library_json(&library)))
}

async fn update_library_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    update_library(
        &state.pool,
        id,
        body.get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        body.get("importPaths").map(strings),
        body.get("exclusionPatterns").map(strings),
    )
    .await
    .map_err(crate::error::db)?;
    let library = library_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .expect("library");
    Ok(Json(library_json(&library)))
}

async fn delete_library_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    delete_library(&state.pool, id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn scan_library(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    auth.require_admin()?;
    state
        .jobs
        .enqueue(Job::new(lightbox_jobs::LIBRARY, "LibraryScan").library(id));
    Ok(StatusCode::NO_CONTENT)
}

async fn tags(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let rows = list_tags(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(Json(Value::Array(rows.iter().map(dto::tag_json).collect())))
}

async fn create_tag(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let value = body["value"]
        .as_str()
        .or(body["name"].as_str())
        .ok_or_else(|| ApiError::bad_request("name required"))?;
    let id = upsert_tag(
        &state.pool,
        auth.user.id,
        value,
        body["parentId"]
            .as_str()
            .and_then(|v| Uuid::parse_str(v).ok()),
    )
    .await
    .map_err(crate::error::db)?;
    let tag = list_tags(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .into_iter()
        .find(|tag| tag.id == id)
        .ok_or_else(|| ApiError::not_found("tag"))?;
    Ok((StatusCode::CREATED, Json(dto::tag_json(&tag))))
}

async fn upsert_tags(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let names: Vec<String> = body["tags"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect();
    for name in &names {
        upsert_tag(&state.pool, auth.user.id, name, None)
            .await
            .map_err(crate::error::db)?;
    }
    let rows = list_tags(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    let wanted: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
    Ok(Json(Value::Array(
        rows.iter()
            .filter(|tag| wanted.contains(tag.value.as_str()))
            .map(dto::tag_json)
            .collect(),
    )))
}

async fn tag_add(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require("asset.update")?;
    let asset_ids = uuids(&body["ids"]);
    let count = tag_assets(&state.pool, id, &asset_ids)
        .await
        .map_err(crate::error::db)?;
    enqueue_asset_tagged(&state, auth.user.id, &asset_ids).await;
    Ok(Json(json!({"count": count})))
}

pub(crate) async fn enqueue_asset_tagged(state: &AppState, owner_id: Uuid, asset_ids: &[Uuid]) {
    for asset_id in asset_ids {
        state.jobs.enqueue(
            Job::new(lightbox_jobs::SIDECAR, "SidecarWrite")
                .asset(*asset_id)
                .with_data(json!({"action": "write"})),
        );
    }
    let Ok(workflows) =
        lightbox_db::workflows_for_trigger(&state.pool, owner_id, "AssetTagged").await
    else {
        return;
    };
    for workflow_id in workflows {
        for asset_id in asset_ids {
            state.jobs.enqueue(
                Job::new(lightbox_jobs::WORKFLOW, "WorkflowAssetTrigger")
                    .asset(*asset_id)
                    .with_data(json!({"workflowId": workflow_id, "trigger": "AssetTagged"})),
            );
        }
    }
}

async fn create_stack_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let ids = uuids(&body["assetIds"]);
    let primary = body["primaryAssetId"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .or_else(|| ids.first().copied())
        .ok_or_else(|| ApiError::bad_request("assetIds required"))?;
    let id = create_stack(&state.pool, auth.user.id, primary, &ids)
        .await
        .map_err(crate::error::db)?;
    let _ = state
        .hub
        .emit_user(
            &auth.user.id.to_string(),
            "on_asset_stack_update",
            &json!({"id": id}),
        )
        .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({"id": id, "primaryAssetId": primary, "assetCount": ids.len()})),
    ))
}

async fn delete_stack_route(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    delete_stack(&state.pool, id, auth.user.id)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn oauth_authorize(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let config = state.config().await;
    if !dto::bool_at(&config, &["oauth", "enabled"], false) {
        return Err(ApiError::bad_request("oauth is disabled"));
    }
    let issuer = dto::str_at(&config, &["oauth", "issuerUrl"]);
    let disco: Value = reqwest::Client::new()
        .get(format!("{issuer}/.well-known/openid-configuration"))
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let endpoint = disco["authorization_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("discovery missing authorization_endpoint"))?;
    let mut url = url::Url::parse(endpoint).map_err(|e| ApiError::bad_request(e.to_string()))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("client_id", &dto::str_at(&config, &["oauth", "clientId"]));
        pairs.append_pair("redirect_uri", body["redirectUri"].as_str().unwrap_or(""));
        pairs.append_pair("response_type", "code");
        pairs.append_pair("scope", &dto::str_at(&config, &["oauth", "scope"]));
        if let Some(state_value) = body["state"].as_str() {
            pairs.append_pair("state", state_value);
        }
        if let Some(challenge) = body["codeChallenge"].as_str() {
            pairs.append_pair("code_challenge", challenge);
            pairs.append_pair("code_challenge_method", "S256");
        }
    }
    Ok(Json(json!({"url": url.to_string()})))
}

async fn oauth_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let config = state.config().await;
    let callback = text(&body, "url")?;
    let parsed = url::Url::parse(&callback).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let code = parsed
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.to_string())
        .ok_or_else(|| ApiError::bad_request("code missing"))?;
    let issuer = dto::str_at(&config, &["oauth", "issuerUrl"]);
    let disco: Value = reqwest::Client::new()
        .get(format!("{issuer}/.well-known/openid-configuration"))
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let token_endpoint = disco["token_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("token endpoint missing"))?;
    let redirect = parsed
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .map(|(_, v)| v.to_string())
        .unwrap_or_default();
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("client_id", dto::str_at(&config, &["oauth", "clientId"])),
        (
            "client_secret",
            dto::str_at(&config, &["oauth", "clientSecret"]),
        ),
        (
            "redirect_uri",
            if redirect.is_empty() {
                body["redirectUri"].as_str().unwrap_or("").to_string()
            } else {
                redirect
            },
        ),
    ];
    if let Some(verifier) = body["codeVerifier"].as_str() {
        form.push(("code_verifier", verifier.to_string()));
    }
    let token: Value = reqwest::Client::new()
        .post(token_endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let access = token["access_token"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("token response missing access_token"))?;
    let userinfo_url = disco["userinfo_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("userinfo endpoint missing"))?;
    let profile: Value = reqwest::Client::new()
        .get(userinfo_url)
        .bearer_auth(access)
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let oauth_id = profile["sub"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("userinfo missing sub"))?;
    let email = profile["email"].as_str().unwrap_or("").to_string();
    let mut user = user_by_oauth(&state.pool, oauth_id)
        .await
        .map_err(crate::error::db)?;
    if user.is_none() && !email.is_empty() {
        user = user_by_email(&state.pool, &email)
            .await
            .map_err(crate::error::db)?;
    }
    let mut welcomed = false;
    let user = if let Some(user) = user {
        user
    } else if dto::bool_at(&config, &["oauth", "autoRegister"], true) && !email.is_empty() {
        let is_admin = user_count(&state.pool).await.map_err(crate::error::db)? == 0;
        welcomed = true;
        create_user(
            &state.pool,
            NewUser {
                email: email.clone(),
                password_hash: None,
                name: profile["name"].as_str().unwrap_or(&email).to_string(),
                is_admin,
                should_change_password: false,
                oauth_id: Some(oauth_id.to_string()),
                storage_label: None,
                quota_size_in_bytes: None,
            },
        )
        .await
        .map_err(crate::error::db)?
    } else {
        return Err(ApiError::forbidden("no matching user"));
    };
    if welcomed {
        let mailed = user.email.clone();
        let greeted = user.name.clone();
        let (text_body, html) = crate::mail::welcome(&config, &greeted, &mailed, None);
        crate::mail::spawn_configured(
            config.clone(),
            mailed.clone(),
            "Welcome to Immich".to_string(),
            text_body,
            html,
        );
    }
    let id_token = token["id_token"].as_str().unwrap_or("").to_string();
    let sid = crate::oauth::jwt_payload(&id_token)
        .and_then(|payload| payload["sid"].as_str().map(str::to_string));
    session_response(
        &state,
        &headers,
        &user,
        "oauth",
        sid.as_deref(),
        (!id_token.is_empty()).then_some(id_token.as_str()),
    )
    .await
}

async fn oauth_mobile(Query(query): Query<HashMap<String, String>>) -> Redirect {
    let mut url = url::Url::parse("app.immich:///oauth-callback").expect("mobile redirect");
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    Redirect::temporary(url.as_str())
}

async fn oauth_link(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let config = state.config().await;
    if !dto::bool_at(&config, &["oauth", "enabled"], false) {
        return Err(ApiError::bad_request("oauth is disabled"));
    }
    let identity = oauth_identity(&config, &body).await?;
    if let Some(existing) = user_by_oauth(&state.pool, &identity.sub)
        .await
        .map_err(crate::error::db)?
    {
        if existing.id != auth.user.id {
            return Err(ApiError::bad_request(
                "This OAuth account has already been linked to another user.",
            ));
        }
    }
    sqlx::query(r#"UPDATE "user" SET "oauthId" = $2 WHERE id = $1"#)
        .bind(auth.user.id)
        .bind(&identity.sub)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    if let Some(session) = &auth.session {
        lightbox_db::set_session_oauth(
            &state.pool,
            session.id,
            identity.sid.as_deref(),
            (!identity.id_token.is_empty()).then_some(identity.id_token.as_str()),
        )
        .await
        .map_err(crate::error::db)?;
    }
    let user = user_by_id(&state.pool, auth.user.id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(dto::user_admin(&user)))
}

struct OAuthIdentity {
    sub: String,
    sid: Option<String>,
    id_token: String,
}

async fn oauth_identity(config: &Value, body: &Value) -> Result<OAuthIdentity, ApiError> {
    let callback = text(body, "url")?;
    let parsed = url::Url::parse(&callback).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let code = parsed
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.to_string())
        .ok_or_else(|| ApiError::bad_request("code missing"))?;
    let issuer = dto::str_at(config, &["oauth", "issuerUrl"]);
    let disco: Value = reqwest::Client::new()
        .get(format!("{issuer}/.well-known/openid-configuration"))
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let token_endpoint = disco["token_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("token endpoint missing"))?;
    let redirect = parsed
        .query_pairs()
        .find(|(key, _)| key == "redirect_uri")
        .map(|(_, value)| value.to_string())
        .unwrap_or_else(|| body["redirectUri"].as_str().unwrap_or("").to_string());
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("client_id", dto::str_at(config, &["oauth", "clientId"])),
        (
            "client_secret",
            dto::str_at(config, &["oauth", "clientSecret"]),
        ),
        ("redirect_uri", redirect),
    ];
    if let Some(verifier) = body["codeVerifier"].as_str() {
        form.push(("code_verifier", verifier.to_string()));
    }
    let token: Value = reqwest::Client::new()
        .post(token_endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let access = token["access_token"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("token response missing access_token"))?;
    let userinfo_url = disco["userinfo_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("userinfo endpoint missing"))?;
    let profile: Value = reqwest::Client::new()
        .get(userinfo_url)
        .bearer_auth(access)
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let sub = profile["sub"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("userinfo missing sub"))?
        .to_string();
    let id_token = token["id_token"].as_str().unwrap_or("").to_string();
    let sid = crate::oauth::jwt_payload(&id_token)
        .and_then(|payload| payload["sid"].as_str().map(str::to_string));
    Ok(OAuthIdentity { sub, sid, id_token })
}

async fn oauth_unlink(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    sqlx::query(r#"UPDATE "user" SET "oauthId" = NULL WHERE id = $1"#)
        .bind(auth.user.id)
        .execute(&state.pool)
        .await
        .map_err(crate::error::db)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn oauth_backchannel(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<StatusCode, ApiError> {
    let config = state.config().await;
    if !dto::bool_at(&config, &["oauth", "enabled"], false) {
        return Err(ApiError::bad_request(
            "Received backchannel logout request but OAuth is not enabled",
        ));
    }
    let token = body["logout_token"]
        .as_str()
        .ok_or_else(|| ApiError::bad_request("logout_token is required"))?;
    let issuer = dto::str_at(&config, &["oauth", "issuerUrl"]);
    let disco: Value = reqwest::Client::new()
        .get(format!("{issuer}/.well-known/openid-configuration"))
        .send()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .json()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let jwks = disco["jwks_uri"].as_str().unwrap_or("");
    let issuer_claim = disco["issuer"].as_str().unwrap_or(&issuer);
    let claims = crate::oauth::logout_claims(
        token,
        issuer_claim,
        &dto::str_at(&config, &["oauth", "clientId"]),
        &dto::str_at(&config, &["oauth", "clientSecret"]),
        jwks,
    )
    .await
    .map_err(ApiError::bad_request)?;
    let ended = lightbox_db::invalidate_oauth_sessions(
        &state.pool,
        claims.sid.as_deref(),
        claims.sub.as_deref(),
    )
    .await
    .map_err(crate::error::db)?;
    for (session_id, user_id) in ended {
        let _ = state
            .hub
            .emit_user(
                &user_id.to_string(),
                "on_session_delete",
                &session_id.to_string(),
            )
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn get_meta(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(key): Path<String>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    system_metadata(&state.pool, &key)
        .await
        .map_err(crate::error::db)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found(key))
}

async fn put_meta(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin()?;
    set_system_metadata(&state.pool, &key, body.clone())
        .await
        .map_err(crate::error::db)?;
    Ok(Json(body))
}

async fn load_visible(
    state: &AppState,
    auth: &AuthUser,
    id: Uuid,
) -> Result<lightbox_db::AssetRecord, ApiError> {
    if !can_view_asset(
        &state.pool,
        auth.user.id,
        id,
        auth.link.as_ref().map(|link| link.id),
    )
    .await
    .map_err(crate::error::db)?
    {
        return Err(ApiError::forbidden("asset access denied"));
    }
    asset_by_id(&state.pool, id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(|| ApiError::not_found("asset"))
}

fn show_exif(auth: &AuthUser) -> bool {
    auth.link
        .as_ref()
        .map(|link| link.show_exif)
        .unwrap_or(true)
}

async fn assets_json(
    state: &AppState,
    ids: &[Uuid],
    owner: bool,
    exif: bool,
) -> Result<Vec<Value>, ApiError> {
    let assets = assets_by_ids(&state.pool, ids)
        .await
        .map_err(crate::error::db)?;
    let people = people_for_assets(&state.pool, ids)
        .await
        .map_err(crate::error::db)?;
    let tags = tags_for_assets(&state.pool, ids)
        .await
        .map_err(crate::error::db)?;
    let mut ordered = Vec::new();
    for id in ids {
        let Some(asset) = assets.iter().find(|asset| asset.id == *id) else {
            continue;
        };
        let stack = if let Some(stack_id) = asset.stack_id {
            lightbox_db::stack_info(&state.pool, stack_id)
                .await
                .map_err(crate::error::db)?
        } else {
            None
        };
        ordered.push(dto::asset_json(AssetView {
            asset,
            people: people
                .iter()
                .filter(|(asset_id, _)| asset_id == id)
                .map(|(_, person)| dto::person_json(person))
                .collect(),
            tags: tags
                .iter()
                .filter(|(asset_id, _)| asset_id == id)
                .map(|(_, tag)| dto::tag_json(tag))
                .collect(),
            stack,
            owner,
            exif,
        }));
    }
    Ok(ordered)
}

fn text(body: &Value, key: &str) -> Result<String, ApiError> {
    body.get(key)
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ApiError::bad_request(format!("{key} is required")))
}

fn uuids(value: &Value) -> Vec<Uuid> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("id").and_then(|id| id.as_str()))
                })
                .filter_map(|text| Uuid::parse_str(text).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn library_exclusions(value: &Value) -> Vec<String> {
    let given = strings(value);
    if !given.is_empty() {
        return given;
    }
    [
        "**/@eaDir/**",
        "**/._*",
        "**/#recycle/**",
        "**/#snapshot/**",
        "**/.stversions/**",
        "**/.stfolder/**",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn flag(query: &HashMap<String, String>, key: &str) -> Option<bool> {
    query.get(key).map(|value| value == "true" || value == "1")
}

fn like_filter(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(format!("%{text}%"));
    }
    if let Some(text) = value.get("startsWith").and_then(|v| v.as_str()) {
        return Some(format!("{text}%"));
    }
    if let Some(text) = value.get("eq").and_then(|v| v.as_str()) {
        return Some(text.to_string());
    }
    value
        .get("like")
        .and_then(|v| v.as_str())
        .map(|text| format!("%{text}%"))
}

fn eq_filter(value: &Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| value.get("eq").and_then(|v| v.as_str()))
        .map(str::to_string)
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < 4 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

async fn stream_to_file(
    mut field: axum::extract::multipart::Field<'_>,
    dest: &std::path::Path,
) -> Result<([u8; 20], u64), ApiError> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut hasher = Sha1::new();
    let mut size = 0u64;
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        hasher.update(&chunk);
        size += chunk.len() as u64;
        file.write_all(&chunk)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    file.flush()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok((hasher.finalize().into(), size))
}

fn disk_space(path: &std::path::Path) -> (u64, u64, u64) {
    let total = fs2::total_space(path).unwrap_or(0);
    let free = fs2::available_space(path).unwrap_or(0);
    (total, total.saturating_sub(free), free)
}

const ASSET_EXIF_SQL: &str = r#"
SELECT e."updateId", json_build_object(
    'assetId', e."assetId", 'description', e.description, 'exifImageWidth', e."exifImageWidth",
    'exifImageHeight', e."exifImageHeight", 'fileSizeInByte', e."fileSizeInByte", 'orientation', e.orientation,
    'dateTimeOriginal', to_char(e."dateTimeOriginal" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'modifyDate', to_char(e."modifyDate" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), 'timeZone', e."timeZone",
    'city', e.city, 'state', e.state, 'country', e.country, 'make', e.make, 'model', e.model,
    'lensModel', e."lensModel", 'fNumber', e."fNumber", 'focalLength', e."focalLength", 'iso', e.iso,
    'exposureTime', e."exposureTime", 'latitude', e.latitude, 'longitude', e.longitude,
    'projectionType', e."projectionType", 'rating', e.rating, 'fps', e.fps
)
FROM asset_exif e JOIN asset a ON a.id = e."assetId"
WHERE a."ownerId" = $1 AND e."updateId" > $2 AND e."updateId" <= $3
ORDER BY e."updateId"
"#;

const AUTH_USER_SQL: &str = r#"
SELECT u."updateId", json_build_object(
    'id', u.id, 'name', u.name, 'email', u.email, 'avatarColor', u."avatarColor",
    'deletedAt', to_char(u."deletedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'hasProfileImage', u."profileImagePath" <> '',
    'profileChangedAt', to_char(u."profileChangedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'isAdmin', u."isAdmin",
    'pinCode', u."pinCode" IS NOT NULL, 'oauthId', u."oauthId", 'storageLabel', u."storageLabel",
    'quotaSizeInBytes', u."quotaSizeInBytes", 'quotaUsageInBytes', u."quotaUsageInBytes"
)
FROM "user" u
WHERE (u.id = $1 OR u.id IN (SELECT "sharedById" FROM partner WHERE "sharedWithId" = $1 UNION SELECT "sharedWithId" FROM partner WHERE "sharedById" = $1))
  AND u."updateId" > $2 AND u."updateId" <= $3
ORDER BY u."updateId"
"#;

const ALBUM_SQL: &str = r#"
SELECT a."updateId", json_build_object(
    'id', a.id, 'name', a."albumName", 'description', a.description,
    'createdAt', to_char(a."createdAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'updatedAt', to_char(a."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'thumbnailAssetId', a."albumThumbnailAssetId", 'isActivityEnabled', a."isActivityEnabled", 'order', a."order"
)
FROM album a JOIN album_user au ON au."albumId" = a.id AND au."userId" = $1
WHERE a."updateId" > $2 AND a."updateId" <= $3
ORDER BY a."updateId"
"#;

const ALBUM_USER_SQL: &str = r#"
SELECT au."updateId", json_build_object('albumId', au."albumId", 'userId', au."userId", 'role', au.role::text)
FROM album_user au JOIN album_user me ON me."albumId" = au."albumId" AND me."userId" = $1
WHERE au."updateId" > $2 AND au."updateId" <= $3
ORDER BY au."updateId"
"#;

const ALBUM_ASSET_SQL: &str = r#"
SELECT aa."updateId", json_build_object('albumId', aa."albumId", 'assetId', aa."assetId")
FROM album_asset aa JOIN album_user me ON me."albumId" = aa."albumId" AND me."userId" = $1
WHERE aa."updateId" > $2 AND aa."updateId" <= $3
ORDER BY aa."updateId"
"#;

const PERSON_SQL: &str = r#"
SELECT p."updateId", json_build_object(
    'id', p."personGroupId",
    'createdAt', to_char(p."createdAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'updatedAt', to_char(p."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'ownerId', p."ownerId",
    'name', p.name, 'birthDate', to_char(p."birthDate", 'YYYY-MM-DD'), 'isHidden', p."isHidden", 'isFavorite', p."isFavorite",
    'color', p.color, 'faceAssetId', p."faceAssetId"
)
FROM person p WHERE p."ownerId" = $1 AND p."updateId" > $2 AND p."updateId" <= $3
ORDER BY p."updateId"
"#;

const FACE_SQL: &str = r#"
SELECT f."updateId", json_build_object(
    'id', f.id, 'assetId', f."assetId", 'personId', f."personGroupId", 'imageWidth', f."imageWidth",
    'imageHeight', f."imageHeight", 'boundingBoxX1', f."boundingBoxX1", 'boundingBoxY1', f."boundingBoxY1",
    'boundingBoxX2', f."boundingBoxX2", 'boundingBoxY2', f."boundingBoxY2", 'sourceType', f."sourceType"::text,
    'deletedAt', to_char(f."deletedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), 'isVisible', f."isVisible"
)
FROM asset_face f WHERE f."ownerId" = $1 AND f."updateId" > $2 AND f."updateId" <= $3
ORDER BY f."updateId"
"#;

const PARTNER_SQL: &str = r#"
SELECT p."updateId", json_build_object('sharedById', p."sharedById", 'sharedWithId', p."sharedWithId", 'inTimeline', p."inTimeline")
FROM partner p WHERE (p."sharedById" = $1 OR p."sharedWithId" = $1) AND p."updateId" > $2 AND p."updateId" <= $3
ORDER BY p."updateId"
"#;

const STACK_SQL: &str = r#"
SELECT s."updateId", json_build_object('id', s.id,
    'createdAt', to_char(s."createdAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'updatedAt', to_char(s."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
    'primaryAssetId', s."primaryAssetId", 'ownerId', s."ownerId")
FROM stack s WHERE s."ownerId" = $1 AND s."updateId" > $2 AND s."updateId" <= $3
ORDER BY s."updateId"
"#;

const METADATA_SQL: &str = r#"
SELECT m."updateId", json_build_object('userId', m."userId", 'key', m.key, 'value', m.value)
FROM user_metadata m WHERE m."userId" = $1 AND m."updateId" > $2 AND m."updateId" <= $3
ORDER BY m."updateId"
"#;

#[cfg(test)]
mod tests {
    use super::release_is_newer;

    #[test]
    fn a_newer_release_is_above_v3_4_2() {
        assert!(!release_is_newer("v3.4.2"));
        assert!(!release_is_newer("v3.4.1"));
        assert!(release_is_newer("v3.4.3"));
        assert!(release_is_newer("v3.5.0"));
        assert!(release_is_newer("v4.0.0"));
    }
}
