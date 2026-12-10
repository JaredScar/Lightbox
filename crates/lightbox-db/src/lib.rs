//! Queries against an existing Immich v3.4.2 database.
//!
//! Runtime SQL (not `sqlx::query!`) so the crate builds without a live database.
//! Enum values are cast in SQL. CamelCase identifiers are quoted.

mod assets;
mod auth;
mod checks;
mod crypto;
mod extra;
mod social;

pub use assets::*;
pub use auth::*;
pub use checks::*;
pub use crypto::*;
pub use extra::*;
pub use social::*;
pub use sqlx::PgPool;

use chrono::{DateTime, SecondsFormat, Utc};

pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                sqlx::query("SET TIME ZONE 'UTC'")
                    .execute(&mut *conn)
                    .await?;
                Ok(())
            })
        })
        .connect(database_url)
        .await
}

pub fn iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn is_unique_violation(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| code == "23505")
}
