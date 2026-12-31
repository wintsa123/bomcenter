use crate::config::Config;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: PgPool,
    /// 出站 HTTP 客户端（物料图片抓取等）；设置了总超时与 UA。
    pub http: reqwest::Client,
    pub models: reqwest::Client,
    pub model_slots: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    pub fn new(cfg: Config, db: PgPool) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(8))
            .user_agent("Mozilla/5.0 (compatible; bomcenter/0.3; +https://jlcpcb.com)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mut models = reqwest::Client::builder()
            .user_agent("BOMCenter/0.4.7 (PCB model viewer)")
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(6))
            .redirect(reqwest::redirect::Policy::none());
        if let Ok(url) = std::env::var("BOM_MODEL_PROXY") {
            if !url.is_empty() {
                models = models.proxy(reqwest::Proxy::https(url).expect("BOM_MODEL_PROXY 地址无效"));
            }
        }
        Self {
            models: models.build().expect("无法初始化模型下载客户端"),
            model_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            cfg: Arc::new(cfg),
            db,
            http,
        }
    }
}
