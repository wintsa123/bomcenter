use sqlx::{postgres::PgPoolOptions, PgPool};

/// 只在专用测试库中创建隔离 schema，测试结束后可直接销毁测试容器。
pub async fn test_pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("需要 TEST_DATABASE_URL");
    static TRGM: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    TRGM.get_or_init(|| async {
        let pool = PgPool::connect(&url).await.unwrap();
        sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public").execute(&pool).await.unwrap();
        pool.close().await;
    }).await;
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

pub async fn authenticated(state: bomcenter::state::AppState) -> axum::Router {
    use axum::{extract::Request, http::header, middleware::{from_fn, Next}};
    let key = uuid::Uuid::new_v4().to_string();
    let hash = ring::digest::digest(&ring::digest::SHA256, key.as_bytes());
    sqlx::query("INSERT INTO admin_sessions VALUES($1,now()+interval '1 hour')")
        .bind(hash.as_ref()).execute(&state.db).await.unwrap();
    let cookie = header::HeaderValue::from_str(&format!("bom_session={key}")).unwrap();
    bomcenter::build_app(state).layer(from_fn(move |mut req:Request, next:Next| {
        req.headers_mut().insert(header::COOKIE, cookie.clone());
        next.run(req)
    }))
}
