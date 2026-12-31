//! 运行配置（全部来自环境变量，便于 Docker / 本地开发共用同一二进制）。

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    /// Unix Socket 路径；设置后只监听 Socket（可选的反向代理/网关场景）。
    pub socket: Option<String>,
    /// TCP 监听地址（Docker / 本地开发）。
    pub bind: String,
    pub data_dir: PathBuf,
    pub model_cache_dir: PathBuf,
    pub image_cache_dir: Option<PathBuf>,
    pub web_dir: PathBuf,
    /// 网关前缀，例如 `/app/bomcenter`；为空表示根路径。
    pub base_path: String,
    pub max_upload_bytes: usize,
    pub staging_ttl_secs: i64,
    pub version: String,
    /// 是否允许从 LCSC/JLCPCB 网络抓取物料图片（测试/离线环境可关闭）。
    pub image_fetch: bool,
}

pub fn normalize_base_path(raw: &str) -> String {
    let t = raw.trim().trim_end_matches('/');
    if t.is_empty() {
        String::new()
    } else if t.starts_with('/') {
        t.to_string()
    } else {
        format!("/{t}")
    }
}

impl Config {
    pub fn from_env() -> Self {
        let version = std::env::var("BOM_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string());
        let socket = std::env::var("BOM_SOCKET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bind = std::env::var("BOM_BIND").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
        let data_dir = std::env::var("BOM_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data"));
        let web_dir = std::env::var("BOM_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("web/dist"));
        let base_path = normalize_base_path(&std::env::var("BOM_BASE_PATH").unwrap_or_default());
        let max_upload_mb: usize = std::env::var("BOM_MAX_UPLOAD_MB")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v| *v > 0)
            .unwrap_or(32);
        let staging_ttl_secs: i64 = std::env::var("BOM_STAGING_TTL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v| *v > 0)
            .unwrap_or(24 * 3600);
        let image_fetch = std::env::var("BOM_IMAGE_FETCH")
            .map(|v| {
                let t = v.trim().to_ascii_lowercase();
                !matches!(t.as_str(), "0" | "false" | "off" | "no")
            })
            .unwrap_or(true);
        Self {
            socket,
            bind,
            model_cache_dir: std::env::var_os("BOM_MODEL_CACHE_DIR")
                .filter(|v| !v.is_empty()).map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("easyeda")),
            image_cache_dir: std::env::var_os("BOM_IMAGE_CACHE_DIR")
                .filter(|v| !v.is_empty()).map(PathBuf::from),
            data_dir,
            web_dir,
            base_path,
            max_upload_bytes: max_upload_mb * 1024 * 1024,
            staging_ttl_secs,
            version,
            image_fetch,
        }
    }

    pub fn for_tests(data_dir: PathBuf, web_dir: PathBuf) -> Self {
        Self {
            socket: None,
            bind: "127.0.0.1:0".to_string(),
            model_cache_dir: data_dir.join("easyeda"),
            image_cache_dir: None,
            data_dir,
            web_dir,
            base_path: String::new(),
            max_upload_bytes: 32 * 1024 * 1024,
            staging_ttl_secs: 3600,
            version: env!("CARGO_PKG_VERSION").to_string(),
            image_fetch: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_path_normalization() {
        assert_eq!(normalize_base_path(""), "");
        assert_eq!(normalize_base_path(" /app/bomcenter/ "), "/app/bomcenter");
        assert_eq!(normalize_base_path("app/bomcenter"), "/app/bomcenter");
    }
}
