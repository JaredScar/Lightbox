use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

const USER_COLS: &str = r#"
    id, email, password, name,
    "profileImagePath" AS profile_image_path,
    "isAdmin" AS is_admin,
    "shouldChangePassword" AS should_change_password,
    "avatarColor" AS avatar_color,
    "profileChangedAt" AS profile_changed_at,
    "createdAt" AS created_at,
    "updatedAt" AS updated_at,
    "deletedAt" AS deleted_at,
    "oauthId" AS oauth_id,
    "storageLabel" AS storage_label,
    "quotaSizeInBytes" AS quota_size_in_bytes,
    "quotaUsageInBytes" AS quota_usage_in_bytes,
    status,
    "clusterGroupId" AS cluster_group_id,
    "pinCode" AS pin_code
"#;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserRecord {
    pub id: Uuid,
    pub email: String,
    pub password: Option<String>,
    pub name: String,
    pub profile_image_path: String,
    pub is_admin: bool,
    pub should_change_password: bool,
    pub avatar_color: Option<String>,
    pub profile_changed_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub oauth_id: Option<String>,
    pub storage_label: Option<String>,
    pub quota_size_in_bytes: Option<i64>,
    pub quota_usage_in_bytes: i64,
    pub status: String,
    pub cluster_group_id: Uuid,
    pub pin_code: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub expires_at: Option<DateTime<Utc>>,
    pub device_type: String,
    pub device_os: String,
    pub app_version: Option<String>,
    pub is_pending_sync_reset: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub pin_expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ApiKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub permissions: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub async fn admin_exists(pool: &PgPool) -> Result<bool, sqlx::Error> {
    let exists: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "user" WHERE "isAdmin" = true AND "deletedAt" IS NULL)"#,
    )
    .fetch_one(pool)
    .await?;
    Ok(exists)
}

pub async fn user_count(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT count(*)::bigint FROM "user" WHERE "deletedAt" IS NULL"#)
        .fetch_one(pool)
        .await
}

pub async fn user_by_email(pool: &PgPool, email: &str) -> Result<Option<UserRecord>, sqlx::Error> {
    let sql = format!(
        r#"SELECT {USER_COLS} FROM "user" WHERE lower(email) = lower($1) AND "deletedAt" IS NULL"#
    );
    sqlx::query_as(&sql).bind(email).fetch_optional(pool).await
}

pub async fn user_by_id(pool: &PgPool, id: Uuid) -> Result<Option<UserRecord>, sqlx::Error> {
    let sql = format!(r#"SELECT {USER_COLS} FROM "user" WHERE id = $1"#);
    sqlx::query_as(&sql).bind(id).fetch_optional(pool).await
}

pub async fn user_by_oauth(
    pool: &PgPool,
    oauth_id: &str,
) -> Result<Option<UserRecord>, sqlx::Error> {
    let sql =
        format!(r#"SELECT {USER_COLS} FROM "user" WHERE "oauthId" = $1 AND "deletedAt" IS NULL"#);
    sqlx::query_as(&sql)
        .bind(oauth_id)
        .fetch_optional(pool)
        .await
}

pub async fn first_admin(pool: &PgPool) -> Result<Option<UserRecord>, sqlx::Error> {
    let sql = format!(
        r#"SELECT {USER_COLS} FROM "user" WHERE "isAdmin" = true AND "deletedAt" IS NULL ORDER BY "createdAt" LIMIT 1"#
    );
    sqlx::query_as(&sql).fetch_optional(pool).await
}

pub async fn list_users(pool: &PgPool) -> Result<Vec<UserRecord>, sqlx::Error> {
    let sql =
        format!(r#"SELECT {USER_COLS} FROM "user" WHERE "deletedAt" IS NULL ORDER BY "createdAt""#);
    sqlx::query_as(&sql).fetch_all(pool).await
}

pub struct NewUser {
    pub email: String,
    pub password_hash: Option<String>,
    pub name: String,
    pub is_admin: bool,
    pub should_change_password: bool,
    pub oauth_id: Option<String>,
    pub storage_label: Option<String>,
    pub quota_size_in_bytes: Option<i64>,
}

pub async fn create_user(pool: &PgPool, user: NewUser) -> Result<UserRecord, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"
        WITH group_row AS (
            INSERT INTO cluster_group (name) VALUES ($1) RETURNING id
        )
        INSERT INTO "user" (
            email, password, name, "isAdmin", "shouldChangePassword", "clusterGroupId", "oauthId", "storageLabel", "quotaSizeInBytes"
        )
        SELECT $2, $3, $4, $5, $6, id, $7, $8, $9 FROM group_row
        RETURNING id
        "#,
    )
    .bind(&user.name)
    .bind(&user.email)
    .bind(&user.password_hash)
    .bind(&user.name)
    .bind(user.is_admin)
    .bind(user.should_change_password)
    .bind(&user.oauth_id)
    .bind(&user.storage_label)
    .bind(user.quota_size_in_bytes)
    .fetch_one(pool)
    .await?;
    user_by_id(pool, id)
        .await
        .map(|row| row.expect("user just inserted"))
}

#[allow(clippy::too_many_arguments)]
pub async fn update_user_profile(
    pool: &PgPool,
    id: Uuid,
    name: Option<String>,
    email: Option<String>,
    avatar_color: Option<String>,
    storage_label: Option<Option<String>>,
    quota: Option<Option<i64>>,
    is_admin: Option<bool>,
    should_change_password: Option<bool>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE "user" SET
            name = COALESCE($2, name),
            email = COALESCE($3, email),
            "avatarColor" = COALESCE($4, "avatarColor"),
            "storageLabel" = CASE WHEN $5 THEN $6 ELSE "storageLabel" END,
            "quotaSizeInBytes" = CASE WHEN $7 THEN $8 ELSE "quotaSizeInBytes" END,
            "isAdmin" = COALESCE($9, "isAdmin"),
            "shouldChangePassword" = COALESCE($10, "shouldChangePassword")
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(name)
    .bind(email)
    .bind(avatar_color)
    .bind(storage_label.is_some())
    .bind(storage_label.flatten())
    .bind(quota.is_some())
    .bind(quota.flatten())
    .bind(is_admin)
    .bind(should_change_password)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_password(pool: &PgPool, id: Uuid, hash: &str) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE "user" SET password = $2, "shouldChangePassword" = false WHERE id = $1"#)
        .bind(id)
        .bind(hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_pin(pool: &PgPool, id: Uuid, pin_hash: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE "user" SET "pinCode" = $2 WHERE id = $1"#)
        .bind(id)
        .bind(pin_hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_profile_image(pool: &PgPool, id: Uuid, path: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE "user" SET "profileImagePath" = $2, "profileChangedAt" = now() WHERE id = $1"#,
    )
    .bind(id)
    .bind(path)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_user(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE "user" SET "deletedAt" = now(), status = 'deleted' WHERE id = $1"#)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn add_quota_usage(pool: &PgPool, id: Uuid, delta: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"UPDATE "user" SET "quotaUsageInBytes" = GREATEST(0, "quotaUsageInBytes" + $2) WHERE id = $1"#,
    )
    .bind(id)
    .bind(delta)
    .execute(pool)
    .await?;
    Ok(())
}

pub struct NewSession {
    pub user_id: Uuid,
    pub token_hash: Vec<u8>,
    pub device_type: String,
    pub device_os: String,
    pub app_version: Option<String>,
}

pub async fn create_session(pool: &PgPool, session: NewSession) -> Result<SessionRow, sqlx::Error> {
    let expires = Utc::now() + Duration::days(90);
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO session ("userId", token, "deviceType", "deviceOS", "appVersion", "expiresAt")
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(session.user_id)
    .bind(session.token_hash)
    .bind(session.device_type)
    .bind(session.device_os)
    .bind(session.app_version)
    .bind(expires)
    .fetch_one(pool)
    .await?;
    session_by_id(pool, id)
        .await
        .map(|row| row.expect("session just inserted"))
}

pub async fn session_by_token(
    pool: &PgPool,
    token_hash: &[u8],
) -> Result<Option<SessionRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, "expiresAt" AS expires_at,
               "deviceType" AS device_type, "deviceOS" AS device_os, "appVersion" AS app_version,
               "isPendingSyncReset" AS is_pending_sync_reset,
               "createdAt" AS created_at, "updatedAt" AS updated_at, "pinExpiresAt" AS pin_expires_at
        FROM session
        WHERE token = $1 AND ("expiresAt" IS NULL OR "expiresAt" > now())
        "#,
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await
}

pub async fn session_by_id(pool: &PgPool, id: Uuid) -> Result<Option<SessionRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, "expiresAt" AS expires_at,
               "deviceType" AS device_type, "deviceOS" AS device_os, "appVersion" AS app_version,
               "isPendingSyncReset" AS is_pending_sync_reset,
               "createdAt" AS created_at, "updatedAt" AS updated_at, "pinExpiresAt" AS pin_expires_at
        FROM session WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub async fn list_sessions(pool: &PgPool, user_id: Uuid) -> Result<Vec<SessionRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, "expiresAt" AS expires_at,
               "deviceType" AS device_type, "deviceOS" AS device_os, "appVersion" AS app_version,
               "isPendingSyncReset" AS is_pending_sync_reset,
               "createdAt" AS created_at, "updatedAt" AS updated_at, "pinExpiresAt" AS pin_expires_at
        FROM session WHERE "userId" = $1 ORDER BY "updatedAt" DESC
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn delete_session(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM session WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn set_session_oauth(
    pool: &PgPool,
    session_id: Uuid,
    oauth_sid: Option<&str>,
    bearer: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE session SET "oauthSid" = $2, "oauthBearerToken" = $3 WHERE id = $1"#)
        .bind(session_id)
        .bind(oauth_sid)
        .bind(bearer)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn invalidate_oauth_sessions(
    pool: &PgPool,
    oauth_sid: Option<&str>,
    oauth_id: Option<&str>,
) -> Result<Vec<(Uuid, Uuid)>, sqlx::Error> {
    let rows = match (oauth_sid, oauth_id) {
        (Some(sid), Some(oauth_id)) => {
            sqlx::query_as(
                r#"
                DELETE FROM session s
                USING "user" u
                WHERE s."userId" = u.id AND s."oauthSid" = $1 AND u."oauthId" = $2
                RETURNING s.id, s."userId"
                "#,
            )
            .bind(sid)
            .bind(oauth_id)
            .fetch_all(pool)
            .await?
        }
        (None, Some(oauth_id)) => {
            sqlx::query_as(
                r#"
                DELETE FROM session s
                USING "user" u
                WHERE s."userId" = u.id AND u."oauthId" = $1
                RETURNING s.id, s."userId"
                "#,
            )
            .bind(oauth_id)
            .fetch_all(pool)
            .await?
        }
        (Some(sid), None) => {
            sqlx::query_as(r#"DELETE FROM session WHERE "oauthSid" = $1 RETURNING id, "userId""#)
                .bind(sid)
                .fetch_all(pool)
                .await?
        }
        (None, None) => Vec::new(),
    };
    Ok(rows)
}

pub async fn delete_session_by_token(pool: &PgPool, token_hash: &[u8]) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM session WHERE token = $1"#)
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_pin_expires(
    pool: &PgPool,
    id: Uuid,
    expires: Option<DateTime<Utc>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE session SET "pinExpiresAt" = $2 WHERE id = $1"#)
        .bind(id)
        .bind(expires)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_sync_reset(pool: &PgPool, id: Uuid, pending: bool) -> Result<(), sqlx::Error> {
    sqlx::query(r#"UPDATE session SET "isPendingSyncReset" = $2 WHERE id = $1"#)
        .bind(id)
        .bind(pending)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn create_api_key(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    key_hash: &[u8],
    permissions: &[String],
) -> Result<ApiKeyRow, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO api_key (name, key, "userId", permissions)
        VALUES ($1, $2, $3, $4)
        RETURNING id
        "#,
    )
    .bind(name)
    .bind(key_hash)
    .bind(user_id)
    .bind(permissions)
    .fetch_one(pool)
    .await?;
    api_key_by_id(pool, id)
        .await
        .map(|row| row.expect("api key just inserted"))
}

pub async fn api_key_by_token(
    pool: &PgPool,
    key_hash: &[u8],
) -> Result<Option<ApiKeyRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, name, permissions, "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM api_key WHERE key = $1
        "#,
    )
    .bind(key_hash)
    .fetch_optional(pool)
    .await
}

pub async fn api_key_by_id(pool: &PgPool, id: Uuid) -> Result<Option<ApiKeyRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, name, permissions, "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM api_key WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

pub async fn list_api_keys(pool: &PgPool, user_id: Uuid) -> Result<Vec<ApiKeyRow>, sqlx::Error> {
    sqlx::query_as(
        r#"
        SELECT id, "userId" AS user_id, name, permissions, "createdAt" AS created_at, "updatedAt" AS updated_at
        FROM api_key WHERE "userId" = $1 ORDER BY "createdAt"
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn update_api_key(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    name: Option<String>,
    permissions: Option<Vec<String>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        UPDATE api_key SET
            name = COALESCE($3, name),
            permissions = COALESCE($4, permissions)
        WHERE id = $1 AND "userId" = $2
        "#,
    )
    .bind(id)
    .bind(user_id)
    .bind(name)
    .bind(permissions)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_api_key(pool: &PgPool, id: Uuid, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM api_key WHERE id = $1 AND "userId" = $2"#)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn metadata_value(
    pool: &PgPool,
    user_id: Uuid,
    key: &str,
) -> Result<Option<serde_json::Value>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT value FROM user_metadata WHERE "userId" = $1 AND key = $2"#)
        .bind(user_id)
        .bind(key)
        .fetch_optional(pool)
        .await
}

pub async fn set_metadata(
    pool: &PgPool,
    user_id: Uuid,
    key: &str,
    value: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO user_metadata ("userId", key, value)
        VALUES ($1, $2, $3)
        ON CONFLICT ("userId", key) DO UPDATE SET value = EXCLUDED.value
        "#,
    )
    .bind(user_id)
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn system_metadata(
    pool: &PgPool,
    key: &str,
) -> Result<Option<serde_json::Value>, sqlx::Error> {
    sqlx::query_scalar(r#"SELECT value FROM system_metadata WHERE key = $1"#)
        .bind(key)
        .fetch_optional(pool)
        .await
}

pub async fn delete_system_metadata(pool: &PgPool, key: &str) -> Result<(), sqlx::Error> {
    sqlx::query(r#"DELETE FROM system_metadata WHERE key = $1"#)
        .bind(key)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_system_metadata(
    pool: &PgPool,
    key: &str,
    value: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO system_metadata (key, value) VALUES ($1, $2)
        ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value
        "#,
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}
