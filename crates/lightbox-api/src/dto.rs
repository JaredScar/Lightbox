use chrono::{DateTime, Utc};
use lightbox_db::{iso, AlbumRow, AlbumUserRow, AssetRecord, PersonRow, TagRow, UserRecord};
use lightbox_media::encode_b64;
use serde_json::{json, Value};
use uuid::Uuid;

const COLORS: &[&str] = &[
    "primary", "pink", "red", "yellow", "blue", "green", "purple", "orange", "gray", "amber",
];

pub fn avatar_color(email: &str, stored: Option<&str>) -> &'static str {
    if let Some(stored) = stored {
        if let Some(color) = COLORS.iter().find(|color| **color == stored) {
            return color;
        }
    }
    let sum: u32 = email.chars().map(|c| c as u32).sum();
    COLORS[(sum as usize) % COLORS.len()]
}

pub fn user_public(user: &UserRecord) -> Value {
    json!({
        "id": user.id,
        "name": user.name,
        "email": user.email,
        "profileImagePath": user.profile_image_path,
        "avatarColor": avatar_color(&user.email, user.avatar_color.as_deref()),
        "profileChangedAt": iso(user.profile_changed_at),
    })
}

pub fn user_admin(user: &UserRecord) -> Value {
    let mut value = user_public(user);
    let extra = json!({
        "clusterGroupId": user.cluster_group_id,
        "storageLabel": user.storage_label,
        "shouldChangePassword": user.should_change_password,
        "isAdmin": user.is_admin,
        "createdAt": iso(user.created_at),
        "deletedAt": user.deleted_at.map(iso),
        "updatedAt": iso(user.updated_at),
        "oauthId": user.oauth_id.clone().unwrap_or_default(),
        "quotaSizeInBytes": user.quota_size_in_bytes,
        "quotaUsageInBytes": user.quota_usage_in_bytes,
        "status": user.status,
        "license": null,
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, item) in extra {
            base.insert(key.clone(), item.clone());
        }
    }
    value
}

pub fn person_json(person: &PersonRow) -> Value {
    json!({
        "id": person.id,
        "name": person.name,
        "birthDate": person.birth_date,
        "thumbnailPath": person.thumbnail_path,
        "isHidden": person.is_hidden,
        "updatedAt": iso(person.updated_at),
        "isFavorite": person.is_favorite,
        "color": person.color,
        "otherPeople": [],
        "sharedBy": [],
        "sharedWith": [],
    })
}

pub fn tag_json(tag: &TagRow) -> Value {
    let name = tag.value.rsplit('/').next().unwrap_or(&tag.value);
    json!({
        "id": tag.id,
        "parentId": tag.parent_id,
        "name": name,
        "value": tag.value,
        "createdAt": iso(tag.created_at),
        "updatedAt": iso(tag.updated_at),
        "color": tag.color,
    })
}

pub fn album_json(album: &AlbumRow, users: &[AlbumUserRow], members: &[UserRecord]) -> Value {
    let album_users: Vec<Value> = users
        .iter()
        .map(|member| {
            let user = members.iter().find(|user| user.id == member.user_id);
            json!({
                "user": user.map(user_public).unwrap_or(json!({"id": member.user_id})),
                "role": member.role,
            })
        })
        .collect();
    json!({
        "id": album.id,
        "ownerId": album.owner_id,
        "albumName": album.name,
        "description": album.description.clone().unwrap_or_default(),
        "createdAt": iso(album.created_at),
        "updatedAt": iso(album.updated_at),
        "albumThumbnailAssetId": album.thumbnail_asset_id,
        "shared": album.user_count > 1,
        "albumUsers": album_users,
        "hasSharedLink": album.has_shared_link,
        "assetCount": album.asset_count,
        "isActivityEnabled": album.is_activity_enabled,
        "order": album.album_order,
    })
}

pub struct AssetView<'a> {
    pub asset: &'a AssetRecord,
    pub people: Vec<Value>,
    pub tags: Vec<Value>,
    pub stack: Option<(Uuid, Uuid, i64)>,
    pub owner: bool,
    pub exif: bool,
}

pub fn asset_json(view: AssetView<'_>) -> Value {
    let asset = view.asset;
    if !view.exif {
        return json!({
            "id": asset.id,
            "type": asset.asset_type,
            "originalMimeType": mime_of(&asset.original_file_name),
            "thumbhash": asset.thumbhash.as_deref().map(encode_b64),
            "localDateTime": iso(asset.local_date_time),
            "duration": asset.duration,
            "livePhotoVideoId": asset.live_photo_video_id,
            "hasMetadata": false,
            "width": asset.width,
            "height": asset.height,
        });
    }
    let mut body = json!({
        "id": asset.id,
        "type": asset.asset_type,
        "thumbhash": asset.thumbhash.as_deref().map(encode_b64),
        "originalMimeType": mime_of(&asset.original_file_name),
        "localDateTime": iso(asset.local_date_time),
        "duration": asset.duration,
        "livePhotoVideoId": asset.live_photo_video_id,
        "hasMetadata": true,
        "width": asset.width,
        "height": asset.height,
        "createdAt": iso(asset.created_at),
        "ownerId": asset.owner_id,
        "libraryId": asset.library_id,
        "originalPath": asset.original_path,
        "originalFileName": asset.original_file_name,
        "fileCreatedAt": iso(asset.file_created_at),
        "fileModifiedAt": iso(asset.file_modified_at),
        "updatedAt": iso(asset.updated_at),
        "isFavorite": if view.owner { asset.is_favorite } else { false },
        "isArchived": asset.visibility == "archive",
        "isTrashed": asset.deleted_at.is_some(),
        "isOffline": asset.is_offline,
        "visibility": asset.visibility,
        "exifInfo": exif_json(asset),
        "tags": view.tags,
        "people": view.people,
        "checksum": encode_b64(&asset.checksum),
        "duplicateId": asset.duplicate_id,
        "resized": true,
        "isEdited": asset.is_edited,
    });
    if view.owner {
        body["owner"] = user_stub(asset);
    }
    if let Some((id, primary, count)) = view.stack {
        body["stack"] = json!({ "id": id, "primaryAssetId": primary, "assetCount": count });
    }
    body
}

fn user_stub(asset: &AssetRecord) -> Value {
    json!({
        "id": asset.owner_id,
        "name": asset.owner_name,
        "email": asset.owner_email,
        "profileImagePath": asset.owner_profile_image_path,
        "avatarColor": avatar_color(&asset.owner_email, asset.owner_avatar_color.as_deref()),
        "profileChangedAt": iso(asset.owner_profile_changed_at),
    })
}

fn exif_json(asset: &AssetRecord) -> Value {
    json!({
        "make": asset.make,
        "model": asset.model,
        "exifImageWidth": asset.exif_width,
        "exifImageHeight": asset.exif_height,
        "fileSizeInByte": asset.file_size,
        "orientation": asset.orientation,
        "dateTimeOriginal": asset.date_time_original.map(iso),
        "modifyDate": asset.modify_date.map(iso),
        "timeZone": asset.time_zone,
        "lensModel": asset.lens_model,
        "fNumber": asset.f_number,
        "focalLength": asset.focal_length,
        "iso": asset.iso,
        "exposureTime": asset.exposure_time,
        "latitude": asset.latitude,
        "longitude": asset.longitude,
        "city": asset.city,
        "state": asset.state,
        "country": asset.country,
        "description": asset.description.clone().unwrap_or_default(),
        "projectionType": asset.projection_type,
        "rating": asset.rating,
    })
}

pub fn mime_of(file_name: &str) -> String {
    mime_guess::from_path(file_name)
        .first_or_octet_stream()
        .to_string()
}

pub fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.fZ")
                .ok()
                .map(|dt| dt.and_utc())
        })
}

pub fn ack(kind: &str, id: Uuid) -> String {
    format!("{kind}|{id}")
}

pub fn ack_id(ack: &str) -> Uuid {
    ack.split('|')
        .nth(1)
        .and_then(|part| Uuid::parse_str(part).ok())
        .unwrap_or(Uuid::nil())
}

pub fn deep_merge(base: &mut Value, overlay: &Value) {
    match (base, overlay) {
        (Value::Object(base), Value::Object(overlay)) => {
            for (key, value) in overlay {
                deep_merge(base.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (base, overlay) => *base = overlay.clone(),
    }
}

pub fn default_system_config(ml_url: &str) -> Value {
    json!({
        "passwordLogin": { "enabled": true },
        "trash": { "enabled": true, "days": 30 },
        "user": { "deleteDelay": 7 },
        "storageTemplate": {
            "enabled": false,
            "template": "{{y}}/{{y}}-{{MM}}-{{dd}}/{{filename}}",
            "hashVerificationEnabled": true
        },
        "image": {
            "thumbnail": { "format": "webp", "size": 250, "quality": 80, "progressive": false },
            "preview": { "format": "jpeg", "size": 1440, "quality": 80, "progressive": false },
            "colorspace": "p3",
            "extractEmbedded": false,
            "fullsize": { "enabled": false, "format": "jpeg", "quality": 80, "progressive": false }
        },
        "machineLearning": {
            "enabled": true,
            "urls": [ml_url],
            "clip": { "enabled": true, "modelName": "ViT-B-32__openai" },
            "facialRecognition": {
                "enabled": true,
                "modelName": "buffalo_l",
                "minScore": 0.7,
                "maxDistance": 0.5,
                "minFaces": 3
            },
            "duplicateDetection": { "enabled": true, "maxDistance": 0.01 },
            "ocr": { "enabled": true, "modelName": "PP-OCRv5_mobile" }
        },
        "map": {
            "enabled": true,
            "lightStyle": "https://tiles.immich.cloud/v1/style/light.json",
            "darkStyle": "https://tiles.immich.cloud/v1/style/dark.json"
        },
        "oauth": {
            "enabled": false,
            "autoLaunch": false,
            "buttonText": "Login with OAuth",
            "issuerUrl": "",
            "clientId": "",
            "clientSecret": "",
            "scope": "openid email profile",
            "autoRegister": true,
            "mobileRedirectUri": "",
            "storageLabelClaim": "preferred_username"
        },
        "passkey": { "enabled": false },
        "server": { "externalDomain": "", "loginPageMessage": "", "publicUsers": true },
        "ffmpeg": {
            "crf": 23,
            "threads": 0,
            "preset": "ultrafast",
            "targetVideoCodec": "h264",
            "acceptedVideoCodecs": ["h264"],
            "targetAudioCodec": "aac",
            "acceptedAudioCodecs": ["aac", "mp3", "opus"],
            "acceptedContainers": ["mov", "ogg", "webm"],
            "targetResolution": "720",
            "maxBitrate": "0",
            "bframes": -1,
            "refs": 0,
            "gopSize": 0,
            "temporalAQ": false,
            "cqMode": "auto",
            "twoPass": false,
            "preferredHwDevice": "auto",
            "transcode": "required",
            "tonemap": "hable",
            "accel": "disabled",
            "accelDecode": true,
            "realtime": {
                "enabled": false,
                "videoCodecs": ["h264", "hevc"],
                "resolutions": [480, 720, 1080]
            }
        },
        "job": {
            "thumbnailGeneration": { "concurrency": 3 },
            "metadataExtraction": { "concurrency": 5 },
            "videoConversion": { "concurrency": 1 },
            "faceDetection": { "concurrency": 2 },
            "smartSearch": { "concurrency": 2 },
            "backgroundTask": { "concurrency": 5 },
            "ocr": { "concurrency": 1 }
        },
        "library": { "watch": { "enabled": false }, "scan": { "enabled": true } },
        "notifications": {
            "smtp": {
                "enabled": false,
                "from": "",
                "replyTo": "",
                "transport": {
                    "ignoreCert": false,
                    "host": "",
                    "port": 587,
                    "secure": false,
                    "username": "",
                    "password": ""
                }
            }
        },
        "templates": {
            "email": {
                "welcomeTemplate": "",
                "albumInviteTemplate": "",
                "albumUpdateTemplate": ""
            }
        },
        "reverseGeocoding": { "enabled": true },
        "metadata": { "faces": { "import": false } },
        "theme": { "customCss": "" },
        "backup": { "database": { "enabled": true } },
        "newVersionCheck": { "enabled": true, "channel": "stable" }
    })
}

pub fn public_config(config: &Value) -> Value {
    json!({
        "ffmpeg": { "realtime": { "enabled": bool_at(config, &["ffmpeg", "realtime", "enabled"], false) } },
        "map": {
            "enabled": bool_at(config, &["map", "enabled"], true),
            "lightStyle": str_at(config, &["map", "lightStyle"]),
            "darkStyle": str_at(config, &["map", "darkStyle"]),
        },
        "oauth": {
            "autoLaunch": bool_at(config, &["oauth", "autoLaunch"], false),
            "buttonText": str_at(config, &["oauth", "buttonText"]),
            "enabled": bool_at(config, &["oauth", "enabled"], false),
        },
        "passkey": { "enabled": bool_at(config, &["passkey", "enabled"], false) },
        "passwordLogin": { "enabled": bool_at(config, &["passwordLogin", "enabled"], true) },
        "server": { "loginPageMessage": str_at(config, &["server", "loginPageMessage"]) },
    })
}

fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(value, |current, key| current.get(*key))
}

pub fn bool_at(value: &Value, path: &[&str], default: bool) -> bool {
    at(value, path).and_then(Value::as_bool).unwrap_or(default)
}

pub fn str_at(value: &Value, path: &[&str]) -> String {
    at(value, path)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn f64_at(value: &Value, path: &[&str], default: f64) -> f64 {
    at(value, path).and_then(Value::as_f64).unwrap_or(default)
}

pub fn i64_at(value: &Value, path: &[&str], default: i64) -> i64 {
    at(value, path).and_then(Value::as_i64).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_color_is_stable() {
        assert_eq!(
            avatar_color("ada@example.com", None),
            avatar_color("ada@example.com", None)
        );
        assert_eq!(avatar_color("ada@example.com", Some("pink")), "pink");
    }

    #[test]
    fn ack_round_trip() {
        let id = Uuid::nil();
        assert_eq!(ack_id(&ack("AssetV2", id)), id);
    }

    #[test]
    fn merge_keeps_defaults() {
        let mut base = json!({"oauth": {"enabled": false, "clientSecret": ""}});
        deep_merge(&mut base, &json!({"oauth": {"enabled": true}}));
        assert_eq!(base["oauth"]["enabled"], true);
        assert_eq!(base["oauth"]["clientSecret"], "");
    }
}
