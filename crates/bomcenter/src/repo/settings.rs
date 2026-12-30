//! 应用设置（`settings` 表，键值对）的读写。
//!
//! 已知键：
//! - `site_name`：站点名称（默认「BOM 配件库」），同步前端顶栏与 `document.title`；
//! - `mcp_enabled`：`"true"` / `"false"`，MCP 端点开关，默认关闭；
//! - `mcp_token`：MCP 访问令牌（`bom_mcp_` + 32 位十六进制），默认空（不自动生成）。

use crate::api_types::{SettingsPatch, SettingsResponse};
use crate::error::AppError;
use crate::util::now_iso;
use sqlx::{SqliteConnection, SqlitePool};

pub const DEFAULT_SITE_NAME: &str = "BOM 配件库";
pub const KEY_SITE_NAME: &str = "site_name";
pub const KEY_MCP_ENABLED: &str = "mcp_enabled";
pub const KEY_MCP_TOKEN: &str = "mcp_token";

/// 站点名称最大长度（字符）。
pub const MAX_SITE_NAME_LEN: usize = 60;

/// MCP 端点路径（相对站点根路径；挂在 `/mcp`，同时 `/api/mcp` 也指向同一处理器）。
pub const MCP_ENDPOINT_PATH: &str = "/mcp";

/// 生成新的 MCP 令牌：`bom_mcp_` + 32 位小写十六进制（UUID v4 去掉连字符）。
pub fn generate_mcp_token() -> String {
    format!("bom_mcp_{}", uuid::Uuid::new_v4().simple())
}

async fn get_value_conn(
    conn: &mut SqliteConnection,
    key: &str,
) -> Result<Option<String>, AppError> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(value)
}

async fn set_value_conn(
    conn: &mut SqliteConnection,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value)
    .bind(now_iso())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 读取设置值（不存在返回 None）。
pub async fn get_value(pool: &SqlitePool, key: &str) -> Result<Option<String>, AppError> {
    let mut conn = pool.acquire().await?;
    get_value_conn(&mut conn, key).await
}

/// 写入设置值（upsert）。
pub async fn set_value(pool: &SqlitePool, key: &str, value: &str) -> Result<(), AppError> {
    let mut conn = pool.acquire().await?;
    set_value_conn(&mut conn, key, value).await
}

/// 读取 MCP 运行配置：`(enabled, token)`。token 为空表示尚未生成。
pub async fn mcp_config(pool: &SqlitePool) -> Result<(bool, String), AppError> {
    let mut conn = pool.acquire().await?;
    let enabled = get_value_conn(&mut conn, KEY_MCP_ENABLED)
        .await?
        .map(|v| v == "true")
        .unwrap_or(false);
    let token = get_value_conn(&mut conn, KEY_MCP_TOKEN)
        .await?
        .unwrap_or_default();
    Ok((enabled, token))
}

/// 组装 GET /api/settings 响应。
pub async fn load_settings(
    pool: &SqlitePool,
    version: &str,
) -> Result<SettingsResponse, AppError> {
    let mut conn = pool.acquire().await?;
    let site_name = get_value_conn(&mut conn, KEY_SITE_NAME)
        .await?
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SITE_NAME.to_string());
    let mcp_enabled = get_value_conn(&mut conn, KEY_MCP_ENABLED)
        .await?
        .map(|v| v == "true")
        .unwrap_or(false);
    let mcp_token = get_value_conn(&mut conn, KEY_MCP_TOKEN)
        .await?
        .unwrap_or_default();
    Ok(SettingsResponse {
        site_name,
        mcp_enabled,
        mcp_token,
        version: version.to_string(),
        mcp_endpoint: MCP_ENDPOINT_PATH.to_string(),
    })
}

/// PATCH /api/settings：修改站点名称与 MCP 开关。
pub async fn patch_settings(
    pool: &SqlitePool,
    version: &str,
    patch: &SettingsPatch,
) -> Result<SettingsResponse, AppError> {
    if let Some(raw) = &patch.site_name {
        let name = raw.trim();
        if name.is_empty() {
            return Err(AppError::bad_request(
                "SITE_NAME_REQUIRED",
                "站点名称不能为空",
            ));
        }
        if name.chars().count() > MAX_SITE_NAME_LEN {
            return Err(AppError::bad_request(
                "SITE_NAME_TOO_LONG",
                format!("站点名称不能超过 {MAX_SITE_NAME_LEN} 个字符"),
            ));
        }
        set_value(pool, KEY_SITE_NAME, name).await?;
    }
    if let Some(enabled) = patch.mcp_enabled {
        set_value(pool, KEY_MCP_ENABLED, if enabled { "true" } else { "false" }).await?;
    }
    load_settings(pool, version).await
}

/// POST /api/settings/mcp-token/rotate：生成新令牌并立即生效（旧令牌失效）。
pub async fn rotate_mcp_token(
    pool: &SqlitePool,
    version: &str,
) -> Result<SettingsResponse, AppError> {
    let token = generate_mcp_token();
    set_value(pool, KEY_MCP_TOKEN, &token).await?;
    load_settings(pool, version).await
}
