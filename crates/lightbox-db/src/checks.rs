//! Startup checks. Lightbox never migrates an Immich database.

use sqlx::PgPool;

pub const PINNED_VERSION: &str = "3.4.2";
pub const PINNED_MIGRATION: &str = "1792568637987-AddAssetOwnerIdUpdateIdIndex";

const REQUIRED_EXTENSIONS: &[&str] = &["uuid-ossp", "unaccent", "cube", "earthdistance", "pg_trgm"];

pub async fn assert_ready(pool: &PgPool) -> Result<(), String> {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
        .map_err(|error| format!("database unreachable: {error}"))?;

    let latest: Option<String> =
        sqlx::query_scalar("SELECT name FROM kysely_migrations ORDER BY name DESC LIMIT 1")
            .fetch_optional(pool)
            .await
            .map_err(|error| format!("cannot read kysely_migrations: {error}"))?;

    match latest.as_deref() {
        Some(PINNED_MIGRATION) => {}
        Some(name) => {
            return Err(format!(
                "database migration is {name}, Lightbox is pinned to Immich {PINNED_VERSION} ({PINNED_MIGRATION}). Refusing to start."
            ));
        }
        None => {
            return Err(
                "kysely_migrations is empty. Start official immich-server v3.4.2 once before switching to Lightbox."
                    .into(),
            );
        }
    }

    let installed: Vec<String> = sqlx::query_scalar("SELECT extname FROM pg_extension")
        .fetch_all(pool)
        .await
        .map_err(|error| format!("cannot list extensions: {error}"))?;
    for extension in REQUIRED_EXTENSIONS {
        if !installed.iter().any(|name| name == extension) {
            return Err(format!(
                "required Postgres extension {extension} is not installed"
            ));
        }
    }
    if !installed
        .iter()
        .any(|name| name == "vchord" || name == "vector")
    {
        return Err("neither the vchord nor the vector extension is installed".into());
    }
    Ok(())
}

pub async fn vector_extension(pool: &PgPool) -> Result<String, sqlx::Error> {
    let installed: Vec<String> = sqlx::query_scalar("SELECT extname FROM pg_extension")
        .fetch_all(pool)
        .await?;
    if installed.iter().any(|name| name == "vchord") {
        Ok("vchord".into())
    } else {
        Ok("vector".into())
    }
}
