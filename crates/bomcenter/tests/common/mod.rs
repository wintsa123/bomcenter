use sqlx::{postgres::PgPoolOptions, PgPool};

/// 只在专用测试库中创建隔离 schema，测试结束后可直接销毁测试容器。
pub async fn test_pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("需要 TEST_DATABASE_URL");
    let schema = format!("test_{}", uuid::Uuid::new_v4().simple());
    let admin = PgPool::connect(&url).await.unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(&admin).await.unwrap();
    admin.close().await;
    let pool = PgPoolOptions::new().max_connections(4)
        .after_connect(move |conn, _| {
            let sql = format!("SET search_path TO {schema}");
            Box::pin(async move { sqlx::query(&sql).execute(conn).await?; Ok(()) })
        }).connect(&url).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}
