//! Extism host for custom workflow plugins.
//!
//! Core methods stay in `core_plugin`. A plugin with wasm bytes is loaded for
//! the step and called with the v3.4.2 `WorkflowEventPayload`. Host functions
//! match `workflow-execution.service.ts`.

use std::sync::OnceLock;

use extism::{host_fn, PluginBuilder, UserData, ValType};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use lightbox_db::{add_album_assets, create_album, lock_exif, tag_assets, update_asset_fields};

use crate::core_plugin::StepResult;
use crate::state::AppState;

struct HostState {
    app: AppState,
    allowed: Vec<String>,
    hosts_enabled: bool,
}

fn secret() -> &'static str {
    static SECRET: OnceLock<String> = OnceLock::new();
    SECRET.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

#[derive(Serialize, Deserialize)]
struct PluginClaims {
    #[serde(rename = "userId")]
    user_id: String,
}

fn sign_user(user_id: Uuid) -> Result<String, String> {
    encode(
        &Header::new(Algorithm::HS256),
        &PluginClaims {
            user_id: user_id.to_string(),
        },
        &EncodingKey::from_secret(secret().as_bytes()),
    )
    .map_err(|error| error.to_string())
}

fn user_from_token(token: &str) -> Result<Uuid, String> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = false;
    validation.required_spec_claims.clear();
    let data = decode::<PluginClaims>(
        token,
        &DecodingKey::from_secret(secret().as_bytes()),
        &validation,
    )
    .map_err(|_| "Invalid token".to_string())?;
    Uuid::parse_str(&data.claims.user_id).map_err(|_| "Invalid token".to_string())
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    state: &AppState,
    owner_id: Uuid,
    asset_id: Uuid,
    workflow_id: Uuid,
    step_id: Uuid,
    method: &str,
    config: &Value,
    trigger: &str,
) -> Result<StepResult, String> {
    let row: Option<(Vec<u8>, String, bool, Vec<String>)> = sqlx::query_as(
        r#"
        SELECT p."wasmBytes", m.name, m."hostFunctions", m."allowedHosts"
        FROM workflow_step s
        JOIN plugin_method m ON m.id = s."pluginMethodId"
        JOIN plugin p ON p.id = m."pluginId" AND p.enabled
        WHERE s.id = $1
        "#,
    )
    .bind(step_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|error| error.to_string())?;
    let Some((wasm, method_name, hosts, allowed)) = row else {
        return Err(format!(
            "workflow method {method} is not a core plugin action"
        ));
    };
    if wasm.is_empty() {
        return Err(format!(
            "workflow method {method} is not a core plugin action"
        ));
    }
    let asset = asset_payload(&state.pool, asset_id, trigger)
        .await
        .map_err(|error| error.to_string())?;
    let payload = json!({
        "trigger": trigger,
        "type": "AssetV1",
        "config": config,
        "workflow": {
            "id": workflow_id,
            "authToken": sign_user(owner_id)?,
            "stepId": step_id,
        },
        "data": { "asset": asset },
    });
    let input = payload.to_string();
    let host = UserData::new(HostState {
        app: state.clone(),
        allowed,
        hosts_enabled: hosts,
    });
    let output = tokio::task::block_in_place(|| {
        let mut plugin = PluginBuilder::new(wasm)
            .with_wasi(true)
            .with_function(
                "searchAlbums",
                [ValType::I64],
                [ValType::I64],
                host.clone(),
                search_albums,
            )
            .with_function(
                "createAlbum",
                [ValType::I64],
                [ValType::I64],
                host.clone(),
                create_album_fn,
            )
            .with_function(
                "addAssetsToAlbum",
                [ValType::I64],
                [ValType::I64],
                host.clone(),
                add_assets_to_album,
            )
            .with_function(
                "addAssetsToAlbums",
                [ValType::I64],
                [ValType::I64],
                host.clone(),
                add_assets_to_albums,
            )
            .with_function(
                "httpRequest",
                [ValType::I64],
                [ValType::I64],
                host.clone(),
                http_request,
            )
            .with_function(
                "bulkTagAssets",
                [ValType::I64],
                [ValType::I64],
                host,
                bulk_tag_assets,
            )
            .build()
            .map_err(|error| format!("plugin {method_name} failed to load: {error}"))?;
        plugin
            .call::<&str, String>(&method_name, &input)
            .map_err(|error| format!("plugin {method_name} failed: {error}"))
    })?;
    let result: Value = if output.is_empty() {
        json!({})
    } else {
        serde_json::from_str(&output).unwrap_or_else(|_| json!({}))
    };
    if let Some(changes) = result.get("changes") {
        apply_changes(&state.pool, asset_id, changes).await?;
    }
    Ok(StepResult {
        halt: result["workflow"]["continue"].as_bool() == Some(false),
        config: result.get("config").cloned(),
        albums_added: Vec::new(),
    })
}

async fn asset_payload(pool: &PgPool, asset_id: Uuid, trigger: &str) -> Result<Value, sqlx::Error> {
    let ocr = trigger == "AssetOcrExtraction";
    let row: Option<Value> = sqlx::query_scalar(
        r#"
        SELECT jsonb_build_object(
            'id', a.id,
            'ownerId', a."ownerId",
            'stackId', a."stackId",
            'livePhotoVideoId', a."livePhotoVideoId",
            'libraryId', a."libraryId",
            'duplicateId', a."duplicateId",
            'createdAt', to_char(a."createdAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'updatedAt', to_char(a."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'deletedAt', to_char(a."deletedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'fileCreatedAt', to_char(a."fileCreatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'fileModifiedAt', to_char(a."fileModifiedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'localDateTime', to_char(a."localDateTime" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
            'type', a.type,
            'status', a.status,
            'visibility', a.visibility,
            'duration', a.duration,
            'checksum', encode(a.checksum, 'base64'),
            'originalPath', a."originalPath",
            'originalFileName', a."originalFileName",
            'isOffline', a."isOffline",
            'isFavorite', a."isFavorite",
            'isExternal', a."isExternal",
            'isEdited', a."isEdited",
            'exifInfo', (
                SELECT jsonb_build_object(
                    'make', e.make,
                    'model', e.model,
                    'orientation', e.orientation,
                    'dateTimeOriginal', to_char(e."dateTimeOriginal" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
                    'modifyDate', to_char(e."modifyDate" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
                    'exifImageWidth', e."exifImageWidth",
                    'exifImageHeight', e."exifImageHeight",
                    'fileSizeInByte', e."fileSizeInByte",
                    'lensModel', e."lensModel",
                    'fNumber', e."fNumber",
                    'focalLength', e."focalLength",
                    'iso', e.iso,
                    'latitude', e.latitude,
                    'longitude', e.longitude,
                    'city', e.city,
                    'state', e.state,
                    'country', e.country,
                    'description', e.description,
                    'fps', e.fps,
                    'exposureTime', e."exposureTime",
                    'livePhotoCID', e."livePhotoCID",
                    'timeZone', e."timeZone",
                    'projectionType', e."projectionType",
                    'profileDescription', e."profileDescription",
                    'colorspace', e.colorspace,
                    'bitsPerSample', e."bitsPerSample",
                    'autoStackId', e."autoStackId",
                    'rating', e.rating,
                    'tags', e.tags,
                    'updatedAt', to_char(e."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')
                )
                FROM asset_exif e WHERE e."assetId" = a.id
            ),
            'tags', COALESCE((
                SELECT jsonb_agg(jsonb_build_object(
                    'id', t.id,
                    'value', t.value,
                    'createdAt', to_char(t."createdAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
                    'updatedAt', to_char(t."updatedAt" AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
                    'color', t.color,
                    'parentId', t."parentId"
                ))
                FROM tag_asset ta
                JOIN tag t ON t.id = ta."tagId"
                WHERE ta."assetId" = a.id
            ), '[]'::jsonb),
            'ocr', CASE WHEN $2 THEN COALESCE((
                SELECT jsonb_agg(jsonb_build_object('text', o.text, 'textScore', o."textScore", 'boxScore', o."boxScore"))
                FROM asset_ocr o
                WHERE o."assetId" = a.id AND o."isVisible"
            ), '[]'::jsonb) ELSE NULL END
        )
        FROM asset a
        WHERE a.id = $1
        "#,
    )
    .bind(asset_id)
    .bind(ocr)
    .fetch_optional(pool)
    .await?;
    Ok(row.unwrap_or_else(|| json!({})))
}

async fn apply_changes(pool: &PgPool, asset_id: Uuid, changes: &Value) -> Result<(), String> {
    let asset = &changes["asset"];
    if asset.is_null() {
        return Ok(());
    }
    update_asset_fields(
        pool,
        asset_id,
        asset["isFavorite"].as_bool(),
        asset["visibility"].as_str().map(str::to_string),
        None,
        None,
        None,
    )
    .await
    .map_err(|error| error.to_string())?;
    let exif = &asset["exifInfo"];
    if exif.is_null() {
        return Ok(());
    }
    let mut locks = Vec::new();
    if exif.get("description").is_some() {
        locks.push("description".to_string());
    }
    if exif.get("dateTimeOriginal").is_some() {
        locks.push("dateTimeOriginal".to_string());
    }
    if exif.get("latitude").is_some() {
        locks.push("latitude".to_string());
    }
    if exif.get("longitude").is_some() {
        locks.push("longitude".to_string());
    }
    if exif.get("rating").is_some() {
        locks.push("rating".to_string());
    }
    if locks.is_empty() {
        return Ok(());
    }
    let when = exif["dateTimeOriginal"]
        .as_str()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&chrono::Utc));
    lock_exif(
        pool,
        asset_id,
        exif["description"].as_str().map(str::to_string),
        when,
        exif["latitude"].as_f64(),
        exif["longitude"].as_f64(),
        exif["rating"].as_i64().map(|rating| Some(rating as i32)),
        exif["timeZone"].as_str().map(str::to_string),
        &locks,
    )
    .await
    .map_err(|error| error.to_string())
}

fn host_error(status: u16, message: &str) -> String {
    json!({ "success": false, "status": status, "message": message }).to_string()
}

fn host_ok(response: Value) -> String {
    json!({ "success": true, "response": response }).to_string()
}

fn call_host(
    app: AppState,
    allowed: Vec<String>,
    hosts_enabled: bool,
    name: &str,
    input: &str,
) -> String {
    if !hosts_enabled {
        return host_error(
            500,
            "Calling host functions is not allowed without setting methods[].hostFunctions=true in the plugin manifest",
        );
    }
    let Ok(body) = serde_json::from_str::<Value>(input) else {
        return host_error(400, "Called host function without input");
    };
    let Some(token) = body["authToken"].as_str() else {
        return host_error(401, "authToken is required");
    };
    let user_id = match user_from_token(token) {
        Ok(user_id) => user_id,
        Err(error) => return host_error(401, &error),
    };
    let args = body["args"].as_array().cloned().unwrap_or_default();
    let result = tokio::runtime::Handle::current()
        .block_on(async move { dispatch(&app, user_id, name, &args, &allowed).await });
    match result {
        Ok(response) => host_ok(response),
        Err((status, message)) => host_error(status, &message),
    }
}

fn host_parts(
    user_data: &UserData<HostState>,
) -> Result<(AppState, Vec<String>, bool), extism::Error> {
    let cell = user_data.get()?;
    let state = cell
        .lock()
        .map_err(|error| extism::Error::msg(error.to_string()))?;
    Ok((
        state.app.clone(),
        state.allowed.clone(),
        state.hosts_enabled,
    ))
}

async fn dispatch(
    app: &AppState,
    user_id: Uuid,
    name: &str,
    args: &[Value],
    allowed: &[String],
) -> Result<Value, (u16, String)> {
    match name {
        "searchAlbums" => {
            let rows: Vec<(Uuid, String)> = sqlx::query_as(
                r#"
                SELECT a.id, a."albumName"
                FROM album a
                JOIN album_user u ON u."albumId" = a.id
                WHERE u."userId" = $1 AND a."deletedAt" IS NULL
                ORDER BY a."createdAt" DESC
                "#,
            )
            .bind(user_id)
            .fetch_all(&app.pool)
            .await
            .map_err(|error| (500, error.to_string()))?;
            Ok(Value::Array(
                rows.into_iter()
                    .map(|(id, name)| json!({ "id": id, "albumName": name }))
                    .collect(),
            ))
        }
        "createAlbum" => {
            let dto = args.first().cloned().unwrap_or_else(|| json!({}));
            let name = dto["albumName"].as_str().unwrap_or("Untitled");
            let description = dto["description"]
                .as_str()
                .filter(|value| !value.is_empty());
            let asset_ids = uuid_list(dto.get("assetIds"));
            let id = create_album(&app.pool, user_id, name, description, &asset_ids)
                .await
                .map_err(|error| (500, error.to_string()))?;
            Ok(json!({ "id": id, "albumName": name }))
        }
        "addAssetsToAlbum" => {
            let album_id = args
                .first()
                .and_then(|value| value.as_str())
                .and_then(|value| Uuid::parse_str(value).ok())
                .ok_or_else(|| (400, "album id is required".to_string()))?;
            let asset_ids = uuid_list(
                args.get(1)
                    .and_then(|value| value.get("ids"))
                    .or_else(|| args.get(1).and_then(|value| value.get("assetIds"))),
            );
            let added = add_album_assets(&app.pool, album_id, &asset_ids)
                .await
                .map_err(|error| (500, error.to_string()))?;
            crate::album_notify::assets_added(app, user_id, album_id, &added).await;
            Ok(json!({ "id": album_id }))
        }
        "addAssetsToAlbums" => {
            let dto = args.first().cloned().unwrap_or_else(|| json!({}));
            let asset_ids = uuid_list(dto.get("assetIds"));
            for album_id in uuid_list(dto.get("albumIds")) {
                let added = add_album_assets(&app.pool, album_id, &asset_ids)
                    .await
                    .map_err(|error| (500, error.to_string()))?;
                crate::album_notify::assets_added(app, user_id, album_id, &added).await;
            }
            Ok(json!({ "success": true }))
        }
        "bulkTagAssets" => {
            let dto = args.first().cloned().unwrap_or_else(|| json!({}));
            let asset_ids = uuid_list(dto.get("assetIds"));
            let mut count = 0_i64;
            for tag_id in uuid_list(dto.get("tagIds")) {
                count += tag_assets(&app.pool, tag_id, &asset_ids)
                    .await
                    .map_err(|error| (500, error.to_string()))?;
            }
            Ok(json!({ "count": count }))
        }
        "httpRequest" => {
            let url = args
                .first()
                .and_then(|value| value.as_str())
                .ok_or_else(|| (400, "url is required".to_string()))?;
            let host = reqwest::Url::parse(url)
                .map_err(|error| (400, error.to_string()))?
                .host_str()
                .unwrap_or("")
                .to_string();
            if !is_allowed_host(&host, allowed) {
                return Err((
                    400,
                    "Hostname did not match any listed in methods[].allowedHosts in the plugin manifest".into(),
                ));
            }
            let options = args.get(1).cloned().unwrap_or_else(|| json!({}));
            let method = options["method"].as_str().unwrap_or("GET");
            let mut request =
                reqwest::Client::new().request(method.parse().unwrap_or(reqwest::Method::GET), url);
            if let Some(headers) = options["headers"].as_object() {
                for (key, value) in headers {
                    if let Some(text) = value.as_str() {
                        request = request.header(key, text);
                    }
                }
            }
            if let Some(body) = options["body"].as_str() {
                request = request.body(body.to_string());
            }
            let response = request
                .send()
                .await
                .map_err(|error| (500, error.to_string()))?;
            let status = response.status().as_u16();
            let ok = response.status().is_success();
            let body = response.text().await.unwrap_or_default();
            Ok(json!({ "ok": ok, "status": status, "body": body }))
        }
        _ => Err((500, format!("unknown host function {name}"))),
    }
}

fn uuid_list(value: Option<&Value>) -> Vec<Uuid> {
    value
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().and_then(|text| Uuid::parse_str(text).ok()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_allowed_host(hostname: &str, allowed: &[String]) -> bool {
    let target = hostname.to_ascii_lowercase();
    allowed.iter().any(|pattern| {
        let source = pattern
            .to_ascii_lowercase()
            .split('*')
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(".*");
        regex::Regex::new(&format!("^{source}$"))
            .map(|pattern| pattern.is_match(&target))
            .unwrap_or(false)
    })
}

host_fn!(search_albums(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "searchAlbums", &input))
});

host_fn!(create_album_fn(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "createAlbum", &input))
});

host_fn!(add_assets_to_album(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "addAssetsToAlbum", &input))
});

host_fn!(add_assets_to_albums(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "addAssetsToAlbums", &input))
});

host_fn!(http_request(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "httpRequest", &input))
});

host_fn!(bulk_tag_assets(user_data: HostState; input: String) -> String {
    let (pool, allowed, enabled) = host_parts(&user_data)?;
    Ok(call_host(pool, allowed, enabled, "bulkTagAssets", &input))
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_patterns_match_like_the_upstream_helper() {
        let allowed = vec!["*.immich.app".to_string(), "photos.example".to_string()];
        assert!(is_allowed_host("api.immich.app", &allowed));
        assert!(is_allowed_host("photos.example", &allowed));
        assert!(!is_allowed_host("evil.example", &allowed));
    }
}
