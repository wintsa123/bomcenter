//! 导入暂存（staging）：上传解析结果落盘为 JSON，token 关联后续预览/提交。
//!
//! 设计要点：
//! - token 必须是标准小写 UUID v4（`[a-f0-9-]`），拒绝任何路径成分；
//! - 每个 token 一个 `<token>.json` 文件，先写临时文件再 rename，避免半成品；
//! - 读取时按 mtime 判断是否超过 `cfg.staging_ttl_secs`，过期即视为不存在；
//! - 每次预览/上传时顺带清理 staging 目录中过期的旧文件。

use crate::api_types::{ImportWarning, PreviewRow, PreviewStats};
use crate::config::Config;
use crate::error::AppError;
use crate::import::jlc::ExtractedAsset;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const KIND_TABLE: &str = "table";
pub const KIND_JLC: &str = "jlc_project";

pub const MAX_ORIGINAL_NAME_LEN: usize = 255;
pub const MAX_PROJECT_NAME_LEN: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TableData {
    pub sheets: Vec<SheetData>,
}

/// 暂存的一张工程图片资产（元数据；图片字节存在 `<token>.assets/<key>`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedAsset {
    /// 图片文件名（如 `4e79300142a1fa2a.webp`），仅允许安全字符。
    pub key: String,
    /// schematic | pcb | panel | other
    pub kind: String,
    pub name: String,
    pub doc_uuid: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub byte_size: i64,
}

/// 暂存到 `data_dir/staging/<token>.json` 的完整解析结果。
///
/// 表格类保存所有工作表的原始行（用于切换 sheet/header_row/映射后重新生成预览），
/// 嘉立创工程类保存全部（未截断的）分组后 BOM 行与警告/统计。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedData {
    pub kind: String,
    pub detected_format: String,
    pub original_name: String,
    pub suggested_project_name: String,
    #[serde(default)]
    pub table: Option<TableData>,
    #[serde(default)]
    pub jlc_items: Option<Vec<PreviewRow>>,
    #[serde(default)]
    pub jlc_warnings: Vec<ImportWarning>,
    #[serde(default)]
    pub jlc_stats: Option<PreviewStats>,
    /// 工程图片资产元数据（CSV/Excel 为空）。
    #[serde(default)]
    pub assets: Vec<StagedAsset>,
    #[serde(skip)]
    pub blobs: Vec<ExtractedAsset>,
    /// 解析出的 PCB 3D 模型（JSON 值；没有 PCB 数据时为 None）。
    #[serde(default)]
    pub board_model: Option<serde_json::Value>,
}

impl StagedData {
    pub fn table(
        detected_format: &str,
        original_name: String,
        suggested_project_name: String,
        table: TableData,
    ) -> Self {
        Self {
            kind: KIND_TABLE.to_string(),
            detected_format: detected_format.to_string(),
            original_name,
            suggested_project_name,
            table: Some(table),
            jlc_items: None,
            jlc_warnings: Vec::new(),
            jlc_stats: None,
            assets: Vec::new(),
            blobs: Vec::new(),
            board_model: None,
        }
    }

    pub fn jlc(
        detected_format: &str,
        original_name: String,
        suggested_project_name: String,
        items: Vec<PreviewRow>,
        warnings: Vec<ImportWarning>,
        stats: PreviewStats,
    ) -> Self {
        Self {
            kind: KIND_JLC.to_string(),
            detected_format: detected_format.to_string(),
            original_name,
            suggested_project_name,
            table: None,
            jlc_items: Some(items),
            jlc_warnings: warnings,
            jlc_stats: Some(stats),
            assets: Vec::new(),
            blobs: Vec::new(),
            board_model: None,
        }
    }
}

/// 把嘉立创解析出的图片资产元数据转成暂存结构。
pub fn staged_assets_from(extracted: &[ExtractedAsset]) -> Vec<StagedAsset> {
    extracted
        .iter()
        .map(|a| StagedAsset {
            key: a.key.clone(),
            kind: a.kind.clone(),
            name: a.name.clone(),
            doc_uuid: a.doc_uuid.clone(),
            mime: a.mime.clone(),
            width: a.width,
            height: a.height,
            byte_size: a.data.len() as i64,
        })
        .collect()
}

/// 生成新的暂存 token（UUID v4 小写带连字符）。
pub fn new_token() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// 严格校验 token：标准 36 字符小写 UUID 形式，字符只允许 `[a-f0-9-]`。
pub fn is_valid_token(token: &str) -> bool {
    if token.len() != 36 {
        return false;
    }
    if !token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-')) {
        return false;
    }
    match uuid::Uuid::parse_str(token) {
        Ok(u) => u.hyphenated().to_string() == token,
        Err(_) => false,
    }
}

pub fn validate_token(token: &str) -> Result<(), AppError> {
    if is_valid_token(token) {
        Ok(())
    } else {
        Err(AppError::bad_request(
            "INVALID_TOKEN",
            "无效的暂存 token，请重新上传文件",
        ))
    }
}

pub fn staging_dir(cfg: &Config) -> PathBuf {
    cfg.data_dir.join("staging")
}

pub fn staging_path(cfg: &Config, token: &str) -> PathBuf {
    staging_dir(cfg).join(format!("{token}.json"))
}

/// 暂存图片资产目录：`staging/<token>.assets/`。
pub fn assets_dir(cfg: &Config, token: &str) -> PathBuf {
    staging_dir(cfg).join(format!("{token}.assets"))
}

/// 校验资产 key：只允许 `[A-Za-z0-9._-]`，长度 1..=80，拒绝路径成分与 `..`。
pub fn is_valid_asset_key(key: &str) -> bool {
    if key.is_empty() || key.len() > 80 || key.contains("..") {
        return false;
    }
    key.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 写入某张暂存资产图片（目录不存在时自动创建）。
pub fn save_asset_blob(cfg: &Config, token: &str, key: &str, data: &[u8]) -> Result<(), AppError> {
    validate_token(token)?;
    if !is_valid_asset_key(key) {
        return Err(AppError::internal(
            "invalid asset key",
            format!("暂存资产 key 非法：{key}"),
        ));
    }
    let dir = assets_dir(cfg, token);
    std::fs::create_dir_all(&dir).map_err(|e| AppError::internal("create staging assets dir", e))?;
    let path = dir.join(key);
    std::fs::write(&path, data).map_err(|e| AppError::internal("write staging asset", e))?;
    Ok(())
}

/// 读取某张暂存资产图片；不存在返回 None。
pub fn load_asset_blob(cfg: &Config, token: &str, key: &str) -> Option<Vec<u8>> {
    if !is_valid_token(token) || !is_valid_asset_key(key) {
        return None;
    }
    let path = assets_dir(cfg, token).join(key);
    let meta = std::fs::metadata(&path).ok()?;
    if is_expired(&meta, cfg.staging_ttl_secs) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    std::fs::read(&path).ok()
}

/// 删除某 token 的暂存资产目录（忽略错误）。
pub fn remove_assets_dir(cfg: &Config, token: &str) {
    if is_valid_token(token) {
        let _ = std::fs::remove_dir_all(assets_dir(cfg, token));
    }
}

pub fn token_expired() -> AppError {
    AppError::bad_request(
        "TOKEN_EXPIRED",
        "暂存数据不存在或已过期，请重新上传文件",
    )
}

fn is_expired(meta: &std::fs::Metadata, ttl_secs: i64) -> bool {
    let ttl = Duration::from_secs(ttl_secs.max(0) as u64);
    match meta.modified() {
        Ok(modified) => SystemTime::now()
            .duration_since(modified)
            .map(|age| age > ttl)
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// 清理 staging 目录中 mtime 超过 TTL 的文件（忽略目录与错误）。
pub fn cleanup_staging(cfg: &Config) {
    let dir = staging_dir(cfg);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            // 资产目录：按目录 mtime 判断过期；过期整个删除。
            if is_expired(&meta, cfg.staging_ttl_secs) {
                let _ = std::fs::remove_dir_all(&path);
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        if is_expired(&meta, cfg.staging_ttl_secs) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 写入暂存数据；目录不存在时自动创建。
pub fn save_staged(cfg: &Config, token: &str, data: &StagedData) -> Result<(), AppError> {
    validate_token(token)?;
    let dir = staging_dir(cfg);
    std::fs::create_dir_all(&dir).map_err(|e| AppError::internal("create staging dir", e))?;
    let json =
        serde_json::to_vec(data).map_err(|e| AppError::internal("serialize staging data", e))?;
    let tmp = dir.join(format!("{token}.json.tmp"));
    let final_path = dir.join(format!("{token}.json"));
    std::fs::write(&tmp, &json).map_err(|e| AppError::internal("write staging file", e))?;
    std::fs::rename(&tmp, &final_path)
        .map_err(|e| AppError::internal("rename staging file", e))?;
    Ok(())
}

/// 读取暂存数据：token 非法 → INVALID_TOKEN；不存在/过期 → TOKEN_EXPIRED。
pub fn load_staged(cfg: &Config, token: &str) -> Result<StagedData, AppError> {
    validate_token(token)?;
    let path = staging_path(cfg, token);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(token_expired()),
        Err(e) => return Err(AppError::internal("stat staging file", e)),
    };
    if is_expired(&meta, cfg.staging_ttl_secs) {
        let _ = std::fs::remove_file(&path);
        return Err(token_expired());
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(token_expired()),
        Err(e) => return Err(AppError::internal("read staging file", e)),
    };
    serde_json::from_slice(&bytes).map_err(|e| AppError::internal("parse staging file", e))
}

/// 提交成功后删除暂存文件（失败忽略）。
pub fn remove_staged(cfg: &Config, token: &str) {
    if is_valid_token(token) {
        let _ = std::fs::remove_file(staging_path(cfg, token));
        let _ = std::fs::remove_dir_all(assets_dir(cfg, token));
    }
}
