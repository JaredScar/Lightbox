//! Queries for the rest of the Immich v3.4.2 surface: activities, notifications,
//! folders, duplicates, faces, memories, workflows, passkeys, and reports.

#![allow(clippy::type_complexity, clippy::too_many_arguments)]

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::iso;

#[derive(Debug, Clone)]
pub struct OcrWrite {
    pub text: String,
    pub box_score: f32,
    pub text_score: f32,
    pub points: [f32; 8],
}

pub async fn replace_ocr(
    pool: &PgPool,
    asset_id: Uuid,
    boxes: &[OcrWrite],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(r#"DELETE FROM asset_ocr WHERE "assetId" = $1"#)
        .bind(asset_id)
        .execute(&mut *tx)
        .await?;
    for item in boxes {
        sqlx::query(
            r#"
            INSERT INTO asset_ocr (
                "assetId", x1, y1, x2, y2, x3, y3, x4, y4, "boxScore", "textScore", text
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            "#,
        )
        .bind(asset_id)
        .bind(item.points[0])
        .bind(item.points[1])
        .bind(item.points[2])
        .bind(item.points[3])
        .bind(item.points[4])
        .bind(item.points[5])
        .bind(item.points[6])
        .bind(item.points[7])
        .bind(item.box_score)
        .bind(item.text_score)
        .bind(&item.text)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn list_ocr(pool: &PgPool, asset_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(
        Uuid,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        String,
        bool,
    )> = sqlx::query_as(
        r#"
            SELECT id, x1, y1, x2, y2, x3, y3, x4, y4, "boxScore", "textScore", text, "isVisible"
            FROM asset_ocr WHERE "assetId" = $1 ORDER BY id
            "#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.0, "assetId": asset_id,
                "x1": row.1, "y1": row.2, "x2": row.3, "y2": row.4,
                "x3": row.5, "y3": row.6, "x4": row.7, "y4": row.8,
                "boxScore": row.9, "textScore": row.10, "text": row.11, "isVisible": row.12,
            })
        })
        .collect())
}

pub async fn assets_missing_files(
    pool: &PgPool,
    limit: i64,
) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT a.id, a."originalPath"
        FROM asset a
        WHERE a."deletedAt" IS NULL
          AND NOT EXISTS (
            SELECT 1 FROM integrity_report r
            WHERE r."assetId" = a.id AND r.type = 'missing_file' AND r.path = a."originalPath"
          )
        ORDER BY a."createdAt"
        LIMIT $1
        "#,
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn insert_integrity(
    pool: &PgPool,
    asset_id: Uuid,
    path: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO integrity_report (id, type, path, "assetId")
        VALUES ($1, 'missing_file', $2, $3)
        ON CONFLICT (type, path) DO NOTHING
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(path)
    .bind(asset_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_integrity(pool: &PgPool) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, String, String, DateTime<Utc>, Option<Uuid>)> = sqlx::query_as(
        r#"SELECT id, type, path, "createdAt", "assetId" FROM integrity_report ORDER BY "createdAt" DESC LIMIT 1000"#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, path, created, asset_id)| {
            json!({
                "id": id, "type": kind, "path": path, "createdAt": iso(created), "assetId": asset_id,
            })
        })
        .collect())
}

pub async fn delete_integrity(pool: &PgPool, id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM integrity_report WHERE id = $1"#)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn insert_notification(
    pool: &PgPool,
    user_id: Option<Uuid>,
    level: &str,
    kind: &str,
    title: &str,
    description: &str,
    data: Option<&Value>,
) -> Result<Value, sqlx::Error> {
    let row: (
        Uuid,
        DateTime<Utc>,
        String,
        String,
        String,
        Option<String>,
        Option<DateTime<Utc>>,
        Value,
    ) = sqlx::query_as(
        r#"
            INSERT INTO notification ("userId", level, type, title, description, data)
            VALUES ($1, $2, $3, $4, $5, $6)
            RETURNING id, "createdAt", level::text, type::text, title, description, "readAt", COALESCE(data, 'null'::jsonb)
            "#,
    )
    .bind(user_id)
    .bind(level)
    .bind(kind)
    .bind(title)
    .bind(description)
    .bind(data)
    .fetch_one(pool)
    .await?;
    Ok(notification_json(row))
}

pub async fn list_notifications(
    pool: &PgPool,
    user_id: Uuid,
    unread: Option<bool>,
) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(
        Uuid,
        DateTime<Utc>,
        String,
        String,
        String,
        Option<String>,
        Option<DateTime<Utc>>,
        Value,
    )> = sqlx::query_as(
        r#"
        SELECT id, "createdAt", level::text, type::text, title, description, "readAt", COALESCE(data, 'null'::jsonb)
        FROM notification
        WHERE "deletedAt" IS NULL AND ("userId" = $1 OR "userId" IS NULL)
          AND ($2::bool IS NULL OR ($2 = true AND "readAt" IS NULL) OR ($2 = false AND "readAt" IS NOT NULL))
        ORDER BY "createdAt" DESC
        LIMIT 200
        "#,
    )
    .bind(user_id)
    .bind(unread)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(notification_json).collect())
}

fn notification_json(
    row: (
        Uuid,
        DateTime<Utc>,
        String,
        String,
        String,
        Option<String>,
        Option<DateTime<Utc>>,
        Value,
    ),
) -> Value {
    json!({
        "id": row.0,
        "createdAt": iso(row.1),
        "level": row.2,
        "type": row.3,
        "title": row.4,
        "description": row.5,
        "readAt": row.6.map(iso),
        "data": row.7,
    })
}

pub async fn mark_notifications(
    pool: &PgPool,
    user_id: Uuid,
    ids: &[Uuid],
    read_at: Option<DateTime<Utc>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE notification SET "readAt" = $3
        WHERE "userId" = $1 AND id = ANY($2) AND "deletedAt" IS NULL
        "#,
    )
    .bind(user_id)
    .bind(ids)
    .bind(read_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_notifications(
    pool: &PgPool,
    user_id: Uuid,
    ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE notification SET "deletedAt" = now() WHERE "userId" = $1 AND id = ANY($2)"#,
    )
    .bind(user_id)
    .bind(ids)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_activities(pool: &PgPool, album_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(
        Uuid,
        DateTime<Utc>,
        Option<Uuid>,
        Option<String>,
        bool,
        Uuid,
        String,
        String,
    )> = sqlx::query_as(
        r#"
            SELECT a.id, a."createdAt", a."assetId", a.comment, a."isLiked",
                   u.id, u.name, u.email
            FROM activity a
            JOIN "user" u ON u.id = a."userId"
            WHERE a."albumId" = $1
            ORDER BY a."createdAt"
            "#,
    )
    .bind(album_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.0,
                "createdAt": iso(row.1),
                "assetId": row.2,
                "comment": row.3,
                "type": if row.4 { "like" } else { "comment" },
                "user": { "id": row.5, "name": row.6, "email": row.7 },
            })
        })
        .collect())
}

pub async fn activity_stats(pool: &PgPool, album_id: Uuid) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT
            count(*) FILTER (WHERE "isLiked" = false)::bigint,
            count(*) FILTER (WHERE "isLiked" = true)::bigint
        FROM activity WHERE "albumId" = $1
        "#,
    )
    .bind(album_id)
    .fetch_one(pool)
    .await
}

pub async fn create_activity(
    pool: &PgPool,
    album_id: Uuid,
    user_id: Uuid,
    asset_id: Option<Uuid>,
    comment: Option<String>,
    liked: bool,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO activity ("albumId", "userId", "assetId", comment, "isLiked")
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
    )
    .bind(album_id)
    .bind(user_id)
    .bind(asset_id)
    .bind(comment)
    .bind(liked)
    .fetch_one(pool)
    .await
}

pub async fn delete_activity(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM activity WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn folder_paths(pool: &PgPool, user_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
    let rows: Vec<Option<String>> = sqlx::query_scalar(
        r#"
        SELECT DISTINCT regexp_replace("originalPath", '[^/]*$', '')
        FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND visibility = 'timeline'::asset_visibility_enum
        ORDER BY 1
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .flatten()
        .map(|path| path.trim_end_matches(['/', '\\']).to_string())
        .filter(|path| !path.is_empty())
        .collect())
}

pub async fn folder_asset_ids(
    pool: &PgPool,
    user_id: Uuid,
    directory: &str,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let prefix = if directory.is_empty() {
        "/".to_string()
    } else {
        format!("/{}/", directory.trim_matches(['/', '\\']))
    };
    sqlx::query_scalar(
        r#"
        SELECT id FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND visibility = 'timeline'::asset_visibility_enum
          AND "originalPath" LIKE $2
          AND "originalPath" NOT LIKE $3
        ORDER BY "originalFileName"
        "#,
    )
    .bind(user_id)
    .bind(format!("{prefix}%"))
    .bind(format!("{prefix}%/%"))
    .fetch_all(pool)
    .await
}

pub async fn calendar_counts(
    pool: &PgPool,
    user_id: Uuid,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    uploaded: bool,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    let column = if uploaded {
        r#""createdAt""#
    } else {
        r#""localDateTime""#
    };
    let sql = format!(
        r#"
        SELECT to_char({column} AT TIME ZONE 'UTC', 'YYYY-MM-DD'), count(*)::bigint
        FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND {column} >= $2 AND {column} < $3
        GROUP BY 1
        ORDER BY 1
        "#
    );
    sqlx::query_as(&sql)
        .bind(user_id)
        .bind(from)
        .bind(to)
        .fetch_all(pool)
        .await
}

pub async fn distinct_places(
    pool: &PgPool,
    user_id: Uuid,
    column: &str,
) -> Result<Vec<String>, sqlx::Error> {
    let sql = format!(
        r#"
        SELECT DISTINCT e.{column}
        FROM asset_exif e
        JOIN asset a ON a.id = e."assetId"
        WHERE a."ownerId" = $1 AND a."deletedAt" IS NULL AND e.{column} IS NOT NULL AND e.{column} <> ''
        ORDER BY 1
        LIMIT 500
        "#
    );
    sqlx::query_scalar(&sql).bind(user_id).fetch_all(pool).await
}

pub async fn random_asset_ids(
    pool: &PgPool,
    user_id: Uuid,
    limit: i64,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        SELECT id FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND visibility = 'timeline'::asset_visibility_enum
        ORDER BY random()
        LIMIT $2
        "#,
    )
    .bind(user_id)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn duplicate_groups(pool: &PgPool, user_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        r#"
        SELECT "duplicateId", count(*)::bigint
        FROM asset
        WHERE "ownerId" = $1 AND "deletedAt" IS NULL AND "duplicateId" IS NOT NULL
        GROUP BY "duplicateId"
        ORDER BY count(*) DESC
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut groups = Vec::new();
    for (duplicate_id, count) in rows {
        let assets: Vec<Uuid> = sqlx::query_scalar(
            r#"SELECT id FROM asset WHERE "ownerId" = $1 AND "duplicateId" = $2 AND "deletedAt" IS NULL"#,
        )
        .bind(user_id)
        .bind(duplicate_id)
        .fetch_all(pool)
        .await?;
        groups.push(json!({ "duplicateId": duplicate_id, "assets": assets, "count": count }));
    }
    Ok(groups)
}

pub async fn clear_duplicate(
    pool: &PgPool,
    user_id: Uuid,
    duplicate_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE asset SET "duplicateId" = NULL WHERE "ownerId" = $1 AND "duplicateId" = $2"#,
    )
    .bind(user_id)
    .bind(duplicate_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_faces(pool: &PgPool, asset_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, Option<Uuid>, i32, i32, i32, i32, String)> = sqlx::query_as(
        r#"
        SELECT id, "personGroupId", "boundingBoxX1", "boundingBoxY1", "boundingBoxX2", "boundingBoxY2", "sourceType"::text
        FROM asset_face
        WHERE "assetId" = $1 AND "deletedAt" IS NULL
        "#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.0, "personId": row.1,
                "boundingBoxX1": row.2, "boundingBoxY1": row.3,
                "boundingBoxX2": row.4, "boundingBoxY2": row.5,
                "sourceType": row.6,
            })
        })
        .collect())
}

pub async fn delete_face(pool: &PgPool, id: Uuid, owner_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        r#"UPDATE asset_face SET "deletedAt" = now() WHERE id = $1 AND "ownerId" = $2 AND "deletedAt" IS NULL"#,
    )
    .bind(id)
    .bind(owner_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

pub async fn asset_metadata(pool: &PgPool, asset_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(String, Value)> =
        sqlx::query_as(r#"SELECT key, value FROM asset_metadata WHERE "assetId" = $1"#)
            .bind(asset_id)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(key, value)| json!({ "key": key, "value": value }))
        .collect())
}

pub async fn upsert_asset_metadata(
    pool: &PgPool,
    asset_id: Uuid,
    key: &str,
    value: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO asset_metadata ("assetId", key, value) VALUES ($1, $2, $3)
        ON CONFLICT ("assetId", key) DO UPDATE SET value = EXCLUDED.value
        "#,
    )
    .bind(asset_id)
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_asset_metadata(
    pool: &PgPool,
    asset_id: Uuid,
    key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM asset_metadata WHERE "assetId" = $1 AND key = $2"#)
        .bind(asset_id)
        .bind(key)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_edits(pool: &PgPool, asset_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, String, Value, i32)> = sqlx::query_as(
        r#"SELECT id, action, parameters, sequence FROM asset_edit WHERE "assetId" = $1 ORDER BY sequence"#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, action, parameters, sequence)| {
            json!({ "id": id, "action": action, "parameters": parameters, "sequence": sequence })
        })
        .collect())
}

pub async fn replace_edits(
    pool: &PgPool,
    asset_id: Uuid,
    edits: &[Value],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(r#"DELETE FROM asset_edit WHERE "assetId" = $1"#)
        .bind(asset_id)
        .execute(&mut *tx)
        .await?;
    for (index, edit) in edits.iter().enumerate() {
        let action = edit["action"].as_str().unwrap_or("crop");
        let parameters = edit.get("parameters").cloned().unwrap_or_else(|| json!({}));
        sqlx::query(
            r#"INSERT INTO asset_edit ("assetId", action, parameters, sequence) VALUES ($1, $2, $3, $4)"#,
        )
        .bind(asset_id)
        .bind(action)
        .bind(parameters)
        .bind(index as i32)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn list_workflows(pool: &PgPool, owner_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(
        Uuid,
        String,
        Option<String>,
        Option<String>,
        bool,
        DateTime<Utc>,
    )> = sqlx::query_as(
        r#"
            SELECT id, trigger, name, description, enabled, "createdAt"
            FROM workflow WHERE "ownerId" = $1 ORDER BY "createdAt"
            "#,
    )
    .bind(owner_id)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let steps = workflow_steps_json(pool, row.0).await?;
        out.push(json!({
            "id": row.0, "trigger": row.1, "name": row.2, "description": row.3,
            "enabled": row.4, "createdAt": iso(row.5), "steps": steps,
        }));
    }
    Ok(out)
}

pub async fn upsert_workflow(
    pool: &PgPool,
    owner_id: Uuid,
    id: Option<Uuid>,
    trigger: &str,
    name: Option<String>,
    description: Option<String>,
    enabled: bool,
) -> Result<Uuid, sqlx::Error> {
    if let Some(id) = id {
        sqlx::query(
            r#"
            UPDATE workflow SET trigger = $3, name = $4, description = $5, enabled = $6
            WHERE id = $1 AND "ownerId" = $2
            "#,
        )
        .bind(id)
        .bind(owner_id)
        .bind(trigger)
        .bind(name)
        .bind(description)
        .bind(enabled)
        .execute(pool)
        .await?;
        return Ok(id);
    }
    sqlx::query_scalar(
        r#"
        INSERT INTO workflow ("ownerId", trigger, name, description, enabled)
        VALUES ($1, $2, $3, $4, $5) RETURNING id
        "#,
    )
    .bind(owner_id)
    .bind(trigger)
    .bind(name)
    .bind(description)
    .bind(enabled)
    .fetch_one(pool)
    .await
}

pub async fn workflows_for_trigger(
    pool: &PgPool,
    owner_id: Uuid,
    trigger: &str,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"SELECT id FROM workflow WHERE "ownerId" = $1 AND trigger = $2 AND enabled = true"#,
    )
    .bind(owner_id)
    .bind(trigger)
    .fetch_all(pool)
    .await
}

pub async fn workflow_run_steps(
    pool: &PgPool,
    workflow_id: Uuid,
) -> Result<Vec<(Uuid, String, Value, bool, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT s.id, m.name, COALESCE(s.config, '{}'::jsonb), w.logging, w.trigger
        FROM workflow w
        JOIN workflow_step s ON s."workflowId" = w.id AND s.enabled
        JOIN plugin_method m ON m.id = s."pluginMethodId"
        JOIN plugin p ON p.id = m."pluginId" AND p.enabled
        WHERE w.id = $1 AND w.enabled
        ORDER BY s."order"
        "#,
    )
    .bind(workflow_id)
    .fetch_all(pool)
    .await
}

pub async fn set_workflow_step_config(
    pool: &PgPool,
    step_id: Uuid,
    config: &Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE workflow_step SET config = $2 WHERE id = $1"#)
        .bind(step_id)
        .bind(config)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn insert_workflow_log(
    pool: &PgPool,
    workflow_id: Uuid,
    result: &str,
    step_id: Option<Uuid>,
    asset_id: Option<Uuid>,
    run_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO workflow_log ("workflowId", result, "workflowStepId", "triggerDataId", "runId")
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(workflow_id)
    .bind(result)
    .bind(step_id)
    .bind(asset_id)
    .bind(run_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn ocr_lines(pool: &PgPool, asset_id: Uuid) -> Result<Vec<(String, f64)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT text, "textScore"::float8 FROM asset_ocr WHERE "assetId" = $1 ORDER BY "createdAt""#,
    )
    .bind(asset_id)
    .fetch_all(pool)
    .await
}

const CORE_METHODS: &[(&str, bool)] = &[
    ("assetAddTags", true),
    ("assetAddToAlbums", true),
    ("assetArchive", false),
    ("assetFavorite", false),
    ("assetFileFilter", false),
    ("assetLocationFilter", false),
    ("assetExifFilter", false),
    ("assetDateFilter", false),
    ("assetLock", false),
    ("assetMissingTimeZoneFilter", false),
    ("assetOcrFilter", false),
    ("assetTagFilter", false),
    ("assetTypeFilter", false),
    ("assetVisibility", false),
    ("webhook", true),
];

pub async fn ensure_core_plugin(pool: &PgPool) -> Result<(), sqlx::Error> {
    let existing: Option<Uuid> =
        sqlx::query_scalar(r#"SELECT id FROM plugin WHERE name = 'immich-plugin-core'"#)
            .fetch_optional(pool)
            .await?;
    let plugin_id = if let Some(id) = existing {
        id
    } else {
        sqlx::query_scalar(
            r#"
            INSERT INTO plugin (
                name, version, title, description, author, "wasmBytes", templates, sha256hash, enabled
            ) VALUES (
                'immich-plugin-core', '3.4.2', 'Immich',
                'Built-in workflow actions', 'immich', ''::bytea, '[]'::jsonb,
                decode(repeat('00', 32), 'hex'), true
            )
            RETURNING id
            "#,
        )
        .fetch_one(pool)
        .await?
    };
    for (name, host) in CORE_METHODS {
        let present: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM plugin_method WHERE "pluginId" = $1 AND name = $2)"#,
        )
        .bind(plugin_id)
        .bind(name)
        .fetch_one(pool)
        .await?;
        if present {
            continue;
        }
        sqlx::query(
            r#"
            INSERT INTO plugin_method (
                "pluginId", name, title, description, types, "hostFunctions"
            ) VALUES ($1, $2, $2, $2, ARRAY['AssetV1']::varchar[], $3)
            "#,
        )
        .bind(plugin_id)
        .bind(name)
        .bind(host)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn plugin_method_id(pool: &PgPool, method: &str) -> Result<Option<Uuid>, sqlx::Error> {
    let name = method.rsplit('#').next().unwrap_or(method);
    sqlx::query_scalar(
        r#"
        SELECT m.id FROM plugin_method m
        JOIN plugin p ON p.id = m."pluginId"
        WHERE m.name = $1 OR (p.name || '#' || m.name) = $2
        ORDER BY p.name = 'immich-plugin-core' DESC
        LIMIT 1
        "#,
    )
    .bind(name)
    .bind(method)
    .fetch_optional(pool)
    .await
}

pub async fn replace_workflow_steps(
    pool: &PgPool,
    workflow_id: Uuid,
    steps: &[Value],
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM workflow_step WHERE "workflowId" = $1"#)
        .bind(workflow_id)
        .execute(pool)
        .await?;
    for (index, step) in steps.iter().enumerate() {
        let method = step["method"].as_str().unwrap_or("");
        let Some(method_id) = plugin_method_id(pool, method).await? else {
            continue;
        };
        let config = step.get("config").cloned().unwrap_or_else(|| json!({}));
        let enabled = step["enabled"].as_bool().unwrap_or(true);
        sqlx::query(
            r#"
            INSERT INTO workflow_step ("workflowId", "pluginMethodId", config, "order", enabled)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(workflow_id)
        .bind(method_id)
        .bind(config)
        .bind(index as i32)
        .bind(enabled)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn workflow_steps_json(
    pool: &PgPool,
    workflow_id: Uuid,
) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(String, Value, bool)> = sqlx::query_as(
        r#"
        SELECT CASE WHEN p.name = '' THEN m.name ELSE p.name || '#' || m.name END,
               COALESCE(s.config, 'null'::jsonb), s.enabled
        FROM workflow_step s
        JOIN plugin_method m ON m.id = s."pluginMethodId"
        JOIN plugin p ON p.id = m."pluginId"
        WHERE s."workflowId" = $1
        ORDER BY s."order"
        "#,
    )
    .bind(workflow_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(method, config, enabled)| {
            json!({
                "method": method,
                "config": if config.is_null() { Value::Null } else { config },
                "enabled": enabled,
            })
        })
        .collect())
}

pub async fn delete_workflow(pool: &PgPool, id: Uuid, owner_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM workflow WHERE id = $1 AND "ownerId" = $2"#)
        .bind(id)
        .bind(owner_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn workflow_logs(pool: &PgPool, workflow_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, DateTime<Utc>, String, Uuid)> = sqlx::query_as(
        r#"SELECT id, "createdAt", result, "runId" FROM workflow_log WHERE "workflowId" = $1 ORDER BY "createdAt" DESC LIMIT 200"#,
    )
    .bind(workflow_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, created, result, run_id)| {
            json!({ "id": id, "createdAt": iso(created), "result": result, "runId": run_id })
        })
        .collect())
}

pub async fn list_plugins(pool: &PgPool) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(Uuid, String, String, String, String, String, bool)> = sqlx::query_as(
        r#"SELECT id, name, version, title, description, author, enabled FROM plugin ORDER BY name"#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.0, "name": row.1, "version": row.2, "title": row.3,
                "description": row.4, "author": row.5, "enabled": row.6,
            })
        })
        .collect())
}

pub async fn list_passkeys(pool: &PgPool, user_id: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let rows: Vec<(
        Uuid,
        Option<String>,
        DateTime<Utc>,
        DateTime<Utc>,
        Option<DateTime<Utc>>,
    )> = sqlx::query_as(
        r#"SELECT id, name, "createdAt", "updatedAt", "usedAt" FROM passkey WHERE "userId" = $1 ORDER BY "createdAt""#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.0,
                "name": row.1,
                "createdAt": iso(row.2),
                "updatedAt": iso(row.3),
                "usedAt": row.4.map(iso),
            })
        })
        .collect())
}

pub async fn passkey_by_credential(
    pool: &PgPool,
    credential_id: &str,
) -> Result<Option<(Uuid, Uuid, Vec<u8>, i64)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT id, "userId", "publicKey", counter FROM passkey WHERE "credentialId" = $1"#,
    )
    .bind(credential_id)
    .fetch_optional(pool)
    .await
}

pub async fn passkey_credential_ids(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT "credentialId" FROM passkey WHERE "userId" = $1"#)
        .bind(user_id)
        .fetch_all(pool)
        .await
}

pub async fn passkey_records(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<(Uuid, String, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as(r#"SELECT id, "credentialId", "publicKey" FROM passkey WHERE "userId" = $1"#)
        .bind(user_id)
        .fetch_all(pool)
        .await
}

pub async fn insert_passkey(
    pool: &PgPool,
    user_id: Uuid,
    name: Option<String>,
    credential_id: &str,
    public_key: &[u8],
    counter: i64,
    transports: &[String],
    backed_up: bool,
    device_type: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO passkey (
            name, "credentialId", "publicKey", counter, transports, "backedUp", "deviceType", "userId"
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id
        "#,
    )
    .bind(name)
    .bind(credential_id)
    .bind(public_key)
    .bind(counter)
    .bind(transports)
    .bind(backed_up)
    .bind(device_type)
    .bind(user_id)
    .fetch_one(pool)
    .await
}

pub async fn delete_passkey(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM passkey WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn rename_passkey(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    name: &str,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"UPDATE passkey SET name = $3 WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .bind(name)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn touch_passkey(pool: &PgPool, id: Uuid, counter: i64) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE passkey SET "usedAt" = now(), counter = $2 WHERE id = $1"#)
        .bind(id)
        .bind(counter)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn save_challenge(
    pool: &PgPool,
    kind: &str,
    challenge: &str,
    user_id: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO auth_challenge (type, challenge, "userId", "expiresAt")
        VALUES ($1, $2, $3, now() + interval '5 minutes')
        "#,
    )
    .bind(kind)
    .bind(challenge)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn take_challenge(
    pool: &PgPool,
    challenge: &str,
) -> Result<Option<(String, Option<Uuid>)>, sqlx::Error> {
    let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
        r#"
        DELETE FROM auth_challenge
        WHERE challenge = $1 AND "expiresAt" > now()
        RETURNING type, "userId"
        "#,
    )
    .bind(challenge)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn library_stats(pool: &PgPool, library_id: Uuid) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT count(*)::bigint, coalesce(sum(e."fileSizeInByte"), 0)::bigint
        FROM asset a
        LEFT JOIN asset_exif e ON e."assetId" = a.id
        WHERE a."libraryId" = $1 AND a."deletedAt" IS NULL
        "#,
    )
    .bind(library_id)
    .fetch_one(pool)
    .await
}

pub async fn memory_by_id(
    pool: &PgPool,
    id: Uuid,
    owner_id: Uuid,
) -> Result<Option<Value>, sqlx::Error> {
    let row: Option<(Uuid, String, Value, bool, DateTime<Utc>)> = sqlx::query_as(
        r#"
        SELECT id, type, data, "isSaved", "createdAt" FROM memory
        WHERE id = $1 AND "ownerId" = $2 AND "deletedAt" IS NULL
        "#,
    )
    .bind(id)
    .bind(owner_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(id, kind, data, saved, created)| {
        json!({ "id": id, "type": kind, "data": data, "isSaved": saved, "createdAt": iso(created) })
    }))
}

pub async fn delete_memory(pool: &PgPool, id: Uuid, owner_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        r#"UPDATE memory SET "deletedAt" = now() WHERE id = $1 AND "ownerId" = $2 AND "deletedAt" IS NULL"#,
    )
    .bind(id)
    .bind(owner_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

pub async fn create_memory(
    pool: &PgPool,
    owner_id: Uuid,
    kind: &str,
    data: Value,
    asset_ids: &[Uuid],
) -> Result<Uuid, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"INSERT INTO memory ("ownerId", type, data, "isSaved") VALUES ($1, $2, $3, true) RETURNING id"#,
    )
    .bind(owner_id)
    .bind(kind)
    .bind(data)
    .fetch_one(pool)
    .await?;
    for asset_id in asset_ids {
        sqlx::query(r#"INSERT INTO memory_asset ("memoriesId", "assetId") VALUES ($1, $2) ON CONFLICT DO NOTHING"#)
            .bind(id)
            .bind(asset_id)
            .execute(pool)
            .await?;
    }
    Ok(id)
}

pub async fn stack_assets(pool: &PgPool, stack_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        r#"SELECT id FROM asset WHERE "stackId" = $1 AND "deletedAt" IS NULL ORDER BY "fileCreatedAt""#,
    )
    .bind(stack_id)
    .fetch_all(pool)
    .await
}

pub async fn update_stack_primary(
    pool: &PgPool,
    stack_id: Uuid,
    owner_id: Uuid,
    primary: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE stack SET "primaryAssetId" = $3 WHERE id = $1 AND "ownerId" = $2"#)
        .bind(stack_id)
        .bind(owner_id)
        .bind(primary)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn unstack_asset(
    pool: &PgPool,
    stack_id: Uuid,
    asset_id: Uuid,
    owner_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE asset SET "stackId" = NULL WHERE id = $1 AND "stackId" = $2 AND "ownerId" = $3"#,
    )
    .bind(asset_id)
    .bind(stack_id)
    .bind(owner_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_stack_ids(pool: &PgPool, owner_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT id FROM stack WHERE "ownerId" = $1 ORDER BY "createdAt" DESC"#)
        .bind(owner_id)
        .fetch_all(pool)
        .await
}

pub async fn delete_tag(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM tag WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn remove_tag_assets(
    pool: &PgPool,
    tag_id: Uuid,
    asset_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM tag_asset WHERE "tagId" = $1 AND "assetId" = ANY($2)"#)
        .bind(tag_id)
        .bind(asset_ids)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn person_shares(
    pool: &PgPool,
    person_id: Uuid,
) -> Result<Vec<(Uuid, Uuid, String)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT "sharedById", "sharedWithId", role::text FROM person_user WHERE "personGroupId" = $1"#,
    )
    .bind(person_id)
    .fetch_all(pool)
    .await
}

pub async fn share_person(
    pool: &PgPool,
    person_id: Uuid,
    shared_by: Uuid,
    shared_with: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO person_user ("personGroupId", "sharedById", "sharedWithId", role)
        VALUES ($1, $2, $3, 'read'::person_user_role_enum)
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(person_id)
    .bind(shared_by)
    .bind(shared_with)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn unshare_person(
    pool: &PgPool,
    person_id: Uuid,
    shared_with: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM person_user WHERE "personGroupId" = $1 AND "sharedWithId" = $2"#)
        .bind(person_id)
        .bind(shared_with)
        .execute(pool)
        .await?;
    Ok(())
}
