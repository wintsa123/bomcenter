//! PostgreSQL 连接池与迁移。
use crate::error::AppError;
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Duration;

pub async fn init_pool() -> Result<PgPool, AppError> {
    let url = std::env::var("DATABASE_URL")
        .map_err(|e| AppError::internal("请配置 PostgreSQL DATABASE_URL", e))?;
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(15))
        .connect(&url)
        .await
        .map_err(|e| AppError::internal("connect postgres", e))?;
    for extension in ["vector", "pg_trgm"] {
        sqlx::query(&format!("CREATE EXTENSION IF NOT EXISTS {extension}"))
            .execute(&pool).await?;
    }
    sqlx::migrate!("./migrations").run(&pool).await
        .map_err(|e| AppError::internal("run migrations", e))?;
    Ok(pool)
}
