use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

pub const ASSET_SELECT: &str = r#"
SELECT
    a.id,
    a."ownerId" AS owner_id,
    a.type AS asset_type,
    a."originalPath" AS original_path,
    a."originalFileName" AS original_file_name,
    a."fileCreatedAt" AS file_created_at,
    a."fileModifiedAt" AS file_modified_at,
    a."localDateTime" AS local_date_time,
    a."createdAt" AS created_at,
    a."updatedAt" AS updated_at,
    a."isFavorite" AS is_favorite,
    a.duration,
    a.checksum,
    a."livePhotoVideoId" AS live_photo_video_id,
    a.thumbhash,
    a."isOffline" AS is_offline,
    a."libraryId" AS library_id,
    a."isExternal" AS is_external,
    a."deletedAt" AS deleted_at,
    a."stackId" AS stack_id,
    a."duplicateId" AS duplicate_id,
    a.visibility::text AS visibility,
    a.width,
    a.height,
    a."isEdited" AS is_edited,
    u.name AS owner_name,
    u.email AS owner_email,
    u."profileImagePath" AS owner_profile_image_path,
    u."avatarColor" AS owner_avatar_color,
    u."profileChangedAt" AS owner_profile_changed_at,
    e.make,
    e.model,
    e."exifImageWidth" AS exif_width,
    e."exifImageHeight" AS exif_height,
    e."fileSizeInByte" AS file_size,
    e.orientation,
    e."dateTimeOriginal" AS date_time_original,
    e."modifyDate" AS modify_date,
    e."timeZone" AS time_zone,
    e."lensModel" AS lens_model,
    e."fNumber" AS f_number,
    e."focalLength" AS focal_length,
    e.iso,
    e."exposureTime" AS exposure_time,
    e.latitude,
    e.longitude,
    e.city,
    e.state,
    e.country,
    e.description,
    e."projectionType" AS projection_type,
    e.rating,
    e.fps
FROM asset a
JOIN "user" u ON u.id = a."ownerId"
LEFT JOIN asset_exif e ON e."assetId" = a.id
"#;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AssetRecord {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub asset_type: String,
    pub original_path: String,
    pub original_file_name: String,
    pub file_created_at: DateTime<Utc>,
    pub file_modified_at: DateTime<Utc>,
    pub local_date_time: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub is_favorite: bool,
    pub duration: Option<i32>,
    pub checksum: Vec<u8>,
    pub live_photo_video_id: Option<Uuid>,
    pub thumbhash: Option<Vec<u8>>,
    pub is_offline: bool,
    pub library_id: Option<Uuid>,
    pub is_external: bool,
    pub deleted_at: Option<DateTime<Utc>>,
    pub stack_id: Option<Uuid>,
    pub duplicate_id: Option<Uuid>,
    pub visibility: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub is_edited: bool,
    pub owner_name: String,
    pub owner_email: String,
    pub owner_profile_image_path: String,
    pub owner_avatar_color: Option<String>,
    pub owner_profile_changed_at: DateTime<Utc>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub exif_width: Option<i32>,
    pub exif_height: Option<i32>,
    pub file_size: Option<i64>,
    pub orientation: Option<String>,
    pub date_time_original: Option<DateTime<Utc>>,
    pub modify_date: Option<DateTime<Utc>>,
    pub time_zone: Option<String>,
    pub lens_model: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub iso: Option<i32>,
    pub exposure_time: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub description: Option<String>,
    pub projection_type: Option<String>,
    pub rating: Option<i32>,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct NewAsset {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub asset_type: String,
    pub original_path: String,
    pub file_created_at: DateTime<Utc>,
    pub file_modified_at: DateTime<Utc>,
    pub local_date_time: DateTime<Utc>,
    pub is_favorite: bool,
    pub duration: Option<i32>,
    pub checksum: Vec<u8>,
    pub original_file_name: String,
    pub visibility: String,
    pub library_id: Option<Uuid>,
    pub is_external: bool,
    pub live_photo_video_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub enum AssetWrite {
    Created(Uuid),
    Duplicate { id: Uuid, trashed: bool },
}

pub async fn asset_by_id(pool: &PgPool, id: Uuid) -> Result<Option<AssetRecord>, sqlx::Error> {
    let sql = format!("{ASSET_SELECT} WHERE a.id = $1");
    sqlx::query_as(&sql).bind(id).fetch_optional(pool).await
}

pub async fn assets_by_ids(pool: &PgPool, ids: &[Uuid]) -> Result<Vec<AssetRecord>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!("{ASSET_SELECT} WHERE a.id = ANY($1)");
    sqlx::query_as(&sql).bind(ids).fetch_all(pool).await
}

pub async fn find_checksum(
    pool: &PgPool,
    owner_id: Uuid,
    checksum: &[u8],
    library_id: Option<Uuid>,
) -> Result<Option<(Uuid, bool)>, sqlx::Error> {
    let row: Option<(Uuid, bool)> = if let Some(library_id) = library_id {
        sqlx::query_as(
            r#"
            SELECT id, "deletedAt" IS NOT NULL
            FROM asset
            WHERE "ownerId" = $1 AND "libraryId" = $2 AND checksum = $3
            LIMIT 1
            "#,
        )
        .bind(owner_id)
        .bind(library_id)
        .bind(checksum)
        .fetch_optional(pool)
        .await?
    } else {
        sqlx::query_as(
            r#"
            SELECT id, "deletedAt" IS NOT NULL
            FROM asset
            WHERE "ownerId" = $1 AND "libraryId" IS NULL AND checksum = $2
            LIMIT 1
            "#,
        )
        .bind(owner_id)
        .bind(checksum)
        .fetch_optional(pool)
        .await?
    };
    Ok(row)
}

pub async fn insert_asset(pool: &PgPool, asset: NewAsset) -> Result<AssetWrite, sqlx::Error> {
    if let Some((id, trashed)) =
        find_checksum(pool, asset.owner_id, &asset.checksum, asset.library_id).await?
    {
        return Ok(AssetWrite::Duplicate { id, trashed });
    }
    let result = sqlx::query(
        r#"
        INSERT INTO asset (
            id, "ownerId", type, "originalPath", "fileCreatedAt", "fileModifiedAt", "localDateTime",
            "isFavorite", duration, checksum, "checksumAlgorithm", "originalFileName",
            visibility, "libraryId", "isExternal", "livePhotoVideoId", status
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7,
            $8, $9, $10, 'sha1'::asset_checksum_algorithm_enum, $11,
            $12::asset_visibility_enum, $13, $14, $15, 'active'::assets_status_enum
        )
        "#,
    )
    .bind(asset.id)
    .bind(asset.owner_id)
    .bind(&asset.asset_type)
    .bind(&asset.original_path)
    .bind(asset.file_created_at)
    .bind(asset.file_modified_at)
    .bind(asset.local_date_time)
    .bind(asset.is_favorite)
    .bind(asset.duration)
    .bind(&asset.checksum)
    .bind(&asset.original_file_name)
    .bind(&asset.visibility)
    .bind(asset.library_id)
    .bind(asset.is_external)
    .bind(asset.live_photo_video_id)
    .execute(pool)
    .await;

    match result {
        Ok(_) => {
            let _ = sqlx::query(
                r#"INSERT INTO asset_job_status ("assetId") VALUES ($1) ON CONFLICT ("assetId") DO NOTHING"#,
            )
            .bind(asset.id)
            .execute(pool)
            .await;
            Ok(AssetWrite::Created(asset.id))
        }
        Err(error) if crate::is_unique_violation(&error) => {
            if let Some((id, trashed)) =
                find_checksum(pool, asset.owner_id, &asset.checksum, asset.library_id).await?
            {
                Ok(AssetWrite::Duplicate { id, trashed })
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

pub async fn can_view_asset(
    pool: &PgPool,
    viewer: Uuid,
    asset_id: Uuid,
    link_id: Option<Uuid>,
) -> Result<bool, sqlx::Error> {
    if let Some(link_id) = link_id {
        let allowed: bool = sqlx::query_scalar(
            r#"
            SELECT EXISTS (
                SELECT 1 FROM shared_link_asset sla
                WHERE sla."sharedLinkId" = $1 AND sla."assetId" = $2
            ) OR EXISTS (
                SELECT 1 FROM shared_link sl
                JOIN album_asset aa ON aa."albumId" = sl."albumId"
                WHERE sl.id = $1 AND aa."assetId" = $2
                  AND (sl."expiresAt" IS NULL OR sl."expiresAt" > now())
            )
            "#,
        )
        .bind(link_id)
        .bind(asset_id)
        .fetch_one(pool)
        .await?;
        return Ok(allowed);
    }
    let allowed: bool = sqlx::query_scalar(
        r#"
        SELECT EXISTS (
            SELECT 1 FROM asset a
            WHERE a.id = $2 AND (
                a."ownerId" = $1
                OR EXISTS (
                    SELECT 1 FROM partner p
                    WHERE p."sharedById" = a."ownerId" AND p."sharedWithId" = $1
                )
                OR EXISTS (
                    SELECT 1 FROM album_asset aa
                    JOIN album_user au ON au."albumId" = aa."albumId"
                    WHERE aa."assetId" = a.id AND au."userId" = $1
                )
            )
        )
        "#,
    )
    .bind(viewer)
    .bind(asset_id)
    .fetch_one(pool)
    .await?;
    Ok(allowed)
}

pub async fn upsert_asset_file(
    pool: &PgPool,
    asset_id: Uuid,
    kind: &str,
    path: &str,
    edited: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO asset_file ("assetId", type, path, "isEdited")
        VALUES ($1, $2, $3, $4)
        ON CONFLICT ("assetId", type, "isEdited") DO UPDATE SET path = EXCLUDED.path
        "#,
    )
    .bind(asset_id)
    .bind(kind)
    .bind(path)
    .bind(edited)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn asset_file_path(
    pool: &PgPool,
    asset_id: Uuid,
    kind: &str,
    edited: bool,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT path FROM asset_file
        WHERE "assetId" = $1 AND type = $2 AND "isEdited" = $3
        ORDER BY "createdAt" DESC
        LIMIT 1
        "#,
    )
    .bind(asset_id)
    .bind(kind)
    .bind(edited)
    .fetch_optional(pool)
    .await
}

pub async fn delete_asset_file(
    pool: &PgPool,
    asset_id: Uuid,
    kind: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"DELETE FROM asset_file WHERE "assetId" = $1 AND type = $2 AND "isEdited" = false"#,
    )
    .bind(asset_id)
    .bind(kind)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn locked_exif(
    pool: &PgPool,
    asset_id: Uuid,
) -> Result<Option<(Vec<String>, serde_json::Value)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT COALESCE("lockedProperties", '{}'),
               jsonb_build_object(
                   'description', description,
                   'dateTimeOriginal', "dateTimeOriginal",
                   'latitude', latitude,
                   'longitude', longitude,
                   'rating', rating,
                   'timeZone', "timeZone"
               )
        FROM asset_exif WHERE "assetId" = $1
        "#,
    )
    .bind(asset_id)
    .fetch_optional(pool)
    .await
}

pub async fn asset_file_paths(pool: &PgPool, asset_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT path FROM asset_file WHERE "assetId" = $1"#)
        .bind(asset_id)
        .fetch_all(pool)
        .await
}

#[derive(Debug, Clone, Default)]
pub struct ExifWrite {
    pub make: Option<String>,
    pub model: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub file_size: Option<i64>,
    pub orientation: Option<String>,
    pub date_time_original: Option<DateTime<Utc>>,
    pub modify_date: Option<DateTime<Utc>>,
    pub time_zone: Option<String>,
    pub lens_model: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub iso: Option<i32>,
    pub exposure_time: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub description: Option<String>,
    pub projection_type: Option<String>,
    pub rating: Option<i32>,
    pub fps: Option<f64>,
}

pub async fn upsert_exif(
    pool: &PgPool,
    asset_id: Uuid,
    exif: &ExifWrite,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO asset_exif (
            "assetId", make, model, "exifImageWidth", "exifImageHeight", "fileSizeInByte",
            orientation, "dateTimeOriginal", "modifyDate", "timeZone", "lensModel",
            "fNumber", "focalLength", iso, "exposureTime", latitude, longitude,
            city, state, country, description, "projectionType", rating, fps
        ) VALUES (
            $1, $2, $3, $4, $5, $6,
            $7, $8, $9, $10, $11,
            $12, $13, $14, $15, $16, $17,
            $18, $19, $20, COALESCE($21, ''), $22, $23, $24
        )
        ON CONFLICT ("assetId") DO UPDATE SET
            make = CASE WHEN 'make' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.make ELSE COALESCE(EXCLUDED.make, asset_exif.make) END,
            model = CASE WHEN 'model' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.model ELSE COALESCE(EXCLUDED.model, asset_exif.model) END,
            "exifImageWidth" = COALESCE(EXCLUDED."exifImageWidth", asset_exif."exifImageWidth"),
            "exifImageHeight" = COALESCE(EXCLUDED."exifImageHeight", asset_exif."exifImageHeight"),
            "fileSizeInByte" = COALESCE(EXCLUDED."fileSizeInByte", asset_exif."fileSizeInByte"),
            orientation = COALESCE(EXCLUDED.orientation, asset_exif.orientation),
            "dateTimeOriginal" = CASE WHEN 'dateTimeOriginal' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif."dateTimeOriginal" ELSE COALESCE(EXCLUDED."dateTimeOriginal", asset_exif."dateTimeOriginal") END,
            "modifyDate" = COALESCE(EXCLUDED."modifyDate", asset_exif."modifyDate"),
            "timeZone" = CASE WHEN 'timeZone' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif."timeZone" ELSE COALESCE(EXCLUDED."timeZone", asset_exif."timeZone") END,
            "lensModel" = COALESCE(EXCLUDED."lensModel", asset_exif."lensModel"),
            "fNumber" = COALESCE(EXCLUDED."fNumber", asset_exif."fNumber"),
            "focalLength" = COALESCE(EXCLUDED."focalLength", asset_exif."focalLength"),
            iso = COALESCE(EXCLUDED.iso, asset_exif.iso),
            "exposureTime" = COALESCE(EXCLUDED."exposureTime", asset_exif."exposureTime"),
            latitude = CASE WHEN 'latitude' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.latitude ELSE COALESCE(EXCLUDED.latitude, asset_exif.latitude) END,
            longitude = CASE WHEN 'longitude' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.longitude ELSE COALESCE(EXCLUDED.longitude, asset_exif.longitude) END,
            city = COALESCE(EXCLUDED.city, asset_exif.city),
            state = COALESCE(EXCLUDED.state, asset_exif.state),
            country = COALESCE(EXCLUDED.country, asset_exif.country),
            description = CASE WHEN 'description' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.description ELSE COALESCE(EXCLUDED.description, asset_exif.description) END,
            "projectionType" = COALESCE(EXCLUDED."projectionType", asset_exif."projectionType"),
            rating = CASE WHEN 'rating' = ANY(COALESCE(asset_exif."lockedProperties", '{}')) THEN asset_exif.rating ELSE COALESCE(EXCLUDED.rating, asset_exif.rating) END,
            fps = COALESCE(EXCLUDED.fps, asset_exif.fps)
        "#,
    )
    .bind(asset_id)
    .bind(&exif.make)
    .bind(&exif.model)
    .bind(exif.width)
    .bind(exif.height)
    .bind(exif.file_size)
    .bind(&exif.orientation)
    .bind(exif.date_time_original)
    .bind(exif.modify_date)
    .bind(&exif.time_zone)
    .bind(&exif.lens_model)
    .bind(exif.f_number)
    .bind(exif.focal_length)
    .bind(exif.iso)
    .bind(&exif.exposure_time)
    .bind(exif.latitude)
    .bind(exif.longitude)
    .bind(&exif.city)
    .bind(&exif.state)
    .bind(&exif.country)
    .bind(&exif.description)
    .bind(&exif.projection_type)
    .bind(exif.rating)
    .bind(exif.fps)
    .execute(pool)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn lock_exif(
    pool: &PgPool,
    asset_id: Uuid,
    description: Option<String>,
    date_time_original: Option<DateTime<Utc>>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    rating: Option<Option<i32>>,
    time_zone: Option<String>,
    lock_names: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO asset_exif ("assetId", description, "dateTimeOriginal", latitude, longitude, rating, "timeZone", "lockedProperties")
        VALUES ($1, COALESCE($2, ''), $3, $4, $5, $6, $7, $8)
        ON CONFLICT ("assetId") DO UPDATE SET
            description = COALESCE($2, asset_exif.description),
            "dateTimeOriginal" = COALESCE($3, asset_exif."dateTimeOriginal"),
            latitude = COALESCE($4, asset_exif.latitude),
            longitude = COALESCE($5, asset_exif.longitude),
            rating = CASE WHEN $9 THEN $6 ELSE asset_exif.rating END,
            "timeZone" = COALESCE($7, asset_exif."timeZone"),
            "lockedProperties" = (
                SELECT ARRAY(SELECT DISTINCT unnest(COALESCE(asset_exif."lockedProperties", '{}') || $8))
            )
        "#,
    )
    .bind(asset_id)
    .bind(description)
    .bind(date_time_original)
    .bind(latitude)
    .bind(longitude)
    .bind(rating.flatten())
    .bind(time_zone)
    .bind(lock_names)
    .bind(rating.is_some())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_asset_fields(
    pool: &PgPool,
    id: Uuid,
    is_favorite: Option<bool>,
    visibility: Option<String>,
    live_photo_video_id: Option<Option<Uuid>>,
    duplicate_id: Option<Option<Uuid>>,
    duration: Option<i32>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE asset SET
            "isFavorite" = COALESCE($2, "isFavorite"),
            visibility = CASE WHEN $3::text IS NULL THEN visibility ELSE $3::asset_visibility_enum END,
            "livePhotoVideoId" = CASE WHEN $4 THEN $5 ELSE "livePhotoVideoId" END,
            "duplicateId" = CASE WHEN $6 THEN $7 ELSE "duplicateId" END,
            duration = COALESCE($8, duration)
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(is_favorite)
    .bind(&visibility)
    .bind(live_photo_video_id.is_some())
    .bind(live_photo_video_id.flatten())
    .bind(duplicate_id.is_some())
    .bind(duplicate_id.flatten())
    .bind(duration)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_media_props(
    pool: &PgPool,
    id: Uuid,
    thumbhash: Option<&[u8]>,
    width: Option<i32>,
    height: Option<i32>,
    original_path: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE asset SET
            thumbhash = COALESCE($2, thumbhash),
            width = COALESCE($3, width),
            height = COALESCE($4, height),
            "originalPath" = COALESCE($5, "originalPath")
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(thumbhash)
    .bind(width)
    .bind(height)
    .bind(original_path)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn trash_assets(
    pool: &PgPool,
    owner_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        UPDATE asset SET "deletedAt" = now(), status = 'trashed'::assets_status_enum
        WHERE "ownerId" = $1 AND id = ANY($2) AND "deletedAt" IS NULL
        RETURNING id
        "#,
    )
    .bind(owner_id)
    .bind(ids)
    .fetch_all(pool)
    .await
}

pub async fn restore_assets(
    pool: &PgPool,
    owner_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        UPDATE asset SET "deletedAt" = NULL, status = 'active'::assets_status_enum
        WHERE "ownerId" = $1 AND id = ANY($2)
        RETURNING id
        "#,
    )
    .bind(owner_id)
    .bind(ids)
    .fetch_all(pool)
    .await
}

pub async fn delete_assets(
    pool: &PgPool,
    owner_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"DELETE FROM asset WHERE "ownerId" = $1 AND id = ANY($2) RETURNING id, "originalPath""#,
    )
    .bind(owner_id)
    .bind(ids)
    .fetch_all(pool)
    .await
}

pub async fn trashed_assets(
    pool: &PgPool,
    owner_id: Uuid,
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT id, "originalPath" FROM asset WHERE "ownerId" = $1 AND "deletedAt" IS NOT NULL"#,
    )
    .bind(owner_id)
    .fetch_all(pool)
    .await
}

pub async fn mark_job(pool: &PgPool, asset_id: Uuid, column: &str) -> Result<(), sqlx::Error> {
    let sql = match column {
        "faces" => {
            r#"UPDATE asset_job_status SET "facesRecognizedAt" = now() WHERE "assetId" = $1"#
        }
        "duplicates" => {
            r#"UPDATE asset_job_status SET "duplicatesDetectedAt" = now() WHERE "assetId" = $1"#
        }
        _ => r#"UPDATE asset_job_status SET "metadataExtractedAt" = now() WHERE "assetId" = $1"#,
    };
    sqlx::query(sql).bind(asset_id).execute(pool).await?;
    Ok(())
}

pub async fn assets_missing_metadata(pool: &PgPool, limit: i64) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        LEFT JOIN asset_job_status j ON j."assetId" = a.id
        WHERE a."deletedAt" IS NULL AND j."metadataExtractedAt" IS NULL
        ORDER BY a."createdAt" DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn assets_missing_thumbnail(pool: &PgPool, limit: i64) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        WHERE a."deletedAt" IS NULL AND a.type = 'IMAGE'
          AND NOT EXISTS (
            SELECT 1 FROM asset_file f WHERE f."assetId" = a.id AND f.type = 'thumbnail'
          )
        ORDER BY a."createdAt" DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn assets_missing_clip(pool: &PgPool, limit: i64) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        WHERE a."deletedAt" IS NULL AND a.type = 'IMAGE'
          AND NOT EXISTS (SELECT 1 FROM smart_search s WHERE s."assetId" = a.id)
        ORDER BY a."createdAt" DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn assets_missing_faces(pool: &PgPool, limit: i64) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        LEFT JOIN asset_job_status j ON j."assetId" = a.id
        WHERE a."deletedAt" IS NULL AND a.type = 'IMAGE' AND j."facesRecognizedAt" IS NULL
        ORDER BY a."createdAt" DESC
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

#[derive(Debug, Clone)]
pub struct TimelineFilter {
    pub user_id: Uuid,
    pub owner_id: Option<Uuid>,
    pub album_id: Option<Uuid>,
    pub person_id: Option<Uuid>,
    pub tag_id: Option<Uuid>,
    pub is_favorite: Option<bool>,
    pub trashed: bool,
    pub with_stacked: bool,
    pub with_partners: bool,
    pub order_desc: bool,
    pub order_by_created: bool,
    pub visibility: Option<String>,
    pub bucket: Option<DateTime<Utc>>,
    pub bbox: Option<(f64, f64, f64, f64)>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TimelineRow {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub is_favorite: bool,
    pub visibility: String,
    pub is_trashed: bool,
    pub is_image: bool,
    pub thumbhash: Option<Vec<u8>>,
    pub created_at: DateTime<Utc>,
    pub file_created_at: DateTime<Utc>,
    pub local_date_time: DateTime<Utc>,
    pub duration: Option<i32>,
    pub stack_id: Option<Uuid>,
    pub stack_count: Option<i64>,
    pub projection_type: Option<String>,
    pub live_photo_video_id: Option<Uuid>,
    pub city: Option<String>,
    pub country: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BucketRow {
    pub bucket: String,
    pub count: i64,
}

fn push_timeline_scope<'a>(q: &mut QueryBuilder<'a, Postgres>, filter: &'a TimelineFilter) {
    q.push(" WHERE 1=1 ");
    if filter.trashed {
        q.push(r#" AND a."deletedAt" IS NOT NULL "#);
    } else {
        q.push(r#" AND a."deletedAt" IS NULL "#);
    }
    if let Some(album_id) = filter.album_id {
        q.push(r#" AND EXISTS (SELECT 1 FROM album_asset aa WHERE aa."assetId" = a.id AND aa."albumId" = "#);
        q.push_bind(album_id);
        q.push(r#" ) AND EXISTS (SELECT 1 FROM album_user au WHERE au."albumId" = "#);
        q.push_bind(album_id);
        q.push(r#" AND au."userId" = "#);
        q.push_bind(filter.user_id);
        q.push(") ");
    } else if let Some(owner_id) = filter.owner_id {
        q.push(r#" AND a."ownerId" = "#);
        q.push_bind(owner_id);
        q.push(r#" AND (a."ownerId" = "#);
        q.push_bind(filter.user_id);
        q.push(
            r#" OR EXISTS (SELECT 1 FROM partner p WHERE p."sharedById" = a."ownerId" AND p."sharedWithId" = "#,
        );
        q.push_bind(filter.user_id);
        q.push(")) ");
    } else if filter.with_partners {
        q.push(r#" AND (a."ownerId" = "#);
        q.push_bind(filter.user_id);
        q.push(
            r#" OR EXISTS (SELECT 1 FROM partner p WHERE p."sharedById" = a."ownerId" AND p."sharedWithId" = "#,
        );
        q.push_bind(filter.user_id);
        q.push(r#" AND p."inTimeline")) "#);
    } else {
        q.push(r#" AND a."ownerId" = "#);
        q.push_bind(filter.user_id);
    }
    if let Some(visibility) = &filter.visibility {
        q.push(" AND a.visibility = ");
        q.push_bind(visibility);
        q.push("::asset_visibility_enum ");
    } else if !filter.trashed {
        q.push(" AND a.visibility = 'timeline'::asset_visibility_enum ");
    }
    if let Some(favorite) = filter.is_favorite {
        q.push(r#" AND a."isFavorite" = "#);
        q.push_bind(favorite);
    }
    if let Some(person_id) = filter.person_id {
        q.push(
            r#" AND EXISTS (SELECT 1 FROM asset_face f WHERE f."assetId" = a.id AND f."deletedAt" IS NULL AND f."personGroupId" = "#,
        );
        q.push_bind(person_id);
        q.push(") ");
    }
    if let Some(tag_id) = filter.tag_id {
        q.push(
            r#" AND EXISTS (SELECT 1 FROM tag_asset t WHERE t."assetId" = a.id AND t."tagId" = "#,
        );
        q.push_bind(tag_id);
        q.push(") ");
    }
    if filter.with_stacked {
        q.push(
            r#" AND (a."stackId" IS NULL OR a.id = (SELECT s."primaryAssetId" FROM stack s WHERE s.id = a."stackId")) "#,
        );
    }
    if let Some(bucket) = filter.bucket {
        q.push(r#" AND date_trunc('month', a."localDateTime" AT TIME ZONE 'UTC') = date_trunc('month', "#);
        q.push_bind(bucket);
        q.push(" AT TIME ZONE 'UTC') ");
    }
    if let Some((west, south, east, north)) = filter.bbox {
        q.push(" AND e.longitude >= ");
        q.push_bind(west);
        q.push(" AND e.longitude <= ");
        q.push_bind(east);
        q.push(" AND e.latitude >= ");
        q.push_bind(south);
        q.push(" AND e.latitude <= ");
        q.push_bind(north);
    }
}

pub async fn timeline_buckets(
    pool: &PgPool,
    filter: &TimelineFilter,
) -> Result<Vec<BucketRow>, sqlx::Error> {
    let mut q = QueryBuilder::new(
        r#"
        SELECT to_char(date_trunc('month', a."localDateTime" AT TIME ZONE 'UTC'), 'YYYY-MM-DD') AS bucket,
               count(*)::bigint AS count
        FROM asset a
        LEFT JOIN asset_exif e ON e."assetId" = a.id
        "#,
    );
    push_timeline_scope(&mut q, filter);
    q.push(" GROUP BY 1 ORDER BY 1 ");
    if filter.order_desc {
        q.push(" DESC ");
    }
    q.build_query_as().fetch_all(pool).await
}

pub async fn timeline_bucket(
    pool: &PgPool,
    filter: &TimelineFilter,
) -> Result<Vec<TimelineRow>, sqlx::Error> {
    let order_col = if filter.order_by_created {
        r#"a."createdAt""#
    } else {
        r#"a."localDateTime""#
    };
    let mut q = QueryBuilder::new(
        r#"
        SELECT a.id, a."ownerId" AS owner_id, a.width, a.height, a."isFavorite" AS is_favorite,
               a.visibility::text AS visibility, a."deletedAt" IS NOT NULL AS is_trashed,
               a.type = 'IMAGE' AS is_image, a.thumbhash, a."createdAt" AS created_at,
               a."fileCreatedAt" AS file_created_at, a."localDateTime" AS local_date_time, a.duration,
               a."stackId" AS stack_id,
               CASE WHEN a."stackId" IS NULL THEN NULL
                    ELSE (SELECT count(*)::bigint FROM asset s WHERE s."stackId" = a."stackId") END AS stack_count,
               e."projectionType" AS projection_type, a."livePhotoVideoId" AS live_photo_video_id,
               e.city, e.country, e.latitude, e.longitude
        FROM asset a
        LEFT JOIN asset_exif e ON e."assetId" = a.id
        "#,
    );
    push_timeline_scope(&mut q, filter);
    q.push(" ORDER BY ");
    q.push(order_col);
    q.push(if filter.order_desc {
        " DESC, a.id DESC "
    } else {
        " ASC, a.id ASC "
    });
    q.build_query_as().fetch_all(pool).await
}

#[derive(Debug, Clone)]
pub struct AssetSearch {
    pub user_id: Uuid,
    pub file_name_like: Option<String>,
    pub description_like: Option<String>,
    pub city: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub country: Option<String>,
    pub types: Vec<String>,
    pub is_favorite: Option<bool>,
    pub visibility: Option<String>,
    pub taken_after: Option<DateTime<Utc>>,
    pub taken_before: Option<DateTime<Utc>>,
    pub person_ids: Vec<Uuid>,
    pub limit: i64,
    pub offset: i64,
}

fn push_search<'a>(q: &mut QueryBuilder<'a, Postgres>, search: &'a AssetSearch) {
    q.push(r#" WHERE a."ownerId" = "#);
    q.push_bind(search.user_id);
    q.push(r#" AND a."deletedAt" IS NULL "#);
    if let Some(name) = &search.file_name_like {
        q.push(r#" AND a."originalFileName" ILIKE "#);
        q.push_bind(name);
    }
    if let Some(description) = &search.description_like {
        q.push(" AND e.description ILIKE ");
        q.push_bind(description);
    }
    if let Some(city) = &search.city {
        q.push(" AND e.city = ");
        q.push_bind(city);
    }
    if let Some(make) = &search.make {
        q.push(" AND e.make = ");
        q.push_bind(make);
    }
    if let Some(model) = &search.model {
        q.push(" AND e.model = ");
        q.push_bind(model);
    }
    if let Some(country) = &search.country {
        q.push(" AND e.country = ");
        q.push_bind(country);
    }
    if !search.types.is_empty() {
        q.push(" AND a.type = ANY(");
        q.push_bind(&search.types);
        q.push(") ");
    }
    if let Some(favorite) = search.is_favorite {
        q.push(r#" AND a."isFavorite" = "#);
        q.push_bind(favorite);
    }
    if let Some(visibility) = &search.visibility {
        q.push(" AND a.visibility = ");
        q.push_bind(visibility);
        q.push("::asset_visibility_enum ");
    }
    if let Some(after) = search.taken_after {
        q.push(r#" AND COALESCE(e."dateTimeOriginal", a."localDateTime") >= "#);
        q.push_bind(after);
    }
    if let Some(before) = search.taken_before {
        q.push(r#" AND COALESCE(e."dateTimeOriginal", a."localDateTime") <= "#);
        q.push_bind(before);
    }
    if !search.person_ids.is_empty() {
        q.push(
            r#" AND EXISTS (SELECT 1 FROM asset_face f WHERE f."assetId" = a.id AND f."deletedAt" IS NULL AND f."personGroupId" = ANY("#,
        );
        q.push_bind(&search.person_ids);
        q.push(")) ");
    }
}

pub async fn search_assets(
    pool: &PgPool,
    search: &AssetSearch,
) -> Result<(i64, Vec<AssetRecord>), sqlx::Error> {
    let mut count = QueryBuilder::new(
        r#"SELECT count(*)::bigint FROM asset a LEFT JOIN asset_exif e ON e."assetId" = a.id"#,
    );
    push_search(&mut count, search);
    let total: i64 = count.build_query_scalar().fetch_one(pool).await?;

    let mut q = QueryBuilder::new(ASSET_SELECT);
    push_search(&mut q, search);
    q.push(r#" ORDER BY COALESCE(e."dateTimeOriginal", a."localDateTime") DESC "#);
    q.push(" LIMIT ");
    q.push_bind(search.limit);
    q.push(" OFFSET ");
    q.push_bind(search.offset);
    let items = q.build_query_as().fetch_all(pool).await?;
    Ok((total, items))
}

pub async fn smart_search(
    pool: &PgPool,
    owner_id: Uuid,
    vector: &str,
    limit: i64,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT s."assetId"
        FROM smart_search s
        JOIN asset a ON a.id = s."assetId"
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL
        ORDER BY s.embedding <=> $2::vector
        LIMIT $3
        "#,
    )
    .bind(owner_id)
    .bind(vector)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn upsert_embedding(
    pool: &PgPool,
    asset_id: Uuid,
    vector: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO smart_search ("assetId", embedding) VALUES ($1, $2::vector)
        ON CONFLICT ("assetId") DO UPDATE SET embedding = EXCLUDED.embedding
        "#,
    )
    .bind(asset_id)
    .bind(vector)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn stored_embedding(
    pool: &PgPool,
    asset_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT embedding::text FROM smart_search WHERE "assetId" = $1"#)
        .bind(asset_id)
        .fetch_optional(pool)
        .await
}

pub async fn nearest_duplicate(
    pool: &PgPool,
    owner_id: Uuid,
    asset_id: Uuid,
    vector: &str,
) -> Result<Option<(Uuid, f64)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT s."assetId" AS asset_id, (s.embedding <=> $3::vector) AS distance
        FROM smart_search s
        JOIN asset a ON a.id = s."assetId"
        WHERE a."ownerId" = $1 AND a.id <> $2 AND a."deletedAt" IS NULL
        ORDER BY s.embedding <=> $3::vector
        LIMIT 1
        "#,
    )
    .bind(owner_id)
    .bind(asset_id)
    .bind(vector)
    .fetch_optional(pool)
    .await
}

pub async fn set_duplicate(
    pool: &PgPool,
    asset_id: Uuid,
    other_id: Uuid,
) -> Result<Uuid, sqlx::Error> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"SELECT "duplicateId" FROM asset WHERE id = $1 AND "duplicateId" IS NOT NULL"#,
    )
    .bind(other_id)
    .fetch_optional(pool)
    .await?;
    let duplicate_id = existing.unwrap_or_else(Uuid::new_v4);
    sqlx::query(r#"UPDATE asset SET "duplicateId" = $2 WHERE id = $1 OR id = $3"#)
        .bind(asset_id)
        .bind(duplicate_id)
        .bind(other_id)
        .execute(pool)
        .await?;
    Ok(duplicate_id)
}

pub async fn stack_info(
    pool: &PgPool,
    stack_id: Uuid,
) -> Result<Option<(Uuid, Uuid, i64)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT s.id, s."primaryAssetId",
               (SELECT count(*)::bigint FROM asset a WHERE a."stackId" = s.id)
        FROM stack s WHERE s.id = $1
        "#,
    )
    .bind(stack_id)
    .fetch_optional(pool)
    .await
}

pub async fn usage_totals(
    pool: &PgPool,
    owner_id: Option<Uuid>,
) -> Result<Vec<UsageRow>, sqlx::Error> {
    if let Some(owner_id) = owner_id {
        sqlx::query_as(
            r#"
            SELECT a."ownerId" AS user_id, u.name AS user_name,
                   count(*) FILTER (WHERE a.type = 'IMAGE')::bigint AS photos,
                   count(*) FILTER (WHERE a.type = 'VIDEO')::bigint AS videos,
                   COALESCE(sum(e."fileSizeInByte"), 0)::bigint AS usage,
                   COALESCE(sum(e."fileSizeInByte") FILTER (WHERE a.type = 'IMAGE'), 0)::bigint AS usage_photos,
                   COALESCE(sum(e."fileSizeInByte") FILTER (WHERE a.type = 'VIDEO'), 0)::bigint AS usage_videos,
                   u."quotaSizeInBytes" AS quota_size_in_bytes
            FROM asset a
            JOIN "user" u ON u.id = a."ownerId"
            LEFT JOIN asset_exif e ON e."assetId" = a.id
            WHERE a."deletedAt" IS NULL AND a."ownerId" = $1
            GROUP BY a."ownerId", u.name, u."quotaSizeInBytes"
            "#,
        )
        .bind(owner_id)
        .fetch_all(pool)
        .await
    } else {
        sqlx::query_as(
            r#"
            SELECT a."ownerId" AS user_id, u.name AS user_name,
                   count(*) FILTER (WHERE a.type = 'IMAGE')::bigint AS photos,
                   count(*) FILTER (WHERE a.type = 'VIDEO')::bigint AS videos,
                   COALESCE(sum(e."fileSizeInByte"), 0)::bigint AS usage,
                   COALESCE(sum(e."fileSizeInByte") FILTER (WHERE a.type = 'IMAGE'), 0)::bigint AS usage_photos,
                   COALESCE(sum(e."fileSizeInByte") FILTER (WHERE a.type = 'VIDEO'), 0)::bigint AS usage_videos,
                   u."quotaSizeInBytes" AS quota_size_in_bytes
            FROM asset a
            JOIN "user" u ON u.id = a."ownerId"
            LEFT JOIN asset_exif e ON e."assetId" = a.id
            WHERE a."deletedAt" IS NULL
            GROUP BY a."ownerId", u.name, u."quotaSizeInBytes"
            "#,
        )
        .fetch_all(pool)
        .await
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UsageRow {
    pub user_id: Uuid,
    pub user_name: String,
    pub photos: i64,
    pub videos: i64,
    pub usage: i64,
    pub usage_photos: i64,
    pub usage_videos: i64,
    pub quota_size_in_bytes: Option<i64>,
}

pub async fn version_history(
    pool: &PgPool,
) -> Result<Vec<(Uuid, DateTime<Utc>, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT id, "createdAt", version FROM version_history ORDER BY "createdAt" DESC"#,
    )
    .fetch_all(pool)
    .await
}
