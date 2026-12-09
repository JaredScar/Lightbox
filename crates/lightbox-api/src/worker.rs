use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{NaiveDateTime, Utc};
use lightbox_db::{
    add_quota_usage, asset_by_id, assets_missing_clip, assets_missing_faces,
    assets_missing_metadata, assets_missing_thumbnail, create_person_group, insert_face, mark_job,
    nearest_duplicate, nearest_person, set_duplicate, set_media_props, touch_library,
    update_asset_fields, upsert_asset_file, upsert_embedding, upsert_exif, ExifWrite,
};
use lightbox_jobs::{
    Job, JobHandler, JobOutcome, DUPLICATES, FACE_DETECTION, LIBRARY, METADATA, SMART_SEARCH,
    THUMBNAIL, VIDEO,
};
use lightbox_media::{
    encoded_video_path, kind_of, library_dir, preview_path, render_image, render_template,
    thumbnail_path, AssetKind, TranscodeOptions,
};
use uuid::Uuid;

use crate::dto::{bool_at, f64_at, i64_at, str_at};
use crate::state::AppState;

#[async_trait]
impl JobHandler for AppState {
    async fn handle(&self, job: Job) -> Result<JobOutcome, String> {
        match job.queue {
            METADATA => self.metadata_job(job.asset_id).await,
            THUMBNAIL => self.thumbnail_job(job.asset_id).await,
            VIDEO => self.video_job(job.asset_id).await,
            SMART_SEARCH => self.clip_job(job.asset_id).await,
            FACE_DETECTION => self.face_job(job.asset_id).await,
            DUPLICATES => self.duplicate_job(job.asset_id).await,
            LIBRARY => self.library_job(job.library_id).await,
            _ => Ok(JobOutcome::Skip),
        }
    }
}

impl AppState {
    pub async fn sweep(&self) {
        let config = self.config().await;
        let ml = bool_at(&config, &["machineLearning", "enabled"], true);
        enqueue_ids(
            self,
            assets_missing_metadata(&self.pool, 200).await,
            METADATA,
            "AssetExtractMetadata",
        );
        enqueue_ids(
            self,
            assets_missing_thumbnail(&self.pool, 200).await,
            THUMBNAIL,
            "AssetGenerateThumbnails",
        );
        if ml {
            enqueue_ids(
                self,
                assets_missing_clip(&self.pool, 50).await,
                SMART_SEARCH,
                "AssetEncodeClip",
            );
            enqueue_ids(
                self,
                assets_missing_faces(&self.pool, 50).await,
                FACE_DETECTION,
                "AssetDetectFaces",
            );
        }
    }

    async fn metadata_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let path = PathBuf::from(&asset.original_path);
        let file_size = std::fs::metadata(&path).ok().map(|meta| meta.len() as i64);
        let exif = {
            let tool = self.exiftool.clone();
            let path = path.clone();
            match tokio::task::spawn_blocking(move || tool.read(&path)).await {
                Ok(Ok(data)) => Some(data),
                Ok(Err(error)) => {
                    tracing::warn!(%error, %asset_id, "exiftool failed; recording file size only");
                    None
                }
                Err(error) => {
                    tracing::warn!(%error, %asset_id, "exiftool task failed");
                    None
                }
            }
        };
        let mut write = ExifWrite {
            file_size,
            ..ExifWrite::default()
        };
        let mut duration = None;
        if let Some(exif) = exif {
            write.make = exif.make;
            write.model = exif.model;
            write.width = exif.width;
            write.height = exif.height;
            write.orientation = exif.orientation.clone();
            write.date_time_original = exif.date_time_original.as_deref().and_then(parse_exif_time);
            write.modify_date = exif.modify_date.as_deref().and_then(parse_exif_time);
            write.time_zone = exif.time_zone;
            write.lens_model = exif.lens_model;
            write.f_number = exif.f_number;
            write.focal_length = exif.focal_length;
            write.iso = exif.iso;
            write.exposure_time = exif.exposure_time;
            write.latitude = exif.latitude;
            write.longitude = exif.longitude;
            write.city = exif.city;
            write.state = exif.state;
            write.country = exif.country;
            write.description = exif.description;
            write.projection_type = exif.projection_type;
            write.rating = exif.rating;
            write.fps = exif.fps;
            if write.file_size.is_none() {
                write.file_size = exif.file_size;
            }
            duration = exif.duration_ms;
        }
        upsert_exif(&self.pool, asset_id, &write)
            .await
            .map_err(|e| e.to_string())?;
        if duration.is_some() {
            update_asset_fields(&self.pool, asset_id, None, None, None, None, duration)
                .await
                .map_err(|e| e.to_string())?;
        }
        mark_job(&self.pool, asset_id, "metadata")
            .await
            .map_err(|e| e.to_string())?;
        self.apply_template(
            &asset.owner_id,
            asset_id,
            &asset.original_file_name,
            &path,
            write.date_time_original,
        )
        .await?;
        self.jobs
            .enqueue(lightbox_jobs::Job::new(THUMBNAIL, "AssetGenerateThumbnails").asset(asset_id));
        if asset.asset_type == "VIDEO" {
            self.jobs
                .enqueue(lightbox_jobs::Job::new(VIDEO, "AssetEncodeVideo").asset(asset_id));
        }
        let config = self.config().await;
        if bool_at(&config, &["machineLearning", "enabled"], true) && asset.asset_type == "IMAGE" {
            if bool_at(&config, &["machineLearning", "clip", "enabled"], true) {
                self.jobs.enqueue(
                    lightbox_jobs::Job::new(SMART_SEARCH, "AssetEncodeClip").asset(asset_id),
                );
            }
            if bool_at(
                &config,
                &["machineLearning", "facialRecognition", "enabled"],
                true,
            ) {
                self.jobs.enqueue(
                    lightbox_jobs::Job::new(FACE_DETECTION, "AssetDetectFaces").asset(asset_id),
                );
            }
        }
        let _ = self
            .hub
            .emit_user(
                &asset.owner_id.to_string(),
                "on_asset_update",
                &serde_json::json!({"id": asset_id}),
            )
            .await;
        Ok(JobOutcome::Done)
    }

    async fn apply_template(
        &self,
        owner_id: &Uuid,
        asset_id: Uuid,
        file_name: &str,
        current: &std::path::Path,
        taken: Option<chrono::DateTime<Utc>>,
    ) -> Result<(), String> {
        let config = self.config().await;
        if !bool_at(&config, &["storageTemplate", "enabled"], false) {
            return Ok(());
        }
        let asset = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?;
        if asset.as_ref().is_some_and(|asset| asset.is_external) {
            return Ok(());
        }
        let user = lightbox_db::user_by_id(&self.pool, *owner_id)
            .await
            .map_err(|e| e.to_string())?;
        let label = user.as_ref().and_then(|user| user.storage_label.as_deref());
        let when = taken.unwrap_or_else(Utc::now).naive_utc();
        let template = str_at(&config, &["storageTemplate", "template"]);
        let relative = render_template(&template, when, file_name, &asset_id.to_string());
        let dest = library_dir(&self.settings.media_location, &owner_id.to_string(), label)
            .join(&relative);
        if dest == current {
            return Ok(());
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if current.exists() {
            std::fs::rename(current, &dest).map_err(|e| e.to_string())?;
            set_media_props(
                &self.pool,
                asset_id,
                None,
                None,
                None,
                Some(&dest.to_string_lossy()),
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn thumbnail_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        if kind_of(&asset.original_file_name) != AssetKind::Image {
            return Ok(JobOutcome::Skip);
        }
        let config = self.config().await;
        let thumb_edge = i64_at(&config, &["image", "thumbnail", "size"], 250) as u32;
        let preview_edge = i64_at(&config, &["image", "preview", "size"], 1440) as u32;
        let quality = i64_at(&config, &["image", "preview", "quality"], 80) as u8;
        let orientation = asset
            .orientation
            .as_deref()
            .and_then(|value| value.parse().ok());
        let owner = asset.owner_id.to_string();
        let id = asset.id.to_string();
        let thumb = thumbnail_path(&self.settings.media_location, &owner, &id, false);
        let preview = preview_path(&self.settings.media_location, &owner, &id, false);
        let input = PathBuf::from(asset.original_path);
        let rendered = tokio::task::spawn_blocking(move || {
            render_image(
                &input,
                &thumb,
                &preview,
                thumb_edge,
                preview_edge,
                quality,
                orientation,
            )
        })
        .await
        .map_err(|e| e.to_string())?;
        let rendered = match rendered {
            Ok(rendered) => rendered,
            Err(error) => {
                tracing::warn!(%error, %asset_id, "thumbnail skipped");
                return Ok(JobOutcome::Skip);
            }
        };
        let hash = lightbox_db::decode_share_key(&rendered.thumbhash).or_else(|| {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(&rendered.thumbhash)
                .ok()
        });
        set_media_props(
            &self.pool,
            asset_id,
            hash.as_deref(),
            Some(rendered.width as i32),
            Some(rendered.height as i32),
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
        let owner = asset.owner_id.to_string();
        let id = asset.id.to_string();
        upsert_asset_file(
            &self.pool,
            asset_id,
            "thumbnail",
            &thumbnail_path(&self.settings.media_location, &owner, &id, false).to_string_lossy(),
            false,
        )
        .await
        .map_err(|e| e.to_string())?;
        upsert_asset_file(
            &self.pool,
            asset_id,
            "preview",
            &preview_path(&self.settings.media_location, &owner, &id, false).to_string_lossy(),
            false,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn video_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        if asset.asset_type != "VIDEO" {
            return Ok(JobOutcome::Skip);
        }
        let config = self.config().await;
        let height = str_at(&config, &["ffmpeg", "targetResolution"])
            .parse()
            .unwrap_or(720);
        let opts = TranscodeOptions {
            crf: i64_at(&config, &["ffmpeg", "crf"], 23) as u32,
            preset: str_at(&config, &["ffmpeg", "preset"]),
            target_height: height,
            video_codec: "libx264".into(),
            audio_codec: str_at(&config, &["ffmpeg", "targetAudioCodec"]),
            accel: str_at(&config, &["ffmpeg", "accel"]),
        };
        let output = encoded_video_path(
            &self.settings.media_location,
            &asset.owner_id.to_string(),
            &asset.id.to_string(),
        );
        let input = PathBuf::from(&asset.original_path);
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let output_clone = output.clone();
        tokio::task::spawn_blocking(move || {
            lightbox_media::transcode_video(&input, &output_clone, &opts)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        upsert_asset_file(
            &self.pool,
            asset_id,
            "encoded_video",
            &output.to_string_lossy(),
            false,
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn clip_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let path = preview_path(
            &self.settings.media_location,
            &asset.owner_id.to_string(),
            &asset.id.to_string(),
            false,
        );
        let source = if path.exists() {
            path
        } else {
            PathBuf::from(&asset.original_path)
        };
        let vector = match self.ml.encode_image(&source).await {
            Ok(vector) => vector,
            Err(error) => {
                tracing::warn!(%error, %asset_id, "clip encode failed");
                return Ok(JobOutcome::Retry);
            }
        };
        upsert_embedding(&self.pool, asset_id, &vector)
            .await
            .map_err(|e| e.to_string())?;
        let config = self.config().await;
        if bool_at(
            &config,
            &["machineLearning", "duplicateDetection", "enabled"],
            true,
        ) {
            self.jobs.enqueue(
                lightbox_jobs::Job::new(DUPLICATES, "AssetDetectDuplicates").asset(asset_id),
            );
        }
        Ok(JobOutcome::Done)
    }

    async fn face_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let path = PathBuf::from(&asset.original_path);
        let config = self.config().await;
        let mut ml = self.ml.clone();
        ml.face_min_score = f64_at(
            &config,
            &["machineLearning", "facialRecognition", "minScore"],
            0.7,
        ) as f32;
        let max_distance = f64_at(
            &config,
            &["machineLearning", "facialRecognition", "maxDistance"],
            0.5,
        );
        let detected = match ml.detect_faces(&path).await {
            Ok(detected) => detected,
            Err(error) => {
                tracing::warn!(%error, %asset_id, "face detection failed");
                return Ok(JobOutcome::Retry);
            }
        };
        for face in detected.faces {
            let person = match nearest_person(&self.pool, asset.owner_id, &face.embedding).await {
                Ok(Some((id, distance))) if distance < max_distance => id,
                Ok(_) => create_person_group(&self.pool, asset.owner_id)
                    .await
                    .map_err(|e| e.to_string())?,
                Err(error) => return Err(error.to_string()),
            };
            insert_face(
                &self.pool,
                asset_id,
                person,
                detected.image_width as i32,
                detected.image_height as i32,
                face.x1,
                face.y1,
                face.x2,
                face.y2,
                &face.embedding,
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        mark_job(&self.pool, asset_id, "faces")
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn duplicate_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let vector = match self
            .ml
            .encode_image(std::path::Path::new(&asset.original_path))
            .await
        {
            Ok(vector) => vector,
            Err(_) => return Ok(JobOutcome::Skip),
        };
        let config = self.config().await;
        let max_distance = f64_at(
            &config,
            &["machineLearning", "duplicateDetection", "maxDistance"],
            0.01,
        );
        if let Some((other, distance)) =
            nearest_duplicate(&self.pool, asset.owner_id, asset_id, &vector)
                .await
                .map_err(|e| e.to_string())?
        {
            if distance < max_distance {
                set_duplicate(&self.pool, asset_id, other)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
        mark_job(&self.pool, asset_id, "duplicates")
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn library_job(&self, library_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(library_id) = library_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(library) = lightbox_db::library_by_id(&self.pool, library_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        for root in &library.import_paths {
            scan_dir(self, &library, std::path::Path::new(root)).await?;
        }
        touch_library(&self.pool, library_id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }
}

fn enqueue_ids(
    state: &AppState,
    ids: Result<Vec<Uuid>, sqlx::Error>,
    queue: &'static str,
    name: &'static str,
) {
    match ids {
        Ok(ids) => {
            for id in ids {
                state
                    .jobs
                    .enqueue(lightbox_jobs::Job::new(queue, name).asset(id));
            }
        }
        Err(error) => tracing::warn!(%error, queue, "startup sweep query failed"),
    }
}

async fn scan_dir(
    state: &AppState,
    library: &lightbox_db::LibraryRow,
    dir: &std::path::Path,
) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, path = %dir.display(), "library path unreadable");
            return Ok(());
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if excluded(&path, &library.exclusion_patterns) {
            continue;
        }
        if path.is_dir() {
            Box::pin(scan_dir(state, library, &path)).await?;
            continue;
        }
        if kind_of(path.file_name().and_then(|n| n.to_str()).unwrap_or("")) == AssetKind::Other {
            continue;
        }
        let checksum = lightbox_media::sha1_file(&path).map_err(|e| e.to_string())?;
        if lightbox_db::find_checksum(&state.pool, library.owner_id, &checksum, Some(library.id))
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset")
            .to_string();
        let id = Uuid::new_v4();
        let modified = entry.metadata().ok().and_then(|meta| meta.modified().ok());
        let when = modified
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| {
                chrono::DateTime::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now)
            })
            .unwrap_or_else(Utc::now);
        let size = entry
            .metadata()
            .ok()
            .map(|meta| meta.len() as i64)
            .unwrap_or(0);
        let user = lightbox_db::user_by_id(&state.pool, library.owner_id)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(user) = user {
            if let Some(limit) = user.quota_size_in_bytes {
                if user.quota_usage_in_bytes + size > limit {
                    continue;
                }
            }
        }
        let written = lightbox_db::insert_asset(
            &state.pool,
            lightbox_db::NewAsset {
                id,
                owner_id: library.owner_id,
                asset_type: kind_of(&file_name).as_db().to_string(),
                original_path: path.to_string_lossy().to_string(),
                file_created_at: when,
                file_modified_at: when,
                local_date_time: when,
                is_favorite: false,
                duration: None,
                checksum: checksum.to_vec(),
                original_file_name: file_name,
                visibility: "timeline".into(),
                library_id: Some(library.id),
                is_external: true,
                live_photo_video_id: None,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
        if let lightbox_db::AssetWrite::Created(id) = written {
            add_quota_usage(&state.pool, library.owner_id, size)
                .await
                .map_err(|e| e.to_string())?;
            state
                .jobs
                .enqueue(lightbox_jobs::Job::new(METADATA, "AssetExtractMetadata").asset(id));
        }
    }
    Ok(())
}

fn excluded(path: &std::path::Path, patterns: &[String]) -> bool {
    let text = path.to_string_lossy();
    patterns.iter().any(|pattern| {
        let needle = pattern.trim_matches(|c: char| c == '*' || c == '/' || c == '\\');
        !needle.is_empty() && text.contains(needle)
    })
}

fn parse_exif_time(value: &str) -> Option<chrono::DateTime<Utc>> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(dt.with_timezone(&Utc));
    }
    for format in [
        "%Y:%m:%d %H:%M:%S%.f%:z",
        "%Y:%m:%d %H:%M:%S%.f%z",
        "%Y:%m:%d %H:%M:%S%.f",
        "%Y:%m:%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(value, format) {
            return Some(dt.with_timezone(&Utc));
        }
        if let Ok(naive) = NaiveDateTime::parse_from_str(value, format) {
            return Some(naive.and_utc());
        }
    }
    None
}
