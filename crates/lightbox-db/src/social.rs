use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AlbumRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub thumbnail_asset_id: Option<Uuid>,
    pub is_activity_enabled: bool,
    pub album_order: String,
    pub asset_count: i64,
    pub user_count: i64,
    pub has_shared_link: bool,
    pub owner_id: Uuid,
}

pub async fn list_albums(pool: &PgPool, user_id: Uuid) -> Result<Vec<AlbumRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT a.id, a."albumName" AS name, a.description, a."createdAt" AS created_at, a."updatedAt" AS updated_at,
               a."albumThumbnailAssetId" AS thumbnail_asset_id, a."isActivityEnabled" AS is_activity_enabled,
               a."order" AS album_order,
               (SELECT count(*)::bigint FROM album_asset aa WHERE aa."albumId" = a.id) AS asset_count,
               (SELECT count(*)::bigint FROM album_user au WHERE au."albumId" = a.id) AS user_count,
               EXISTS (SELECT 1 FROM shared_link sl WHERE sl."albumId" = a.id) AS has_shared_link,
               (SELECT au."userId" FROM album_user au WHERE au."albumId" = a.id AND au.role = 'owner'::album_user_role_enum LIMIT 1) AS owner_id
        FROM album a
        JOIN album_user me ON me."albumId" = a.id AND me."userId" = $1
        WHERE a."deletedAt" IS NULL
        ORDER BY a."updatedAt" DESC
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn album_by_id(pool: &PgPool, id: Uuid) -> Result<Option<AlbumRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT a.id, a."albumName" AS name, a.description, a."createdAt" AS created_at, a."updatedAt" AS updated_at,
               a."albumThumbnailAssetId" AS thumbnail_asset_id, a."isActivityEnabled" AS is_activity_enabled,
               a."order" AS album_order,
               (SELECT count(*)::bigint FROM album_asset aa WHERE aa."albumId" = a.id) AS asset_count,
               (SELECT count(*)::bigint FROM album_user au WHERE au."albumId" = a.id) AS user_count,
               EXISTS (SELECT 1 FROM shared_link sl WHERE sl."albumId" = a.id) AS has_shared_link,
               (SELECT au."userId" FROM album_user au WHERE au."albumId" = a.id AND au.role = 'owner'::album_user_role_enum LIMIT 1) AS owner_id
        FROM album a WHERE a.id = $1 AND a."deletedAt" IS NULL
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub async fn album_role(
    pool: &PgPool,
    album_id: Uuid,
    user_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        r#"SELECT role::text FROM album_user WHERE "albumId" = $1 AND "userId" = $2"#,
    )
    .bind(album_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

pub async fn album_owned_by_name(
    pool: &PgPool,
    owner_id: Uuid,
    name: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM album a
        JOIN album_user au ON au."albumId" = a.id AND au."userId" = $1 AND au.role = 'owner'::album_user_role_enum
        WHERE a."albumName" = $2 AND a."deletedAt" IS NULL
        ORDER BY a."createdAt"
        LIMIT 1
        "#,
    )
    .bind(owner_id)
    .bind(name)
    .fetch_optional(pool)
    .await
}

pub async fn create_album(
    pool: &PgPool,
    owner_id: Uuid,
    name: &str,
    description: Option<&str>,
    asset_ids: &[Uuid],
) -> Result<Uuid, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO album ("albumName", description) VALUES ($1, $2) RETURNING id"#,
    )
    .bind(name)
    .bind(description)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        r#"INSERT INTO album_user ("albumId", "userId", role) VALUES ($1, $2, 'owner'::album_user_role_enum)"#,
    )
    .bind(id)
    .bind(owner_id)
    .execute(pool)
    .await?;
    if !asset_ids.is_empty() {
        add_album_assets(pool, id, asset_ids).await?;
    }
    Ok(id)
}

pub async fn update_album(
    pool: &PgPool,
    id: Uuid,
    name: Option<String>,
    description: Option<Option<String>>,
    thumbnail: Option<Option<Uuid>>,
    activity: Option<bool>,
    order: Option<String>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE album SET
            "albumName" = COALESCE($2, "albumName"),
            description = CASE WHEN $3 THEN $4 ELSE description END,
            "albumThumbnailAssetId" = CASE WHEN $5 THEN $6 ELSE "albumThumbnailAssetId" END,
            "isActivityEnabled" = COALESCE($7, "isActivityEnabled"),
            "order" = COALESCE($8, "order")
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(description.is_some())
    .bind(description.flatten())
    .bind(thumbnail.is_some())
    .bind(thumbnail.flatten())
    .bind(activity)
    .bind(order)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_album(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE album SET "deletedAt" = now() WHERE id = $1"#)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn add_album_assets(
    pool: &PgPool,
    album_id: Uuid,
    asset_ids: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO album_asset ("albumId", "assetId")
        SELECT $1, unnest($2::uuid[])
        ON CONFLICT DO NOTHING
        RETURNING "assetId"
        "#,
    )
    .bind(album_id)
    .bind(asset_ids)
    .fetch_all(pool)
    .await
}

/// Set `updatedAt` and keep the current thumbnail, filling it from the first new asset.
pub async fn note_album_assets_added(
    pool: &PgPool,
    album_id: Uuid,
    first_new: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE album SET
            "updatedAt" = now(),
            "albumThumbnailAssetId" = COALESCE("albumThumbnailAssetId", $2)
        WHERE id = $1
        "#,
    )
    .bind(album_id)
    .bind(first_new)
    .execute(pool)
    .await?;
    Ok(())
}

/// Replace a thumbnail that no longer belongs to the album.
pub async fn refresh_album_thumbnail(pool: &PgPool, album_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE album SET "albumThumbnailAssetId" = (
            SELECT aa."assetId"
            FROM album_asset aa
            JOIN asset a ON a.id = aa."assetId"
            WHERE aa."albumId" = album.id
            ORDER BY a."fileCreatedAt" DESC
            LIMIT 1
        )
        WHERE id = $1
          AND "albumThumbnailAssetId" IS NOT NULL
          AND NOT EXISTS (
            SELECT 1 FROM album_asset aa
            WHERE aa."albumId" = album.id AND aa."assetId" = album."albumThumbnailAssetId"
          )
        "#,
    )
    .bind(album_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_album_assets(
    pool: &PgPool,
    album_id: Uuid,
    asset_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    let result =
        sqlx::query(r#"DELETE FROM album_asset WHERE "albumId" = $1 AND "assetId" = ANY($2)"#)
            .bind(album_id)
            .bind(asset_ids)
            .execute(pool)
            .await?;
    Ok(result.rows_affected())
}

pub async fn album_asset_ids(pool: &PgPool, album_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT "assetId" FROM album_asset WHERE "albumId" = $1"#)
        .bind(album_id)
        .fetch_all(pool)
        .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AlbumUserRow {
    pub album_id: Uuid,
    pub user_id: Uuid,
    pub role: String,
}

pub async fn album_users(pool: &PgPool, album_id: Uuid) -> Result<Vec<AlbumUserRow>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT "albumId" AS album_id, "userId" AS user_id, role::text AS role FROM album_user WHERE "albumId" = $1"#,
    )
    .bind(album_id)
    .fetch_all(pool)
    .await
}

pub async fn add_album_user(
    pool: &PgPool,
    album_id: Uuid,
    user_id: Uuid,
    role: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO album_user ("albumId", "userId", role) VALUES ($1, $2, $3::album_user_role_enum)
        ON CONFLICT ("albumId", "userId") DO UPDATE SET role = EXCLUDED.role
        "#,
    )
    .bind(album_id)
    .bind(user_id)
    .bind(role)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_album_user(
    pool: &PgPool,
    album_id: Uuid,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM album_user WHERE "albumId" = $1 AND "userId" = $2 AND role <> 'owner'::album_user_role_enum"#)
        .bind(album_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn album_statistics(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<(i64, i64, i64), sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT
            count(*) FILTER (WHERE role = 'owner'::album_user_role_enum)::bigint,
            count(*) FILTER (WHERE shared)::bigint,
            count(*) FILTER (WHERE role = 'owner'::album_user_role_enum AND NOT shared)::bigint
        FROM (
            SELECT me.role,
                (
                    EXISTS (
                        SELECT 1 FROM album_user au
                        WHERE au."albumId" = a.id AND au.role <> 'owner'::album_user_role_enum
                    )
                    OR EXISTS (SELECT 1 FROM shared_link sl WHERE sl."albumId" = a.id)
                ) AS shared
            FROM album a
            JOIN album_user me ON me."albumId" = a.id AND me."userId" = $1
            WHERE a."deletedAt" IS NULL
        ) albums
        "#,
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PersonRow {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    pub birth_date: Option<String>,
    pub thumbnail_path: String,
    pub is_hidden: bool,
    pub is_favorite: bool,
    pub color: Option<String>,
    pub face_asset_id: Option<Uuid>,
    pub updated_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub face_count: i64,
}

pub async fn list_people(
    pool: &PgPool,
    owner_id: Uuid,
    min_faces: i64,
) -> Result<Vec<PersonRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT p."personGroupId" AS id, p."ownerId" AS owner_id, p.name,
               to_char(p."birthDate", 'YYYY-MM-DD') AS birth_date,
               p."thumbnailPath" AS thumbnail_path, p."isHidden" AS is_hidden, p."isFavorite" AS is_favorite,
               p.color, p."faceAssetId" AS face_asset_id, p."updatedAt" AS updated_at, p."createdAt" AS created_at,
               (SELECT count(*)::bigint FROM asset_face f WHERE f."personGroupId" = p."personGroupId" AND f."deletedAt" IS NULL) AS face_count
        FROM person p
        WHERE p."ownerId" = $1
          AND (p."isHidden" = false)
          AND (p.name <> '' OR (SELECT count(*) FROM asset_face f WHERE f."personGroupId" = p."personGroupId" AND f."deletedAt" IS NULL) >= $2)
        ORDER BY p."isFavorite" DESC, p.name, p."updatedAt" DESC
        "#,
    )
    .bind(owner_id)
    .bind(min_faces)
    .fetch_all(pool)
    .await
}

pub async fn list_shared_people(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<PersonRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT p."personGroupId" AS id, p."ownerId" AS owner_id, p.name,
               to_char(p."birthDate", 'YYYY-MM-DD') AS birth_date,
               p."thumbnailPath" AS thumbnail_path, p."isHidden" AS is_hidden, p."isFavorite" AS is_favorite,
               p.color, p."faceAssetId" AS face_asset_id, p."updatedAt" AS updated_at, p."createdAt" AS created_at,
               (SELECT count(*)::bigint FROM asset_face f WHERE f."personGroupId" = p."personGroupId" AND f."deletedAt" IS NULL) AS face_count
        FROM person p
        JOIN person_user pu ON pu."personGroupId" = p."personGroupId"
        WHERE pu."sharedWithId" = $1 AND p."isHidden" = false
        ORDER BY p.name
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn person_by_id(
    pool: &PgPool,
    owner_id: Uuid,
    id: Uuid,
) -> Result<Option<PersonRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT p."personGroupId" AS id, p."ownerId" AS owner_id, p.name,
               to_char(p."birthDate", 'YYYY-MM-DD') AS birth_date,
               p."thumbnailPath" AS thumbnail_path, p."isHidden" AS is_hidden, p."isFavorite" AS is_favorite,
               p.color, p."faceAssetId" AS face_asset_id, p."updatedAt" AS updated_at, p."createdAt" AS created_at,
               (SELECT count(*)::bigint FROM asset_face f WHERE f."personGroupId" = p."personGroupId" AND f."deletedAt" IS NULL) AS face_count
        FROM person p
        WHERE p."ownerId" = $1 AND p."personGroupId" = $2
        "#,
    )
    .bind(owner_id)
    .bind(id)
    .fetch_optional(pool)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn update_person(
    pool: &PgPool,
    owner_id: Uuid,
    id: Uuid,
    name: Option<String>,
    birth_date: Option<Option<String>>,
    is_hidden: Option<bool>,
    is_favorite: Option<bool>,
    color: Option<Option<String>>,
    face_asset_id: Option<Option<Uuid>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE person SET
            name = COALESCE($3, name),
            "birthDate" = CASE WHEN $4 THEN $5::date ELSE "birthDate" END,
            "isHidden" = COALESCE($6, "isHidden"),
            "isFavorite" = COALESCE($7, "isFavorite"),
            color = CASE WHEN $8 THEN $9 ELSE color END,
            "faceAssetId" = CASE WHEN $10 THEN $11 ELSE "faceAssetId" END
        WHERE "ownerId" = $1 AND "personGroupId" = $2
        "#,
    )
    .bind(owner_id)
    .bind(id)
    .bind(name)
    .bind(birth_date.is_some())
    .bind(birth_date.flatten())
    .bind(is_hidden)
    .bind(is_favorite)
    .bind(color.is_some())
    .bind(color.flatten())
    .bind(face_asset_id.is_some())
    .bind(face_asset_id.flatten())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn merge_people(
    pool: &PgPool,
    owner_id: Uuid,
    target: Uuid,
    sources: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE asset_face SET "personGroupId" = $2
        WHERE "ownerId" = $1 AND "personGroupId" = ANY($3)
        "#,
    )
    .bind(owner_id)
    .bind(target)
    .bind(sources)
    .execute(pool)
    .await?;
    sqlx::query(r#"DELETE FROM person WHERE "ownerId" = $1 AND "personGroupId" = ANY($2)"#)
        .bind(owner_id)
        .bind(sources)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn create_person_group(pool: &PgPool, owner_id: Uuid) -> Result<Uuid, sqlx::Error> {
    let cluster: Uuid = sqlx::query_scalar(r#"SELECT "clusterGroupId" FROM "user" WHERE id = $1"#)
        .bind(owner_id)
        .fetch_one(pool)
        .await?;
    let group_id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO person_group ("clusterGroupId") VALUES ($1) RETURNING id"#,
    )
    .bind(cluster)
    .fetch_one(pool)
    .await?;
    sqlx::query(r#"INSERT INTO person ("ownerId", "personGroupId") VALUES ($1, $2)"#)
        .bind(owner_id)
        .bind(group_id)
        .execute(pool)
        .await?;
    Ok(group_id)
}

pub async fn nearest_person(
    pool: &PgPool,
    owner_id: Uuid,
    vector: &str,
) -> Result<Option<(Uuid, f64)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT f."personGroupId", (s.embedding <=> $2::vector) AS distance
        FROM face_search s
        JOIN asset_face f ON f.id = s."faceId"
        WHERE f."ownerId" = $1 AND f."deletedAt" IS NULL AND f."personGroupId" IS NOT NULL
        ORDER BY s.embedding <=> $2::vector
        LIMIT 1
        "#,
    )
    .bind(owner_id)
    .bind(vector)
    .fetch_optional(pool)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_face(
    pool: &PgPool,
    asset_id: Uuid,
    person_id: Option<Uuid>,
    width: i32,
    height: i32,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    embedding: &str,
) -> Result<Uuid, sqlx::Error> {
    let face_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO asset_face (
            "assetId", "personGroupId", "imageWidth", "imageHeight",
            "boundingBoxX1", "boundingBoxY1", "boundingBoxX2", "boundingBoxY2", "sourceType"
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, 'machine-learning'::sourcetype
        )
        RETURNING id
        "#,
    )
    .bind(asset_id)
    .bind(person_id)
    .bind(width)
    .bind(height)
    .bind(x1)
    .bind(y1)
    .bind(x2)
    .bind(y2)
    .fetch_one(pool)
    .await?;
    sqlx::query(r#"INSERT INTO face_search ("faceId", embedding) VALUES ($1, $2::vector)"#)
        .bind(face_id)
        .bind(embedding)
        .execute(pool)
        .await?;
    Ok(face_id)
}

pub async fn unassigned_faces(
    pool: &PgPool,
    asset_id: Uuid,
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT f.id, s.embedding::text
        FROM asset_face f
        JOIN face_search s ON s."faceId" = f.id
        WHERE f."assetId" = $1
          AND f."deletedAt" IS NULL
          AND f."personGroupId" IS NULL
        "#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await
}

pub async fn faces_within(
    pool: &PgPool,
    owner_id: Uuid,
    vector: &str,
    max_distance: f64,
    limit: i64,
    taken_at: DateTime<Utc>,
    exclude: Uuid,
) -> Result<Vec<(Uuid, Option<Uuid>, f64)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT f.id, f."personGroupId", (s.embedding <=> $2::vector) AS distance
        FROM face_search s
        JOIN asset_face f ON f.id = s."faceId"
        WHERE f."ownerId" = $1
          AND f."deletedAt" IS NULL
          AND f.id <> $6
          AND (s.embedding <=> $2::vector) <= $3
          AND (
            f."personGroupId" IS NULL
            OR NOT EXISTS (
                SELECT 1 FROM person p
                WHERE p."personGroupId" = f."personGroupId"
                  AND p."birthDate" IS NOT NULL
                  AND p."birthDate" > $5::date
            )
          )
        ORDER BY s.embedding <=> $2::vector
        LIMIT $4
        "#,
    )
    .bind(owner_id)
    .bind(vector)
    .bind(max_distance)
    .bind(limit)
    .bind(taken_at)
    .bind(exclude)
    .fetch_all(pool)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FaceJobRow {
    pub id: Uuid,
    pub source_type: String,
    pub person_group_id: Option<Uuid>,
    pub embedding: String,
    pub asset_id: Uuid,
    pub owner_id: Uuid,
    pub visibility: String,
    pub file_created_at: DateTime<Utc>,
    pub cluster_group_id: Uuid,
}

pub async fn face_for_recognition(
    pool: &PgPool,
    face_id: Uuid,
) -> Result<Option<FaceJobRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT f.id,
               f."sourceType"::text AS source_type,
               f."personGroupId" AS person_group_id,
               s.embedding::text AS embedding,
               a.id AS asset_id,
               a."ownerId" AS owner_id,
               a.visibility::text AS visibility,
               a."fileCreatedAt" AS file_created_at,
               u."clusterGroupId" AS cluster_group_id
        FROM asset_face f
        JOIN face_search s ON s."faceId" = f.id
        JOIN asset a ON a.id = f."assetId"
        JOIN "user" u ON u.id = a."ownerId"
        WHERE f.id = $1 AND f."deletedAt" IS NULL
        "#,
    )
    .bind(face_id)
    .fetch_optional(pool)
    .await
}

pub async fn search_faces(
    pool: &PgPool,
    cluster_group_id: Uuid,
    vector: &str,
    max_distance: f64,
    limit: i64,
    taken_at: DateTime<Utc>,
    has_person: bool,
) -> Result<Vec<(Uuid, Option<Uuid>, f64)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "personGroupId", distance FROM (
            SELECT f.id,
                   f."personGroupId",
                   (s.embedding <=> $2::vector) AS distance
            FROM asset_face f
            JOIN asset a ON a.id = f."assetId"
            JOIN "user" u ON u.id = a."ownerId"
            JOIN face_search s ON s."faceId" = f.id
            WHERE u."clusterGroupId" = $1
              AND a."deletedAt" IS NULL
              AND f."deletedAt" IS NULL
              AND ($6::bool = false OR f."personGroupId" IS NOT NULL)
              AND NOT EXISTS (
                  SELECT 1 FROM person p
                  WHERE p."personGroupId" = f."personGroupId"
                    AND p."birthDate" IS NOT NULL
                    AND p."birthDate" > $5::date
              )
            ORDER BY s.embedding <=> $2::vector
            LIMIT $4
        ) matches
        WHERE distance <= $3
        "#,
    )
    .bind(cluster_group_id)
    .bind(vector)
    .bind(max_distance)
    .bind(limit)
    .bind(taken_at)
    .bind(has_person)
    .fetch_all(pool)
    .await
}

pub async fn set_person_face(
    pool: &PgPool,
    owner_id: Uuid,
    person_group_id: Uuid,
    face_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE person SET "faceAssetId" = $3
        WHERE "ownerId" = $1 AND "personGroupId" = $2 AND "faceAssetId" IS NULL
        "#,
    )
    .bind(owner_id)
    .bind(person_group_id)
    .bind(face_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn other_people(
    pool: &PgPool,
    viewer: Uuid,
    person_group_id: Uuid,
) -> Result<Vec<(Uuid, String, Option<String>, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT pu."sharedById", other.name, to_char(other."birthDate", 'YYYY-MM-DD'), pu.role::text
        FROM person other
        JOIN person_user pu
          ON pu."personGroupId" = other."personGroupId"
         AND pu."sharedById" = other."ownerId"
         AND pu."sharedWithId" = $1
        WHERE other."personGroupId" = $2
        "#,
    )
    .bind(viewer)
    .bind(person_group_id)
    .fetch_all(pool)
    .await
}

pub async fn assign_faces(
    pool: &PgPool,
    person_id: Uuid,
    face_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE asset_face SET "personGroupId" = $1 WHERE id = ANY($2) AND "personGroupId" IS NULL"#,
    )
    .bind(person_id)
    .bind(face_ids)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FaceRow {
    pub id: Uuid,
    pub asset_id: Uuid,
    pub person_id: Option<Uuid>,
    pub image_width: i32,
    pub image_height: i32,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub source_type: String,
}

pub async fn faces_for_asset(pool: &PgPool, asset_id: Uuid) -> Result<Vec<FaceRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "assetId" AS asset_id, "personGroupId" AS person_id,
               "imageWidth" AS image_width, "imageHeight" AS image_height,
               "boundingBoxX1" AS x1, "boundingBoxY1" AS y1, "boundingBoxX2" AS x2, "boundingBoxY2" AS y2,
               "sourceType"::text AS source_type
        FROM asset_face WHERE "assetId" = $1 AND "deletedAt" IS NULL
        "#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await
}

pub async fn people_for_assets(
    pool: &PgPool,
    asset_ids: &[Uuid],
) -> Result<Vec<(Uuid, PersonRow)>, sqlx::Error> {
    if asset_ids.is_empty() {
        return Ok(Vec::new());
    }
    let people: Vec<PersonRow> = sqlx::query_as(
        r#"
        SELECT DISTINCT p."personGroupId" AS id, p."ownerId" AS owner_id, p.name,
               to_char(p."birthDate", 'YYYY-MM-DD') AS birth_date,
               p."thumbnailPath" AS thumbnail_path, p."isHidden" AS is_hidden, p."isFavorite" AS is_favorite,
               p.color, p."faceAssetId" AS face_asset_id, p."updatedAt" AS updated_at, p."createdAt" AS created_at,
               0::bigint AS face_count
        FROM asset_face f
        JOIN person p ON p."personGroupId" = f."personGroupId" AND p."ownerId" = f."ownerId"
        WHERE f."assetId" = ANY($1) AND f."deletedAt" IS NULL
        "#,
    )
    .bind(asset_ids)
    .fetch_all(pool)
    .await?;
    let links: Vec<(Uuid, Uuid)> = sqlx::query_as(
        r#"SELECT "assetId", "personGroupId" FROM asset_face WHERE "assetId" = ANY($1) AND "deletedAt" IS NULL AND "personGroupId" IS NOT NULL"#,
    )
    .bind(asset_ids)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for (asset_id, person_id) in links {
        if let Some(person) = people.iter().find(|person| person.id == person_id) {
            out.push((asset_id, person.clone()));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PartnerRow {
    pub shared_by_id: Uuid,
    pub shared_with_id: Uuid,
    pub in_timeline: bool,
}

pub async fn list_partners(
    pool: &PgPool,
    user_id: Uuid,
    direction: &str,
) -> Result<Vec<PartnerRow>, sqlx::Error> {
    let sql = if direction == "shared-with" {
        r#"SELECT "sharedById" AS shared_by_id, "sharedWithId" AS shared_with_id, "inTimeline" AS in_timeline FROM partner WHERE "sharedWithId" = $1"#
    } else {
        r#"SELECT "sharedById" AS shared_by_id, "sharedWithId" AS shared_with_id, "inTimeline" AS in_timeline FROM partner WHERE "sharedById" = $1"#
    };
    sqlx::query_as(sql).bind(user_id).fetch_all(pool).await
}

pub async fn create_partner(
    pool: &PgPool,
    shared_by: Uuid,
    shared_with: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO partner ("sharedById", "sharedWithId") VALUES ($1, $2) ON CONFLICT DO NOTHING"#,
    )
    .bind(shared_by)
    .bind(shared_with)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_partner(
    pool: &PgPool,
    shared_by: Uuid,
    shared_with: Uuid,
    in_timeline: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE partner SET "inTimeline" = $3 WHERE "sharedById" = $1 AND "sharedWithId" = $2"#,
    )
    .bind(shared_by)
    .bind(shared_with)
    .bind(in_timeline)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_partner(
    pool: &PgPool,
    shared_by: Uuid,
    shared_with: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM partner WHERE "sharedById" = $1 AND "sharedWithId" = $2"#)
        .bind(shared_by)
        .bind(shared_with)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SharedLinkRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub key: Vec<u8>,
    pub link_type: String,
    pub album_id: Option<Uuid>,
    pub allow_upload: bool,
    pub allow_download: bool,
    pub show_exif: bool,
    pub password: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub description: Option<String>,
    pub slug: Option<String>,
    pub created_at: DateTime<Utc>,
}

const LINK_COLS: &str = r#"
    id, "userId" AS user_id, key, type AS link_type, "albumId" AS album_id,
    "allowUpload" AS allow_upload, "allowDownload" AS allow_download, "showExif" AS show_exif,
    password, "expiresAt" AS expires_at, description, slug, "createdAt" AS created_at
"#;

#[allow(clippy::too_many_arguments)]
pub async fn create_shared_link(
    pool: &PgPool,
    user_id: Uuid,
    key: &[u8],
    link_type: &str,
    album_id: Option<Uuid>,
    allow_upload: bool,
    allow_download: bool,
    show_exif: bool,
    description: Option<String>,
    password_hash: Option<String>,
    expires_at: Option<DateTime<Utc>>,
    slug: Option<String>,
) -> Result<SharedLinkRow, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO shared_link (
            "userId", key, type, "albumId", "allowUpload", "allowDownload", "showExif",
            description, password, "expiresAt", slug
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(key)
    .bind(link_type)
    .bind(album_id)
    .bind(allow_upload)
    .bind(allow_download)
    .bind(show_exif)
    .bind(description)
    .bind(password_hash)
    .bind(expires_at)
    .bind(slug)
    .fetch_one(pool)
    .await?;
    shared_link_by_id(pool, id)
        .await
        .map(|row| row.expect("link just inserted"))
}

pub async fn shared_link_by_id(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<SharedLinkRow>, sqlx::Error> {
    let sql = format!("SELECT {LINK_COLS} FROM shared_link WHERE id = $1");
    sqlx::query_as(&sql).bind(id).fetch_optional(pool).await
}

pub async fn shared_link_by_key(
    pool: &PgPool,
    key: &[u8],
) -> Result<Option<SharedLinkRow>, sqlx::Error> {
    let sql = format!(
        r#"SELECT {LINK_COLS} FROM shared_link WHERE key = $1 AND ("expiresAt" IS NULL OR "expiresAt" > now())"#
    );
    sqlx::query_as(&sql).bind(key).fetch_optional(pool).await
}

pub async fn shared_link_by_slug(
    pool: &PgPool,
    slug: &str,
) -> Result<Option<SharedLinkRow>, sqlx::Error> {
    let sql = format!(
        r#"SELECT {LINK_COLS} FROM shared_link WHERE slug = $1 AND ("expiresAt" IS NULL OR "expiresAt" > now())"#
    );
    sqlx::query_as(&sql).bind(slug).fetch_optional(pool).await
}

pub async fn list_shared_links(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<SharedLinkRow>, sqlx::Error> {
    let sql = format!(
        r#"SELECT {LINK_COLS} FROM shared_link WHERE "userId" = $1 ORDER BY "createdAt" DESC"#
    );
    sqlx::query_as(&sql).bind(user_id).fetch_all(pool).await
}

pub async fn delete_shared_link(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM shared_link WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn add_shared_link_assets(
    pool: &PgPool,
    link_id: Uuid,
    asset_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO shared_link_asset ("sharedLinkId", "assetId")
        SELECT $1, unnest($2::uuid[])
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(link_id)
    .bind(asset_ids)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn shared_link_asset_ids(pool: &PgPool, link_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT "assetId" FROM shared_link_asset WHERE "sharedLinkId" = $1"#)
        .bind(link_id)
        .fetch_all(pool)
        .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MemoryRow {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub memory_type: String,
    pub data: Value,
    pub is_saved: bool,
    pub memory_at: DateTime<Utc>,
    pub seen_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

pub async fn list_memories(pool: &PgPool, owner_id: Uuid) -> Result<Vec<MemoryRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "ownerId" AS owner_id, type AS memory_type, data, "isSaved" AS is_saved,
               "memoryAt" AS memory_at, "seenAt" AS seen_at, "createdAt" AS created_at
        FROM memory
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL
          AND ("showAt" IS NULL OR "showAt" <= now())
          AND ("hideAt" IS NULL OR "hideAt" > now())
        ORDER BY "memoryAt" DESC
        "#,
    )
    .bind(owner_id)
    .fetch_all(pool)
    .await
}

pub async fn memory_assets(pool: &PgPool, memory_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT "assetId" FROM memory_asset WHERE "memoriesId" = $1"#)
        .bind(memory_id)
        .fetch_all(pool)
        .await
}

pub async fn update_memory(
    pool: &PgPool,
    id: Uuid,
    owner_id: Uuid,
    is_saved: Option<bool>,
    seen: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE memory SET
            "isSaved" = COALESCE($3, "isSaved"),
            "seenAt" = CASE WHEN $4 THEN now() ELSE "seenAt" END
        WHERE id = $1 AND "ownerId" = $2
        "#,
    )
    .bind(id)
    .bind(owner_id)
    .bind(is_saved)
    .bind(seen)
    .execute(pool)
    .await?;
    Ok(())
}

/// The v3.4.2 memory job. One `memories-state` cursor covers every user, and
/// the cursor advances even when a single user fails so the next run does not
/// insert the same day twice.
pub async fn generate_memories(pool: &PgPool) -> Result<(), sqlx::Error> {
    let users = crate::list_users(pool).await?;
    let mut state = crate::system_metadata(pool, "memories-state")
        .await?
        .unwrap_or_else(|| serde_json::json!({}));
    let today = Utc::now().date_naive();
    let start = today - Duration::days(3);
    let last = state["lastOnThisDayDate"].as_str().and_then(|value| {
        let day = value.get(..10).unwrap_or(value);
        NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
    });
    for offset in 0..=6 {
        let target = start + Duration::days(offset);
        if last.is_some_and(|day| day >= target) {
            continue;
        }
        for user in &users {
            if let Err(error) = create_on_this_day(pool, user.id, target).await {
                tracing::error!(%error, user = %user.id, "on this day memory failed");
            }
            if let Err(error) = create_birthday_memories(pool, user.id, target).await {
                tracing::error!(%error, user = %user.id, "birthday memory failed");
            }
        }
        state["lastOnThisDayDate"] = serde_json::json!(format!("{target}T00:00:00.000Z"));
        crate::set_system_metadata(pool, "memories-state", state.clone()).await?;
    }
    cleanup_memories(pool).await
}

pub async fn ensure_on_this_day(pool: &PgPool, owner_id: Uuid) -> Result<(), sqlx::Error> {
    let today = Utc::now().date_naive();
    let start = today - Duration::days(3);
    for offset in 0..=6 {
        let target = start + Duration::days(offset);
        create_on_this_day(pool, owner_id, target).await?;
        create_birthday_memories(pool, owner_id, target).await?;
    }
    cleanup_memories(pool).await
}

async fn create_on_this_day(
    pool: &PgPool,
    owner_id: Uuid,
    target: NaiveDate,
) -> Result<(), sqlx::Error> {
    let years: Vec<i32> = sqlx::query_scalar(
        r#"
        SELECT DISTINCT EXTRACT(YEAR FROM "localDateTime" AT TIME ZONE 'UTC')::int
        FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND visibility = 'timeline'::asset_visibility_enum
          AND EXTRACT(MONTH FROM "localDateTime" AT TIME ZONE 'UTC') = $2
          AND EXTRACT(DAY FROM "localDateTime" AT TIME ZONE 'UTC') = $3
          AND EXTRACT(YEAR FROM "localDateTime" AT TIME ZONE 'UTC') < $4
        "#,
    )
    .bind(owner_id)
    .bind(target.month() as i32)
    .bind(target.day() as i32)
    .bind(target.year())
    .fetch_all(pool)
    .await?;
    for year in years {
        let assets =
            assets_on_day(pool, owner_id, target.month(), target.day(), year, None).await?;
        if assets.is_empty() {
            continue;
        }
        let show = day_start(target);
        let already: bool = sqlx::query_scalar(
            r#"
            SELECT EXISTS(
                SELECT 1 FROM memory
                WHERE "ownerId" = $1 AND type = 'on_this_day' AND "deletedAt" IS NULL
                  AND "showAt"::date = $2 AND (data->>'year')::int = $3
            )
            "#,
        )
        .bind(owner_id)
        .bind(target)
        .bind(year)
        .fetch_one(pool)
        .await?;
        if already {
            continue;
        }
        let memory_at = day_start(
            NaiveDate::from_ymd_opt(year, target.month(), target.day()).unwrap_or(target),
        );
        insert_memory(
            pool,
            owner_id,
            "on_this_day",
            &serde_json::json!({ "year": year }),
            memory_at,
            show,
            day_end(target),
            &assets,
        )
        .await?;
    }
    Ok(())
}

async fn create_birthday_memories(
    pool: &PgPool,
    owner_id: Uuid,
    target: NaiveDate,
) -> Result<(), sqlx::Error> {
    let people: Vec<(Uuid, String, i32)> = sqlx::query_as(
        r#"
        SELECT "personGroupId", name, EXTRACT(YEAR FROM "birthDate")::int
        FROM person
        WHERE "ownerId" = $1 AND "birthDate" IS NOT NULL
          AND EXTRACT(MONTH FROM "birthDate") = $2
          AND EXTRACT(DAY FROM "birthDate") = $3
        "#,
    )
    .bind(owner_id)
    .bind(target.month() as i32)
    .bind(target.day() as i32)
    .fetch_all(pool)
    .await?;
    for (person_id, name, birth_year) in people {
        let mut years: Vec<i32> = sqlx::query_scalar(
            r#"
            SELECT DISTINCT EXTRACT(YEAR FROM a."localDateTime" AT TIME ZONE 'UTC')::int
            FROM asset a
            JOIN asset_face f ON f."assetId" = a.id AND f."personGroupId" = $2 AND f."deletedAt" IS NULL
            WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL
              AND a.visibility = 'timeline'::asset_visibility_enum
              AND EXTRACT(MONTH FROM a."localDateTime" AT TIME ZONE 'UTC') = $3
              AND EXTRACT(DAY FROM a."localDateTime" AT TIME ZONE 'UTC') = $4
              AND EXTRACT(YEAR FROM a."localDateTime" AT TIME ZONE 'UTC') < $5
            "#,
        )
        .bind(owner_id)
        .bind(person_id)
        .bind(target.month() as i32)
        .bind(target.day() as i32)
        .bind(target.year())
        .fetch_all(pool)
        .await?;
        if years.is_empty() {
            continue;
        }
        if years.len() > 25 {
            use rand::seq::SliceRandom;
            years.shuffle(&mut rand::thread_rng());
            years.truncate(25);
        }
        years.sort_unstable_by(|left, right| right.cmp(left));
        let per_year = (25 / years.len()).clamp(1, 5) as i64;
        let mut assets = Vec::new();
        for year in &years {
            assets.extend(
                assets_on_day_for_person(
                    pool,
                    owner_id,
                    person_id,
                    target.month(),
                    target.day(),
                    *year,
                    per_year,
                )
                .await?,
            );
        }
        if assets.is_empty() {
            continue;
        }
        let show_day = target - Duration::days(3);
        let already: bool = sqlx::query_scalar(
            r#"
            SELECT EXISTS(
                SELECT 1 FROM memory
                WHERE "ownerId" = $1 AND type = 'birthday' AND "deletedAt" IS NULL
                  AND "showAt"::date = $2 AND data->>'personId' = $3
            )
            "#,
        )
        .bind(owner_id)
        .bind(show_day)
        .bind(person_id.to_string())
        .fetch_one(pool)
        .await?;
        if already {
            continue;
        }
        insert_memory(
            pool,
            owner_id,
            "birthday",
            &serde_json::json!({
                "personId": person_id,
                "personName": name,
                "year": birth_year,
            }),
            day_start(target),
            day_start(show_day),
            day_end(target),
            &assets,
        )
        .await?;
    }
    Ok(())
}

async fn assets_on_day(
    pool: &PgPool,
    owner_id: Uuid,
    month: u32,
    day: u32,
    year: i32,
    limit: Option<i64>,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT id FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND visibility = 'timeline'::asset_visibility_enum
          AND EXTRACT(MONTH FROM "localDateTime" AT TIME ZONE 'UTC') = $2
          AND EXTRACT(DAY FROM "localDateTime" AT TIME ZONE 'UTC') = $3
          AND EXTRACT(YEAR FROM "localDateTime" AT TIME ZONE 'UTC') = $4
        ORDER BY "localDateTime" DESC
        LIMIT $5
        "#,
    )
    .bind(owner_id)
    .bind(month as i32)
    .bind(day as i32)
    .bind(year)
    .bind(limit.unwrap_or(10_000))
    .fetch_all(pool)
    .await
}

async fn assets_on_day_for_person(
    pool: &PgPool,
    owner_id: Uuid,
    person_id: Uuid,
    month: u32,
    day: u32,
    year: i32,
    limit: i64,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT a.id FROM asset a
        JOIN asset_face f ON f."assetId" = a.id AND f."personGroupId" = $2 AND f."deletedAt" IS NULL
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL
          AND a.visibility = 'timeline'::asset_visibility_enum
          AND EXTRACT(MONTH FROM a."localDateTime" AT TIME ZONE 'UTC') = $3
          AND EXTRACT(DAY FROM a."localDateTime" AT TIME ZONE 'UTC') = $4
          AND EXTRACT(YEAR FROM a."localDateTime" AT TIME ZONE 'UTC') = $5
        ORDER BY a."localDateTime" DESC
        LIMIT $6
        "#,
    )
    .bind(owner_id)
    .bind(person_id)
    .bind(month as i32)
    .bind(day as i32)
    .bind(year)
    .bind(limit)
    .fetch_all(pool)
    .await
}

#[allow(clippy::too_many_arguments)]
async fn insert_memory(
    pool: &PgPool,
    owner_id: Uuid,
    kind: &str,
    data: &Value,
    memory_at: DateTime<Utc>,
    show_at: DateTime<Utc>,
    hide_at: DateTime<Utc>,
    assets: &[Uuid],
) -> Result<(), sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO memory ("ownerId", type, data, "memoryAt", "showAt", "hideAt")
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(owner_id)
    .bind(kind)
    .bind(data)
    .bind(memory_at)
    .bind(show_at)
    .bind(hide_at)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        r#"INSERT INTO memory_asset ("memoriesId", "assetId") SELECT $1, unnest($2::uuid[]) ON CONFLICT DO NOTHING"#,
    )
    .bind(id)
    .bind(assets)
    .execute(pool)
    .await?;
    Ok(())
}

fn day_start(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(0, 0, 0).expect("midnight").and_utc()
}

fn day_end(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(23, 59, 59).expect("end of day").and_utc()
}

pub async fn cleanup_memories(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE memory SET "deletedAt" = now()
        WHERE "deletedAt" IS NULL AND "isSaved" = false AND "hideAt" < now()
        "#,
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_library_asset_offline(
    pool: &PgPool,
    library_id: Uuid,
    path: &str,
    offline: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE asset SET "isOffline" = $3
        WHERE "libraryId" = $1 AND "originalPath" = $2 AND "deletedAt" IS NULL
        "#,
    )
    .bind(library_id)
    .bind(path)
    .bind(offline)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MapMarker {
    pub id: Uuid,
    pub latitude: f64,
    pub longitude: f64,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
}

pub async fn map_markers(pool: &PgPool, owner_id: Uuid) -> Result<Vec<MapMarker>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT a.id, e.latitude, e.longitude, e.city, e.state, e.country
        FROM asset a
        JOIN asset_exif e ON e."assetId" = a.id
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL AND e.latitude IS NOT NULL AND e.longitude IS NOT NULL
        LIMIT 10000
        "#,
    )
    .bind(owner_id)
    .fetch_all(pool)
    .await
}

pub async fn reverse_geocode(
    pool: &PgPool,
    latitude: f64,
    longitude: f64,
) -> Result<Option<(Option<String>, Option<String>, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT name, "admin1Name", "countryCode"
        FROM geodata_places
        WHERE earth_box(ll_to_earth_public($1, $2), 25000) @> ll_to_earth_public(latitude, longitude)
        ORDER BY earth_distance(ll_to_earth_public($1, $2), ll_to_earth_public(latitude, longitude))
        LIMIT 1
        "#,
    )
    .bind(latitude)
    .bind(longitude)
    .fetch_optional(pool)
    .await
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LibraryRow {
    pub id: Uuid,
    pub name: String,
    pub owner_id: Uuid,
    pub import_paths: Vec<String>,
    pub exclusion_patterns: Vec<String>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub async fn list_libraries(pool: &PgPool) -> Result<Vec<LibraryRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, name, "ownerId" AS owner_id, "importPaths" AS import_paths,
               "exclusionPatterns" AS exclusion_patterns, "refreshedAt" AS refreshed_at,
               "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM library ORDER BY "createdAt"
        "#,
    )
    .fetch_all(pool)
    .await
}

pub async fn library_by_id(pool: &PgPool, id: Uuid) -> Result<Option<LibraryRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, name, "ownerId" AS owner_id, "importPaths" AS import_paths,
               "exclusionPatterns" AS exclusion_patterns, "refreshedAt" AS refreshed_at,
               "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM library WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub async fn create_library(
    pool: &PgPool,
    owner_id: Uuid,
    name: &str,
    import_paths: &[String],
    exclusion_patterns: &[String],
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO library (name, "ownerId", "importPaths", "exclusionPatterns")
        VALUES ($1, $2, $3, $4) RETURNING id
        "#,
    )
    .bind(name)
    .bind(owner_id)
    .bind(import_paths)
    .bind(exclusion_patterns)
    .fetch_one(pool)
    .await
}

pub async fn update_library(
    pool: &PgPool,
    id: Uuid,
    name: Option<String>,
    import_paths: Option<Vec<String>>,
    exclusion_patterns: Option<Vec<String>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE library SET
            name = COALESCE($2, name),
            "importPaths" = COALESCE($3, "importPaths"),
            "exclusionPatterns" = COALESCE($4, "exclusionPatterns")
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(import_paths)
    .bind(exclusion_patterns)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_library(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM library WHERE id = $1"#)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn touch_library(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE library SET "refreshedAt" = now() WHERE id = $1"#)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TagRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub value: String,
    pub color: Option<String>,
    pub parent_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub async fn list_tags(pool: &PgPool, user_id: Uuid) -> Result<Vec<TagRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, value, color, "parentId" AS parent_id,
               "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM tag WHERE "userId" = $1 ORDER BY value
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn upsert_tag(
    pool: &PgPool,
    user_id: Uuid,
    value: &str,
    parent_id: Option<Uuid>,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO tag ("userId", value, "parentId") VALUES ($1, $2, $3)
        ON CONFLICT ("userId", value) DO UPDATE SET "parentId" = COALESCE(EXCLUDED."parentId", tag."parentId")
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(value)
    .bind(parent_id)
    .fetch_one(pool)
    .await
}

pub async fn tag_assets(
    pool: &PgPool,
    tag_id: Uuid,
    asset_ids: &[Uuid],
) -> Result<i64, sqlx::Error> {
    let result = sqlx::query(
        r#"INSERT INTO tag_asset ("tagId", "assetId") SELECT $1, unnest($2::uuid[]) ON CONFLICT DO NOTHING"#,
    )
    .bind(tag_id)
    .bind(asset_ids)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() as i64)
}

pub async fn tags_for_assets(
    pool: &PgPool,
    asset_ids: &[Uuid],
) -> Result<Vec<(Uuid, TagRow)>, sqlx::Error> {
    if asset_ids.is_empty() {
        return Ok(Vec::new());
    }
    let tags: Vec<TagRow> = sqlx::query_as(
        r#"
        SELECT DISTINCT t.id, t."userId" AS user_id, t.value, t.color, t."parentId" AS parent_id,
               t."createdAt" AS created_at, t."updatedAt" AS updated_at
        FROM tag t
        JOIN tag_asset ta ON ta."tagId" = t.id
        WHERE ta."assetId" = ANY($1)
        "#,
    )
    .bind(asset_ids)
    .fetch_all(pool)
    .await?;
    let links: Vec<(Uuid, Uuid)> =
        sqlx::query_as(r#"SELECT "assetId", "tagId" FROM tag_asset WHERE "assetId" = ANY($1)"#)
            .bind(asset_ids)
            .fetch_all(pool)
            .await?;
    let mut out = Vec::new();
    for (asset_id, tag_id) in links {
        if let Some(tag) = tags.iter().find(|tag| tag.id == tag_id) {
            out.push((asset_id, tag.clone()));
        }
    }
    Ok(out)
}

pub async fn create_stack(
    pool: &PgPool,
    owner_id: Uuid,
    primary: Uuid,
    asset_ids: &[Uuid],
) -> Result<Uuid, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO stack ("primaryAssetId", "ownerId") VALUES ($1, $2) RETURNING id"#,
    )
    .bind(primary)
    .bind(owner_id)
    .fetch_one(pool)
    .await?;
    sqlx::query(r#"UPDATE asset SET "stackId" = $1 WHERE id = ANY($2) AND "ownerId" = $3"#)
        .bind(id)
        .bind(asset_ids)
        .bind(owner_id)
        .execute(pool)
        .await?;
    Ok(id)
}

pub async fn delete_stack(pool: &PgPool, id: Uuid, owner_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE asset SET "stackId" = NULL WHERE "stackId" = $1 AND "ownerId" = $2"#)
        .bind(id)
        .bind(owner_id)
        .execute(pool)
        .await?;
    sqlx::query(r#"DELETE FROM stack WHERE id = $1 AND "ownerId" = $2"#)
        .bind(id)
        .bind(owner_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn checkpoints(
    pool: &PgPool,
    session_id: Uuid,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as(r#"SELECT type, ack FROM session_sync_checkpoint WHERE "sessionId" = $1"#)
        .bind(session_id)
        .fetch_all(pool)
        .await
}

pub async fn upsert_checkpoint(
    pool: &PgPool,
    session_id: Uuid,
    kind: &str,
    ack: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO session_sync_checkpoint ("sessionId", type, ack) VALUES ($1, $2, $3)
        ON CONFLICT ("sessionId", type) DO UPDATE SET ack = EXCLUDED.ack
        "#,
    )
    .bind(session_id)
    .bind(kind)
    .bind(ack)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_checkpoints(pool: &PgPool, session_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM session_sync_checkpoint WHERE "sessionId" = $1"#)
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SyncAsset {
    pub id: Uuid,
    pub update_id: Uuid,
    pub owner_id: Uuid,
    pub original_file_name: String,
    pub thumbhash: Option<Vec<u8>>,
    pub checksum: Vec<u8>,
    pub file_created_at: DateTime<Utc>,
    pub file_modified_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub local_date_time: DateTime<Utc>,
    pub duration: Option<i32>,
    pub asset_type: String,
    pub deleted_at: Option<DateTime<Utc>>,
    pub is_favorite: bool,
    pub visibility: String,
    pub live_photo_video_id: Option<Uuid>,
    pub stack_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub is_edited: bool,
}

pub async fn sync_assets(
    pool: &PgPool,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> Result<Vec<SyncAsset>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "updateId" AS update_id, "ownerId" AS owner_id, "originalFileName" AS original_file_name,
               thumbhash, checksum, "fileCreatedAt" AS file_created_at, "fileModifiedAt" AS file_modified_at,
               "createdAt" AS created_at, "localDateTime" AS local_date_time, duration, type AS asset_type,
               "deletedAt" AS deleted_at, "isFavorite" AS is_favorite, visibility::text AS visibility,
               "livePhotoVideoId" AS live_photo_video_id, "stackId" AS stack_id, "libraryId" AS library_id,
               width, height, "isEdited" AS is_edited
        FROM asset
        WHERE "ownerId" = $1 AND "updateId" > $2 AND "updateId" <= $3
        ORDER BY "updateId"
        "#,
    )
    .bind(owner_id)
    .bind(after)
    .bind(until)
    .fetch_all(pool)
    .await
}

pub async fn sync_deletes(
    pool: &PgPool,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> Result<Vec<(Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "assetId" FROM asset_audit
        WHERE "ownerId" = $1 AND id > $2 AND id <= $3
        ORDER BY id
        "#,
    )
    .bind(owner_id)
    .bind(after)
    .bind(until)
    .fetch_all(pool)
    .await
}

pub async fn sync_json(
    pool: &PgPool,
    sql: &str,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> Result<Vec<(Uuid, Value)>, sqlx::Error> {
    sqlx::query_as(sql)
        .bind(owner_id)
        .bind(after)
        .bind(until)
        .fetch_all(pool)
        .await
}

pub fn sync_assets_cursor<'e>(
    pool: impl sqlx::Executor<'e, Database = sqlx::Postgres> + 'e,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> impl futures_util::Stream<Item = Result<SyncAsset, sqlx::Error>> + Send + 'e {
    sqlx::query_as(
        r#"
        SELECT id, "updateId" AS update_id, "ownerId" AS owner_id, "originalFileName" AS original_file_name,
               thumbhash, checksum, "fileCreatedAt" AS file_created_at, "fileModifiedAt" AS file_modified_at,
               "createdAt" AS created_at, "localDateTime" AS local_date_time, duration, type AS asset_type,
               "deletedAt" AS deleted_at, "isFavorite" AS is_favorite, visibility::text AS visibility,
               "livePhotoVideoId" AS live_photo_video_id, "stackId" AS stack_id, "libraryId" AS library_id,
               width, height, "isEdited" AS is_edited
        FROM asset
        WHERE "ownerId" = $1 AND "updateId" > $2 AND "updateId" <= $3
        ORDER BY "updateId"
        "#,
    )
    .bind(owner_id)
    .bind(after)
    .bind(until)
    .fetch(pool)
}

pub fn sync_deletes_cursor<'e>(
    pool: impl sqlx::Executor<'e, Database = sqlx::Postgres> + 'e,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> impl futures_util::Stream<Item = Result<(Uuid, Uuid), sqlx::Error>> + Send + 'e {
    sqlx::query_as(
        r#"
        SELECT id, "assetId" FROM asset_audit
        WHERE "ownerId" = $1 AND id > $2 AND id <= $3
        ORDER BY id
        "#,
    )
    .bind(owner_id)
    .bind(after)
    .bind(until)
    .fetch(pool)
}

pub fn sync_json_cursor<'e>(
    pool: impl sqlx::Executor<'e, Database = sqlx::Postgres> + 'e,
    sql: &'e str,
    owner_id: Uuid,
    after: Uuid,
    until: Uuid,
) -> impl futures_util::Stream<Item = Result<(Uuid, Value), sqlx::Error>> + Send + 'e {
    sqlx::query_as(sql)
        .bind(owner_id)
        .bind(after)
        .bind(until)
        .fetch(pool)
}
