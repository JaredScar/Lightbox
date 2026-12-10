//! Built-in workflow actions from Immich v3.4.2 `packages/plugin-core`.
//!
//! The official plugin is Extism WebAssembly. These methods are the same
//! decisions, run in-process, so a library does not need the wasm runtime for
//! the core plugin. Any other method name is left to the caller.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{json, Value};
use uuid::Uuid;

use lightbox_db::{
    add_album_assets, album_owned_by_name, asset_by_id, create_album, ocr_lines, tag_assets,
    tags_for_assets, update_asset_fields, AssetRecord,
};

#[derive(Debug)]
pub struct StepResult {
    pub halt: bool,
    pub config: Option<Value>,
    pub albums_added: Vec<Uuid>,
}

fn idle() -> StepResult {
    StepResult {
        halt: false,
        config: None,
        albums_added: Vec::new(),
    }
}

pub async fn run_step(
    pool: &sqlx::PgPool,
    owner_id: Uuid,
    asset_id: Uuid,
    method: &str,
    config: &Value,
    trigger: &str,
) -> Result<StepResult, String> {
    let name = method.rsplit('#').next().unwrap_or(method);
    let asset = asset_by_id(pool, asset_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "asset not found".to_string())?;
    match name {
        "assetArchive" => set_visibility(&asset, config, "archive", pool).await,
        "assetLock" => set_visibility(&asset, config, "locked", pool).await,
        "assetVisibility" => {
            let visibility = config["visibility"].as_str().unwrap_or("timeline");
            update_asset_fields(
                pool,
                asset.id,
                None,
                Some(visibility.to_string()),
                None,
                None,
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(idle())
        }
        "assetFavorite" => {
            let target = !config["inverse"].as_bool().unwrap_or(false);
            if target != asset.is_favorite {
                update_asset_fields(pool, asset.id, Some(target), None, None, None, None)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok(idle())
        }
        "assetFileFilter" => {
            let value = if config["usePath"].as_bool().unwrap_or(false) {
                asset.original_path.as_str()
            } else {
                asset.original_file_name.as_str()
            };
            Ok(halt_unless(match_value(Some(value), config)))
        }
        "assetLocationFilter" => Ok(halt_unless(location_matches(&asset, config))),
        "assetExifFilter" => {
            let property = config["property"].as_str().unwrap_or("");
            Ok(halt_unless(match_value(
                exif_text(&asset, property).as_deref(),
                config,
            )))
        }
        "assetDateFilter" => Ok(halt_unless(date_matches(
            asset.local_date_time.naive_utc(),
            config,
        ))),
        "assetMissingTimeZoneFilter" => {
            let has_zone = asset
                .time_zone
                .as_deref()
                .is_some_and(|zone| !zone.is_empty());
            let needs_zone = config["inverse"].as_bool().unwrap_or(false);
            Ok(halt_unless(has_zone == needs_zone))
        }
        "assetTypeFilter" => {
            let allowed = config["allowedTypes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let matched = allowed
                .iter()
                .any(|item| item.as_str() == Some(asset.asset_type.as_str()));
            Ok(halt_unless(matched))
        }
        "assetTagFilter" => {
            let tags = tags_for_assets(pool, &[asset.id])
                .await
                .map_err(|e| e.to_string())?;
            let ids: Vec<String> = tags
                .into_iter()
                .map(|(_, tag)| tag.id.to_string())
                .collect();
            Ok(halt_unless(tag_matches(&ids, config)))
        }
        "assetOcrFilter" => {
            let lines = ocr_lines(pool, asset.id).await.map_err(|e| e.to_string())?;
            Ok(halt_unless(ocr_matches(&lines, config)))
        }
        "assetAddTags" => {
            for tag in config["tags"].as_array().cloned().unwrap_or_default() {
                let Some(tag_id) = tag.as_str().and_then(|text| Uuid::parse_str(text).ok()) else {
                    continue;
                };
                tag_assets(pool, tag_id, &[asset.id])
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok(idle())
        }
        "assetAddToAlbums" => add_to_albums(pool, owner_id, asset.id, config).await,
        "webhook" => {
            send_webhook(config, trigger, &asset).await?;
            Ok(idle())
        }
        "noop" => Ok(idle()),
        other => Err(format!(
            "workflow method {other} is not a core plugin action"
        )),
    }
}

fn halt_unless(continue_workflow: bool) -> StepResult {
    StepResult {
        halt: !continue_workflow,
        config: None,
        albums_added: Vec::new(),
    }
}

async fn set_visibility(
    asset: &AssetRecord,
    config: &Value,
    target: &str,
    pool: &sqlx::PgPool,
) -> Result<StepResult, String> {
    let inverse = config["inverse"].as_bool().unwrap_or(false);
    let next = if !inverse && asset.visibility != target {
        Some(target.to_string())
    } else if inverse && asset.visibility == target {
        Some("timeline".to_string())
    } else {
        None
    };
    if let Some(visibility) = next {
        update_asset_fields(pool, asset.id, None, Some(visibility), None, None, None)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(idle())
}

async fn add_to_albums(
    pool: &sqlx::PgPool,
    owner_id: Uuid,
    asset_id: Uuid,
    config: &Value,
) -> Result<StepResult, String> {
    let mut ids: Vec<Uuid> = config["albumIds"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_str().and_then(|text| Uuid::parse_str(text).ok()))
        .collect();
    let mut changed = false;
    let mut albums_added = Vec::new();
    if ids.is_empty() {
        let Some(name) = config["albumName"].as_str().filter(|name| !name.is_empty()) else {
            return Ok(idle());
        };
        let existing = album_owned_by_name(pool, owner_id, name)
            .await
            .map_err(|e| e.to_string())?;
        let album_id = if let Some(id) = existing {
            id
        } else {
            create_album(pool, owner_id, name, None, &[asset_id])
                .await
                .map_err(|e| e.to_string())?
        };
        if existing.is_some() {
            let inserted = add_album_assets(pool, album_id, &[asset_id])
                .await
                .map_err(|e| e.to_string())?;
            if !inserted.is_empty() {
                albums_added.push(album_id);
            }
        }
        ids.push(album_id);
        changed = true;
    } else if ids.len() == 1 {
        let inserted = add_album_assets(pool, ids[0], &[asset_id])
            .await
            .map_err(|e| e.to_string())?;
        if !inserted.is_empty() {
            albums_added.push(ids[0]);
        }
    } else {
        for album_id in &ids {
            let inserted = add_album_assets(pool, *album_id, &[asset_id])
                .await
                .map_err(|e| e.to_string())?;
            if !inserted.is_empty() {
                albums_added.push(*album_id);
            }
        }
    }
    let config = changed.then(|| {
        let mut next = config.clone();
        next["albumIds"] = json!(ids);
        next
    });
    Ok(StepResult {
        halt: false,
        config,
        albums_added,
    })
}

async fn send_webhook(config: &Value, trigger: &str, asset: &AssetRecord) -> Result<(), String> {
    let url = config["url"].as_str().unwrap_or("");
    if url.is_empty() {
        return Ok(());
    }
    let method = config["method"].as_str().unwrap_or("POST");
    let body = json!({
        "type": "AssetV1",
        "trigger": trigger,
        "data": { "asset": { "id": asset.id } },
    });
    let client = reqwest::Client::new();
    let mut request = client.request(method.parse().unwrap_or(reqwest::Method::POST), url);
    if let (Some(name), Some(value)) = (
        config["headerName"].as_str(),
        config["headerValue"].as_str(),
    ) {
        request = request.header(name, value);
    }
    request
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn match_value(value: Option<&str>, config: &Value) -> bool {
    let pattern = config["pattern"].as_str().unwrap_or("");
    let match_type = config["matchType"].as_str().unwrap_or("contains");
    let case_sensitive = config["caseSensitive"].as_bool().unwrap_or(false);
    let Some(value) = value else {
        return match_type == "missing";
    };
    if value.is_empty() && matches!(match_type, "missing" | "present") {
        return match_type == "missing";
    }
    let search_name;
    let search_pattern;
    let (name, pattern_text) = if case_sensitive {
        (value, pattern)
    } else {
        search_name = value.to_lowercase();
        search_pattern = pattern.to_lowercase();
        (search_name.as_str(), search_pattern.as_str())
    };
    match match_type {
        "contains" => name.contains(pattern_text),
        "exact" => name == pattern_text,
        "startsWith" => name.starts_with(pattern_text),
        "regex" => {
            let expression = if case_sensitive {
                pattern.to_string()
            } else {
                format!("(?i){pattern}")
            };
            regex::Regex::new(&expression)
                .map(|expression| expression.is_match(value))
                .unwrap_or(false)
        }
        "present" => true,
        "missing" => false,
        _ => true,
    }
}

pub fn location_matches(asset: &AssetRecord, config: &Value) -> bool {
    let region = &config["region"];
    if let Some(country) = region["country"].as_str() {
        if asset.country.as_deref() != Some(country) {
            return false;
        }
    }
    if let Some(state) = region["state"].as_str() {
        if asset.state.as_deref() != Some(state) {
            return false;
        }
    }
    if let Some(city) = region["city"].as_str() {
        if asset.city.as_deref() != Some(city) {
            return false;
        }
    }
    let Some(latitude) = config["coordinate"]["latitude"].as_f64() else {
        return true;
    };
    let Some(longitude) = config["coordinate"]["longitude"].as_f64() else {
        return true;
    };
    let (Some(asset_lat), Some(asset_lon)) = (asset.latitude, asset.longitude) else {
        return false;
    };
    let radius = config["coordinate"]["radius"].as_f64().unwrap_or(0.0);
    haversine_km(asset_lat, asset_lon, latitude, longitude) <= radius
}

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let deg = std::f64::consts::PI / 180.0;
    let delta = (((lat1 * deg - lat2 * deg) / 2.0).sin().powi(2)
        + (lat1 * deg).cos()
            * (lat2 * deg).cos()
            * (((lon1 * deg - lon2 * deg) / 2.0).sin().powi(2)))
    .sqrt()
    .asin();
    12742.0 * delta
}

pub fn date_matches(asset: NaiveDateTime, config: &Value) -> bool {
    let Some(start) = date_part(&config["startDate"]) else {
        return false;
    };
    let Some(end) = date_part(&config["endDate"]) else {
        return false;
    };
    let mut start = start.and_time(NaiveTime::MIN);
    let mut end = end.succ_opt().unwrap_or(end).and_time(NaiveTime::MIN);
    if config["recurring"].as_bool().unwrap_or(false) {
        start = start.with_year(asset.year()).unwrap_or(start);
        end = end.with_year(asset.year()).unwrap_or(end);
        if end < start {
            if asset > end {
                end = end.with_year(end.year() + 1).unwrap_or(end);
            } else {
                start = start.with_year(start.year() - 1).unwrap_or(start);
            }
        }
    }
    asset >= start && asset < end
}

fn date_part(value: &Value) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        value["year"].as_i64()? as i32,
        value["month"].as_i64()? as u32,
        value["day"].as_i64()? as u32,
    )
}

fn tag_matches(asset_tags: &[String], config: &Value) -> bool {
    let wanted: Vec<String> = config["tags"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect();
    let matching = config["matching"].as_str().unwrap_or("any");
    for tag in &wanted {
        if asset_tags.iter().any(|item| item == tag) {
            if matching == "any" {
                return true;
            }
            if matching == "none" {
                return false;
            }
        } else if matching == "all" {
            return false;
        }
    }
    matching != "any"
}

fn ocr_matches(lines: &[(String, f64)], config: &Value) -> bool {
    let min_score = config["minScore"].as_f64().unwrap_or(0.0);
    let kept: Vec<&str> = lines
        .iter()
        .filter(|(_, score)| *score >= min_score)
        .map(|(text, _)| text.as_str())
        .collect();
    if config["matchScope"].as_str() == Some("full") {
        let joined = kept.join(" ");
        return match_value(Some(&joined), config);
    }
    kept.iter().any(|text| match_value(Some(text), config))
}

fn exif_text(asset: &AssetRecord, property: &str) -> Option<String> {
    let text = match property {
        "make" => asset.make.clone(),
        "model" => asset.model.clone(),
        "orientation" => asset.orientation.clone(),
        "city" => asset.city.clone(),
        "state" => asset.state.clone(),
        "country" => asset.country.clone(),
        "description" => asset.description.clone(),
        "timeZone" => asset.time_zone.clone(),
        "lensModel" => asset.lens_model.clone(),
        "rating" => asset.rating.map(|value| value.to_string()),
        "iso" => asset.iso.map(|value| value.to_string()),
        _ => None,
    }?;
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn file_contains_is_case_insensitive() {
        let config = json!({"matchType": "contains", "pattern": "File"});
        assert!(match_value(Some("exampleFile.png"), &config));
        assert!(match_value(Some("anotherfile.jpg"), &config));
        assert!(!match_value(Some("photo.jpg"), &config));
    }

    #[test]
    fn regex_uses_the_original_text() {
        let config = json!({"matchType": "regex", "pattern": ".+png"});
        assert!(match_value(Some("exampleFile.png"), &config));
        assert!(!match_value(Some("anotherfile.jpg"), &config));
    }

    #[test]
    fn location_radius_matches_the_core_plugin_samples() {
        let mut near = empty_asset();
        near.latitude = Some(49.27335322114536);
        near.longitude = Some(-123.10387144078764);
        let close = json!({"coordinate": {"latitude": 49.28882167994929, "longitude": -123.1111530988137, "radius": 2}});
        assert!(location_matches(&near, &close));
        let mut far = empty_asset();
        far.latitude = Some(49.26126605257035);
        far.longitude = Some(-123.24895939078196);
        let wide = json!({"coordinate": {"latitude": 49.28882167994929, "longitude": -123.1111530988137, "radius": 10}});
        assert!(!location_matches(&far, &wide));
    }

    #[test]
    fn date_window_is_inclusive_of_the_start_and_exclusive_of_the_day_after_the_end() {
        let config = json!({
            "startDate": {"day": 1, "month": 4, "year": 2000},
            "endDate": {"day": 7, "month": 4, "year": 2000},
            "recurring": false
        });
        let first = NaiveDate::from_ymd_opt(2000, 4, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let last = NaiveDate::from_ymd_opt(2000, 4, 7)
            .unwrap()
            .and_hms_opt(23, 59, 59)
            .unwrap();
        let after = NaiveDate::from_ymd_opt(2000, 4, 8)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        assert!(date_matches(first, &config));
        assert!(date_matches(last, &config));
        assert!(!date_matches(after, &config));
    }

    #[test]
    fn recurring_dates_wrap_across_the_new_year() {
        let config = json!({
            "startDate": {"day": 12, "month": 12, "year": 2000},
            "endDate": {"day": 30, "month": 3, "year": 2001},
            "recurring": true
        });
        let march = NaiveDate::from_ymd_opt(2026, 3, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let december = NaiveDate::from_ymd_opt(1998, 12, 21)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let april = NaiveDate::from_ymd_opt(2000, 4, 8)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        assert!(date_matches(march, &config));
        assert!(date_matches(december, &config));
        assert!(!date_matches(april, &config));
    }

    fn empty_asset() -> AssetRecord {
        let when = chrono::Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
        AssetRecord {
            id: Uuid::nil(),
            owner_id: Uuid::nil(),
            asset_type: "IMAGE".into(),
            original_path: String::new(),
            original_file_name: String::new(),
            file_created_at: when,
            file_modified_at: when,
            local_date_time: when,
            created_at: when,
            updated_at: when,
            is_favorite: false,
            duration: None,
            checksum: Vec::new(),
            live_photo_video_id: None,
            thumbhash: None,
            is_offline: false,
            library_id: None,
            is_external: false,
            deleted_at: None,
            stack_id: None,
            duplicate_id: None,
            visibility: "timeline".into(),
            width: None,
            height: None,
            is_edited: false,
            owner_name: String::new(),
            owner_email: String::new(),
            owner_profile_image_path: String::new(),
            owner_avatar_color: None,
            owner_profile_changed_at: when,
            make: None,
            model: None,
            exif_width: None,
            exif_height: None,
            file_size: None,
            orientation: None,
            date_time_original: None,
            modify_date: None,
            time_zone: None,
            lens_model: None,
            f_number: None,
            focal_length: None,
            iso: None,
            exposure_time: None,
            latitude: None,
            longitude: None,
            city: None,
            state: None,
            country: None,
            description: None,
            projection_type: None,
            rating: None,
            fps: None,
        }
    }
}
