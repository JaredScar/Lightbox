use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{NaiveDateTime, Utc};
use lightbox_db::{
    add_quota_usage, asset_by_id, asset_file_path, assets_missing_clip, assets_missing_faces,
    assets_missing_metadata, assets_missing_thumbnail, assign_faces, create_person_group,
    delete_asset_file, face_for_recognition, first_admin, generate_memories, insert_face,
    insert_notification, insert_workflow_log, locked_exif, mark_job, nearest_duplicate,
    search_faces, set_duplicate, set_library_asset_offline, set_media_props, set_person_face,
    set_workflow_step_config, stored_embedding, touch_library, unassigned_faces,
    update_asset_fields, upsert_asset_file, upsert_embedding, upsert_exif, workflow_run_steps,
    workflows_for_trigger, ExifWrite,
};
use lightbox_jobs::{
    Job, JobHandler, JobOutcome, BACKGROUND, DUPLICATES, FACE_DETECTION, FACIAL_RECOGNITION,
    LIBRARY, METADATA, NOTIFICATION, SIDECAR, SMART_SEARCH, THUMBNAIL, VIDEO, WORKFLOW,
};
use lightbox_media::{
    encoded_video_path, fullsize_path, kind_of, library_dir, preview_path, render_image,
    render_template, thumbnail_path, AssetKind, TranscodeOptions,
};
use uuid::Uuid;

use crate::dto::{bool_at, f64_at, i64_at, str_at};
use crate::state::AppState;

#[async_trait]
impl JobHandler for AppState {
    async fn handle(&self, job: Job) -> Result<JobOutcome, String> {
        let result = match job.queue {
            METADATA => self.metadata_job(job.asset_id).await,
            THUMBNAIL => self.thumbnail_job(job.asset_id).await,
            VIDEO => self.video_job(job.asset_id).await,
            SMART_SEARCH => self.clip_job(job.asset_id).await,
            FACE_DETECTION => self.face_job(job.asset_id).await,
            FACIAL_RECOGNITION => self.recognize_job(&job).await,
            DUPLICATES => self.duplicate_job(job.asset_id).await,
            LIBRARY => self.library_job(&job).await,
            SIDECAR => self.sidecar_job(&job).await,
            WORKFLOW => self.workflow_job(&job).await,
            BACKGROUND => self.background_job(&job).await,
            lightbox_jobs::OCR => self.ocr_job(job.asset_id).await,
            lightbox_jobs::INTEGRITY => self.integrity_job().await,
            lightbox_jobs::BACKUP => self.backup_job().await,
            NOTIFICATION => self.notification_job(&job).await,
            _ => Ok(JobOutcome::Skip),
        };
        if let Err(error) = &result {
            if job.queue == lightbox_jobs::BACKUP {
                self.note_backup_failure(error).await;
            }
        }
        result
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
        self.jobs.enqueue(
            Job::new(SIDECAR, "SidecarCheck")
                .asset(asset_id)
                .with_data(serde_json::json!({"action": "check"})),
        );
        self.enqueue_workflows(asset.owner_id, asset_id, "AssetMetadataExtraction")
            .await;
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
        let thumb_quality = i64_at(&config, &["image", "thumbnail", "quality"], 80) as u8;
        let fullsize_enabled = bool_at(&config, &["image", "fullsize", "enabled"], false);
        let thumb_progressive = bool_at(&config, &["image", "thumbnail", "progressive"], false);
        let preview_progressive = bool_at(&config, &["image", "preview", "progressive"], false);
        let orientation = asset
            .orientation
            .as_deref()
            .and_then(|value| value.parse().ok());
        let owner = asset.owner_id.to_string();
        let id = asset.id.to_string();
        let thumb = thumbnail_path(&self.settings.media_location, &owner, &id, false);
        let preview = preview_path(&self.settings.media_location, &owner, &id, false);
        let fullsize = fullsize_enabled
            .then(|| fullsize_path(&self.settings.media_location, &owner, &id, false));
        let fullsize_write = fullsize.clone();
        let input = PathBuf::from(asset.original_path);
        let rendered = tokio::task::spawn_blocking(move || {
            render_image(
                &input,
                &thumb,
                &preview,
                fullsize_write.as_deref(),
                thumb_edge,
                preview_edge,
                thumb_quality,
                quality,
                orientation,
                thumb_progressive,
                preview_progressive,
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
        if let Some(path) = fullsize.filter(|path| path.is_file()) {
            upsert_asset_file(
                &self.pool,
                asset_id,
                "fullsize",
                &path.to_string_lossy(),
                false,
            )
            .await
            .map_err(|e| e.to_string())?;
        }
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
            preset: {
                let preset = str_at(&config, &["ffmpeg", "preset"]);
                if preset.is_empty() {
                    "ultrafast".into()
                } else {
                    preset
                }
            },
            target_height: height,
            video_codec: "libx264".into(),
            audio_codec: {
                let codec = str_at(&config, &["ffmpeg", "targetAudioCodec"]);
                if codec.is_empty() {
                    "aac".into()
                } else {
                    codec
                }
            },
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
        let mut ml = self.ml.clone();
        let config = self.config().await;
        ml.face_min_score = f64_at(
            &config,
            &["machineLearning", "facialRecognition", "minScore"],
            0.7,
        ) as f32;
        let detected = match ml.detect_faces(&path).await {
            Ok(detected) => detected,
            Err(error) => {
                tracing::warn!(%error, %asset_id, "face detection failed");
                return Ok(JobOutcome::Retry);
            }
        };
        for face in detected.faces {
            let face_id = insert_face(
                &self.pool,
                asset_id,
                None,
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
            self.jobs.enqueue(
                Job::new(FACIAL_RECOGNITION, "FacialRecognition")
                    .asset(asset_id)
                    .with_data(serde_json::json!({"id": face_id, "deferred": false})),
            );
        }
        mark_job(&self.pool, asset_id, "faces")
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn recognize_job(&self, job: &Job) -> Result<JobOutcome, String> {
        let config = self.config().await;
        if !bool_at(
            &config,
            &["machineLearning", "facialRecognition", "enabled"],
            true,
        ) {
            return Ok(JobOutcome::Skip);
        }
        let face_id = job.data["id"]
            .as_str()
            .and_then(|text| Uuid::parse_str(text).ok());
        let Some(face_id) = face_id else {
            let Some(asset_id) = job.asset_id else {
                return Ok(JobOutcome::Skip);
            };
            let faces = unassigned_faces(&self.pool, asset_id)
                .await
                .map_err(|e| e.to_string())?;
            for (id, _) in faces {
                self.jobs.enqueue(
                    Job::new(FACIAL_RECOGNITION, "FacialRecognition")
                        .asset(asset_id)
                        .with_data(serde_json::json!({"id": id, "deferred": false})),
                );
            }
            return Ok(JobOutcome::Done);
        };
        let mut conn = self.pool.acquire().await.map_err(|e| e.to_string())?;
        sqlx::query("SELECT pg_advisory_lock(hashtext('lightbox-facial-recognition'))")
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
        let result = self
            .recognize_locked(face_id, job.data["deferred"].as_bool().unwrap_or(false))
            .await;
        let _ = sqlx::query("SELECT pg_advisory_unlock(hashtext('lightbox-facial-recognition'))")
            .execute(&mut *conn)
            .await;
        result
    }

    async fn recognize_locked(&self, face_id: Uuid, deferred: bool) -> Result<JobOutcome, String> {
        let Some(face) = face_for_recognition(&self.pool, face_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        if face.source_type != "machine-learning" || face.person_group_id.is_some() {
            return Ok(JobOutcome::Skip);
        }
        let config = self.config().await;
        let max_distance = f64_at(
            &config,
            &["machineLearning", "facialRecognition", "maxDistance"],
            0.5,
        );
        let min_faces = i64_at(
            &config,
            &["machineLearning", "facialRecognition", "minFaces"],
            3,
        )
        .max(1);
        let matches = search_faces(
            &self.pool,
            face.cluster_group_id,
            &face.embedding,
            max_distance,
            min_faces,
            face.file_created_at,
            false,
        )
        .await
        .map_err(|e| e.to_string())?;
        if min_faces > 1 && matches.len() <= 1 {
            return Ok(JobOutcome::Skip);
        }
        let timeline = face.visibility == "timeline";
        let is_core = matches.len() as i64 >= min_faces && timeline;
        if !is_core && !deferred {
            self.jobs.enqueue(
                Job::new(FACIAL_RECOGNITION, "FacialRecognition")
                    .asset(face.asset_id)
                    .with_data(serde_json::json!({"id": face_id, "deferred": true})),
            );
            return Ok(JobOutcome::Skip);
        }
        let mut person = matches.iter().find_map(|(_, person, _)| *person);
        if person.is_none() {
            let named = search_faces(
                &self.pool,
                face.cluster_group_id,
                &face.embedding,
                max_distance,
                1,
                face.file_created_at,
                true,
            )
            .await
            .map_err(|e| e.to_string())?;
            person = named.iter().find_map(|(_, person, _)| *person);
        }
        if person.is_none() && is_core {
            let created = create_person_group(&self.pool, face.owner_id)
                .await
                .map_err(|e| e.to_string())?;
            set_person_face(&self.pool, face.owner_id, created, face.asset_id)
                .await
                .map_err(|e| e.to_string())?;
            person = Some(created);
        }
        if let Some(person) = person {
            assign_faces(&self.pool, person, &[face_id])
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(JobOutcome::Done)
    }

    async fn sidecar_job(&self, job: &Job) -> Result<JobOutcome, String> {
        let action = job.data["action"].as_str().unwrap_or(match job.name {
            "SidecarWrite" => "write",
            "SidecarQueueAll" => "queue",
            _ => "check",
        });
        if action == "queue" {
            let missing = assets_missing_metadata(&self.pool, 200)
                .await
                .map_err(|e| e.to_string())?;
            for id in missing {
                self.jobs.enqueue(
                    Job::new(SIDECAR, "SidecarCheck")
                        .asset(id)
                        .with_data(serde_json::json!({"action": "check"})),
                );
            }
            return Ok(JobOutcome::Done);
        }
        let Some(asset_id) = job.asset_id.or_else(|| {
            job.data["id"]
                .as_str()
                .and_then(|text| Uuid::parse_str(text).ok())
        }) else {
            return Ok(JobOutcome::Skip);
        };
        if action == "write" {
            return self.write_sidecar(asset_id).await;
        }
        self.check_sidecar(asset_id).await
    }

    async fn check_sidecar(&self, asset_id: Uuid) -> Result<JobOutcome, String> {
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let current = asset_file_path(&self.pool, asset_id, "sidecar", false)
            .await
            .map_err(|e| e.to_string())?;
        let path = std::path::Path::new(&asset.original_path);
        let stem = path.with_extension("xmp");
        let original_xmp = std::path::PathBuf::from(format!("{}.xmp", asset.original_path));
        let candidates = [
            current.as_deref().map(std::path::PathBuf::from),
            Some(original_xmp),
            Some(stem),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .find(|candidate| candidate.is_file());
        let found_text = found
            .as_ref()
            .map(|path| path.to_string_lossy().to_string());
        if found_text.as_deref() == current.as_deref() {
            return Ok(JobOutcome::Skip);
        }
        if let Some(path) = found_text {
            upsert_asset_file(&self.pool, asset_id, "sidecar", &path, false)
                .await
                .map_err(|e| e.to_string())?;
        } else if current.is_some() {
            delete_asset_file(&self.pool, asset_id, "sidecar")
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(JobOutcome::Done)
    }

    async fn write_sidecar(&self, asset_id: Uuid) -> Result<JobOutcome, String> {
        let Some((locked, values)) = locked_exif(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        if locked.is_empty() {
            return Ok(JobOutcome::Skip);
        }
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let current = asset_file_path(&self.pool, asset_id, "sidecar", false)
            .await
            .map_err(|e| e.to_string())?;
        let path = current.unwrap_or_else(|| format!("{}.xmp", asset.original_path));
        let mut tags = Vec::new();
        for key in &locked {
            let value = match key.as_str() {
                "description" => values["description"].as_str().map(str::to_string),
                "dateTimeOriginal" => values["dateTimeOriginal"].as_str().map(str::to_string),
                "latitude" => values["latitude"].as_f64().map(|number| number.to_string()),
                "longitude" => values["longitude"]
                    .as_f64()
                    .map(|number| number.to_string()),
                "rating" => values["rating"].as_i64().map(|number| number.to_string()),
                "timeZone" => values["timeZone"].as_str().map(str::to_string),
                _ => None,
            };
            if let Some(value) = value {
                let name = match key.as_str() {
                    "description" => "Description",
                    "dateTimeOriginal" => "DateTimeOriginal",
                    "latitude" => "GPSLatitude",
                    "longitude" => "GPSLongitude",
                    "rating" => "Rating",
                    "timeZone" => "OffsetTimeOriginal",
                    _ => continue,
                };
                tags.push((name.to_string(), value));
            }
        }
        if tags.is_empty() {
            return Ok(JobOutcome::Skip);
        }
        let target = std::path::PathBuf::from(&path);
        self.exiftool
            .write_tags(&target, &tags)
            .map_err(|e| e.to_string())?;
        sqlx::query(r#"UPDATE asset_exif SET "lockedProperties" = '{}' WHERE "assetId" = $1"#)
            .bind(asset_id)
            .execute(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        upsert_asset_file(&self.pool, asset_id, "sidecar", &path, false)
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn workflow_job(&self, job: &Job) -> Result<JobOutcome, String> {
        let Some(workflow_id) = job.data["workflowId"]
            .as_str()
            .and_then(|text| Uuid::parse_str(text).ok())
        else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset_id) = job.asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let steps = workflow_run_steps(&self.pool, workflow_id)
            .await
            .map_err(|e| e.to_string())?;
        if steps.is_empty() {
            return Ok(JobOutcome::Skip);
        }
        let run_id = Uuid::new_v4();
        let logging = steps.first().is_some_and(|step| step.3);
        let trigger = steps
            .first()
            .map(|step| step.4.clone())
            .unwrap_or_else(|| "AssetCreate".into());
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        for (step_id, method, mut config, _, _) in steps {
            let outcome = match crate::core_plugin::run_step(
                &self.pool,
                asset.owner_id,
                asset_id,
                &method,
                &config,
                &trigger,
            )
            .await
            {
                Err(error) if error.contains("not a core plugin action") => {
                    crate::plugin_host::run(
                        self,
                        asset.owner_id,
                        asset_id,
                        workflow_id,
                        step_id,
                        &method,
                        &config,
                        &trigger,
                    )
                    .await
                }
                other => other,
            };
            match outcome {
                Ok(result) => {
                    for album_id in result.albums_added {
                        crate::album_notify::assets_added(
                            self,
                            asset.owner_id,
                            album_id,
                            &[asset_id],
                        )
                        .await;
                    }
                    if let Some(next) = result.config {
                        config = next;
                        set_workflow_step_config(&self.pool, step_id, &config)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    if result.halt {
                        if logging {
                            insert_workflow_log(
                                &self.pool,
                                workflow_id,
                                "halted",
                                Some(step_id),
                                Some(asset_id),
                                run_id,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        }
                        return Ok(JobOutcome::Done);
                    }
                }
                Err(error) => {
                    if logging {
                        let _ = insert_workflow_log(
                            &self.pool,
                            workflow_id,
                            "error",
                            Some(step_id),
                            Some(asset_id),
                            run_id,
                        )
                        .await;
                    }
                    return Err(error);
                }
            }
        }
        if logging {
            insert_workflow_log(
                &self.pool,
                workflow_id,
                "completed",
                None,
                Some(asset_id),
                run_id,
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(JobOutcome::Done)
    }

    async fn background_job(&self, job: &Job) -> Result<JobOutcome, String> {
        if job.name == "VersionCheck" || job.data["action"].as_str() == Some("version") {
            return self.version_job().await;
        }
        if job.name == "MemoryGenerate" || job.data["action"].as_str() == Some("memories") {
            return self.memory_job().await;
        }
        Ok(JobOutcome::Skip)
    }

    async fn memory_job(&self) -> Result<JobOutcome, String> {
        generate_memories(&self.pool)
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn version_job(&self) -> Result<JobOutcome, String> {
        if self.settings.environment != "production" {
            return Ok(JobOutcome::Skip);
        }
        let status = crate::routes::refresh_version(&self.pool, &self.config().await).await;
        if status["isAvailable"].as_bool().unwrap_or(false) {
            let _ = self.hub.broadcast("on_new_release", &status).await;
        }
        Ok(JobOutcome::Done)
    }

    async fn enqueue_workflows(&self, owner_id: Uuid, asset_id: Uuid, trigger: &str) {
        let Ok(ids) = workflows_for_trigger(&self.pool, owner_id, trigger).await else {
            return;
        };
        for id in ids {
            self.jobs.enqueue(
                Job::new(WORKFLOW, "WorkflowAssetTrigger")
                    .asset(asset_id)
                    .with_data(serde_json::json!({"workflowId": id, "trigger": trigger})),
            );
        }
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
        let vector = match stored_embedding(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        {
            Some(vector) => vector,
            None => {
                let vector = match self
                    .ml
                    .encode_image(std::path::Path::new(&asset.original_path))
                    .await
                {
                    Ok(vector) => vector,
                    Err(_) => return Ok(JobOutcome::Skip),
                };
                upsert_embedding(&self.pool, asset_id, &vector)
                    .await
                    .map_err(|e| e.to_string())?;
                vector
            }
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

    async fn library_job(&self, job: &Job) -> Result<JobOutcome, String> {
        let Some(library_id) = job.library_id else {
            return Ok(JobOutcome::Skip);
        };
        if job.data["action"].as_str() == Some("offline") {
            if let Some(path) = job.data["path"].as_str() {
                set_library_asset_offline(&self.pool, library_id, path, true)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            return Ok(JobOutcome::Done);
        }
        let Some(library) = lightbox_db::library_by_id(&self.pool, library_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let excluded = exclusion_set(&library.exclusion_patterns);
        for root in &library.import_paths {
            scan_dir(
                self,
                &library,
                std::path::Path::new(root),
                std::path::Path::new(root),
                &excluded,
            )
            .await?;
        }
        touch_library(&self.pool, library_id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(JobOutcome::Done)
    }

    async fn ocr_job(&self, asset_id: Option<Uuid>) -> Result<JobOutcome, String> {
        let Some(asset_id) = asset_id else {
            return Ok(JobOutcome::Skip);
        };
        let Some(asset) = asset_by_id(&self.pool, asset_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(JobOutcome::Skip);
        };
        let config = self.config().await;
        if !bool_at(&config, &["machineLearning", "ocr", "enabled"], true) {
            return Ok(JobOutcome::Skip);
        }
        let model = str_at(&config, &["machineLearning", "ocr", "modelName"]);
        let model = if model.is_empty() {
            "PP-OCRv5_mobile".into()
        } else {
            model
        };
        let min_detection = f64_at(
            &config,
            &["machineLearning", "ocr", "minDetectionScore"],
            0.5,
        ) as f32;
        let min_recognition = f64_at(
            &config,
            &["machineLearning", "ocr", "minRecognitionScore"],
            0.8,
        ) as f32;
        let max_resolution =
            i64_at(&config, &["machineLearning", "ocr", "maxResolution"], 736) as u32;
        let page = self
            .ml
            .ocr(
                std::path::Path::new(&asset.original_path),
                &model,
                min_detection,
                min_recognition,
                max_resolution,
            )
            .await
            .map_err(|e| e.to_string())?;
        let writes: Vec<lightbox_db::OcrWrite> = page
            .into_iter()
            .map(|item| lightbox_db::OcrWrite {
                text: item.text,
                box_score: item.box_score,
                text_score: item.text_score,
                points: item.points,
            })
            .collect();
        lightbox_db::replace_ocr(&self.pool, asset_id, &writes)
            .await
            .map_err(|e| e.to_string())?;
        self.enqueue_workflows(asset.owner_id, asset_id, "AssetOcrExtraction")
            .await;
        Ok(JobOutcome::Done)
    }

    async fn integrity_job(&self) -> Result<JobOutcome, String> {
        let missing = lightbox_db::assets_missing_files(&self.pool, 500)
            .await
            .map_err(|e| e.to_string())?;
        for (id, path) in missing {
            if !std::path::Path::new(&path).is_file() {
                lightbox_db::insert_integrity(&self.pool, id, &path)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(JobOutcome::Done)
    }

    async fn backup_job(&self) -> Result<JobOutcome, String> {
        let dir = self.settings.media_location.join("backups");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
        let path = dir.join(format!("immich-{stamp}.dump"));
        let url = self.settings.database_url.clone();
        let status = tokio::process::Command::new("pg_dump")
            .arg("--format=custom")
            .arg("--file")
            .arg(&path)
            .arg(&url)
            .status()
            .await
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("pg_dump exited {status}"));
        }
        Ok(JobOutcome::Done)
    }

    async fn notification_job(&self, job: &Job) -> Result<JobOutcome, String> {
        let album_id = job.data["id"]
            .as_str()
            .and_then(|text| Uuid::parse_str(text).ok());
        let recipient_id = job.data["recipientId"]
            .as_str()
            .and_then(|text| Uuid::parse_str(text).ok());
        let (Some(album_id), Some(recipient_id)) = (album_id, recipient_id) else {
            return Ok(JobOutcome::Skip);
        };
        match job.name {
            "NotifyAlbumUpdate" => {
                crate::album_notify::notify_album_update(self, album_id, recipient_id).await;
            }
            "NotifyAlbumInvite" => {
                let sender = job.data["senderName"].as_str().unwrap_or("Someone");
                crate::album_notify::invite(self, album_id, recipient_id, sender).await;
            }
            _ => return Ok(JobOutcome::Skip),
        }
        Ok(JobOutcome::Done)
    }

    async fn note_backup_failure(&self, error: &str) {
        let Ok(Some(admin)) = first_admin(&self.pool).await else {
            return;
        };
        let description = format!("Job DatabaseBackup failed with error: {error}");
        if let Ok(note) = insert_notification(
            &self.pool,
            Some(admin.id),
            "error",
            "JobFailed",
            "Job Failed",
            &description,
            None,
        )
        .await
        {
            self.hub
                .emit_user(&admin.id.to_string(), "on_notification", &note)
                .await;
        }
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
    root: &std::path::Path,
    dir: &std::path::Path,
    excluded: &globset::GlobSet,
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
        if path_excluded(&path, root, excluded) {
            continue;
        }
        if path.is_dir() {
            Box::pin(scan_dir(state, library, root, &path, excluded)).await?;
            continue;
        }
        set_library_asset_offline(&state.pool, library.id, &path.to_string_lossy(), false)
            .await
            .map_err(|e| e.to_string())?;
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

fn exclusion_set(patterns: &[String]) -> globset::GlobSet {
    let mut builder = globset::GlobSetBuilder::new();
    for pattern in patterns {
        if let Ok(glob) = globset::GlobBuilder::new(pattern)
            .case_insensitive(true)
            .literal_separator(false)
            .build()
        {
            builder.add(glob);
        }
    }
    builder
        .build()
        .unwrap_or_else(|_| globset::GlobSet::empty())
}

fn path_excluded(path: &std::path::Path, root: &std::path::Path, set: &globset::GlobSet) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let text = relative.to_string_lossy().replace('\\', "/");
    set.is_match(text)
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

#[cfg(test)]
mod tests {
    use super::{exclusion_set, path_excluded};

    #[test]
    fn synology_metadata_folders_are_excluded() {
        let set = exclusion_set(&[
            "**/@eaDir/**".into(),
            "**/._*".into(),
            "**/.stversions/**".into(),
        ]);
        let root = std::path::Path::new("/library");
        assert!(path_excluded(
            std::path::Path::new("/library/album/@eaDir/thumb.jpg"),
            root,
            &set
        ));
        assert!(path_excluded(
            std::path::Path::new("/library/._photo.jpg"),
            root,
            &set
        ));
        assert!(!path_excluded(
            std::path::Path::new("/library/album/photo.jpg"),
            root,
            &set
        ));
    }
}
