use crate::config::Config;
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: SqlitePool,
    /// 出站 HTTP 客户端（物料图片抓取等）；设置了总超时与 UA。
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(cfg: Config, db: SqlitePool) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(8))
            .user_agent("Mozilla/5.0 (compatible; bomcenter/0.3; +https://jlcpcb.com)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            cfg: Arc::new(cfg),
            db,
            http,
        }
    }
}
