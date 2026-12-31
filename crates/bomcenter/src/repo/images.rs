//! 物料图片：缓存（part_images 表）+ 按需从 LCSC/JLCPCB 搜索接口抓取。
//!
//! 抓图策略：
//! - 优先使用用户指定的料号、原始料号或唯一可信匹配，无法确定时保留占位。
//! - 命中 JLCPCB 元件搜索接口后取 `productBigImageAccessIdUrl` / `minImageAccessIdUrl`
//!   / `imageList[].productImageAccessIdUrl`，下载图片（<= 3MB），元数据入库，图片可选存放到文件目录；
//! - 负缓存：查无图片（none）7 天、抓取失败（error）10 分钟；成功图片长期保存；
//!   用户上传（source=upload）永不自动刷新；
//! - 由 `Config::image_fetch` 控制是否允许外网抓取（测试环境关闭）。

use crate::api_types::Part;
use crate::error::AppError;
use crate::repo::parts;
use crate::util::now_iso;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{FromRow, PgPool};

const SEARCH_URL: &str =
    "https://jlcpcb.com/api/overseas-pcb-order/v1/shoppingCart/smtGood/selectSmtComponentList";
const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;
const TTL_NONE_SECS: i64 = 7 * 24 * 3600;
const TTL_ERROR_SECS: i64 = 10 * 60;

#[derive(Debug, Clone, FromRow)]
pub struct PartImageRow {
    pub part_id: i64,
    pub status: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub source_url: String,
    pub source: String,
    pub data: Vec<u8>,
    pub checked_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct ImageData {
    pub mime: String,
    pub data: Vec<u8>,
}

impl PartImageRow {
    fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        if self.status == "ok" {
            return true;
        }
        let Ok(checked) = DateTime::parse_from_rfc3339(&self.checked_at) else {
            return false;
        };
        let age = (now - checked.with_timezone(&Utc)).num_seconds();
        if age < 0 {
            return true;
        }
        match self.status.as_str() {
            "none" => age < TTL_NONE_SECS,
            "error" => age < TTL_ERROR_SECS,
            _ => false,
        }
    }
}

// 下载图的空 data 表示外置缓存，用更新时间隔离同一个物料的不同版本。
fn cache_name(id: i64, updated: &str) -> Option<String> {
    let ms = DateTime::parse_from_rfc3339(updated).ok()?.timestamp_millis();
    Some(format!("bom-{id}-{ms}.img"))
}

pub fn is_cache_file(name: &str) -> bool {
    let Some((id, ms)) = name.strip_prefix("bom-").and_then(|s| s.strip_suffix(".img"))
        .and_then(|s| s.split_once('-')) else { return false };
    id.parse::<u64>().is_ok() && ms.parse::<u64>().is_ok()
}

async fn store_image(dir: &std::path::Path, name: &str, data: &[u8]) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let tmp = dir.join(uuid::Uuid::new_v4().to_string());
    let result = async {
        tokio::fs::write(&tmp, data).await?;
        tokio::fs::rename(&tmp, dir.join(name)).await
    }.await;
    if result.is_err() { let _ = tokio::fs::remove_file(tmp).await; }
    result
}

async fn load_row(pool: &PgPool, part_id: i64, dir: Option<&std::path::Path>) -> Result<Option<PartImageRow>, AppError> {
    let row = sqlx::query_as::<_, PartImageRow>(
        "SELECT part_id, status, mime, width, height, source_url, source, data, checked_at, updated_at \
         FROM part_images WHERE part_id = $1",
    )
    .bind(part_id)
    .fetch_optional(pool)
    .await?;
    let Some(mut row) = row else { return Ok(None) };
    if row.status == "ok" && row.source == "jlc" && row.data.is_empty() {
        if let (Some(dir), Some(name)) = (dir, cache_name(part_id, &row.updated_at)) {
            if let Ok(bytes) = tokio::fs::read(dir.join(name)).await {
                if !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES {
                    row.data = bytes;
                    return Ok(Some(row));
                }
            }
        }
        sqlx::query("DELETE FROM part_images WHERE part_id=$1 AND source='jlc' AND updated_at=$2 AND octet_length(data)=0")
            .bind(part_id).bind(row.updated_at).execute(pool).await?;
        return Ok(None);
    }
    Ok(Some(row))
}

async fn upsert_row(
    pool: &PgPool,
    part_id: i64,
    status: &str,
    mime: &str,
    width: Option<i64>,
    height: Option<i64>,
    source_url: &str,
    source: &str,
    data: &[u8],
    dir: Option<&std::path::Path>,
) -> Result<(), AppError> {
    let now = now_iso();
    let mut payload = data;
    if let (Some(dir), Some(name)) = (dir, cache_name(part_id, &now)) {
        match store_image(dir, &name, data).await {
            Ok(()) => payload = &[],
            Err(e) => tracing::warn!("图片缓存写入失败，回退到数据库：{e}"),
        }
    }
    sqlx::query(
        "INSERT INTO part_images (part_id, status, mime, width, height, source_url, source, data, checked_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         ON CONFLICT(part_id) DO UPDATE SET status = excluded.status, mime = excluded.mime, \
         width = excluded.width, height = excluded.height, source_url = excluded.source_url, \
         source = excluded.source, data = excluded.data, checked_at = excluded.checked_at, \
         updated_at = excluded.updated_at WHERE excluded.source = 'upload' OR part_images.status <> 'ok'",
    )
    .bind(part_id)
    .bind(status)
    .bind(mime)
    .bind(width)
    .bind(height)
    .bind(source_url)
    .bind(source)
    .bind(payload)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

fn normalize_mime(raw: &str, data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return Some("image/jpeg");
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    let raw = raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match raw.as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/webp" => Some("image/webp"),
        _ => None,
    }
}

pub(super) fn image_url_from_item(item: &Value) -> Option<String> {
    let candidates = [
        item.get("productBigImageAccessIdUrl"),
        item.get("minImageAccessIdUrl"),
    ];
    for cand in candidates {
        if let Some(url) = cand.and_then(|v| v.as_str()).map(str::trim) {
            if !url.is_empty() {
                return Some(url.to_string());
            }
        }
    }
    if let Some(list) = item.get("imageList").and_then(|v| v.as_array()) {
        for img in list {
            for key in ["productBigImageAccessIdUrl", "productImageAccessIdUrl"] {
                if let Some(url) = img.get(key).and_then(|v| v.as_str()).map(str::trim) {
                    if !url.is_empty() {
                        return Some(url.to_string());
                    }
                }
            }
        }
    }
    None
}

pub(super) async fn search(client:&reqwest::Client,keyword:&str)->Result<Vec<Value>,String>{
    let body = serde_json::json!({
        "keyword": keyword,
        "currentPage": 1,
        "pageSize": 10,
    });
    let resp = client
        .post(SEARCH_URL)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("搜索请求失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("搜索接口 HTTP {}", resp.status()));
    }
    let value: Value = resp.json().await.map_err(|e| format!("搜索响应解析失败：{e}"))?;
    if value["code"]!=200 {return Err("立创搜索暂不可用".into());}
    let list = value
        .get("data")
        .and_then(|d| d.get("componentPageInfo"))
        .and_then(|p| p.get("list"))
        .and_then(|l| l.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(list)
}

async fn download_image(
    client: &reqwest::Client,
    url: &str,
) -> Result<(String, Vec<u8>), String> {
    let parsed=reqwest::Url::parse(url).map_err(|_|"图片地址无效")?;
    if parsed.scheme()!="https" || !parsed.host_str().is_some_and(|h|[".jlcpcb.com",".lcsc.com",".szlcsc.com"].iter().any(|suffix|h.ends_with(suffix))) {return Err("图片来源无效".into())}
    let mut resp = client
        .get(url)
        .header("Accept", "image/*,*/*;q=0.8")
        .send()
        .await
        .map_err(|e| format!("图片下载失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("图片下载 HTTP {}", resp.status()));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut bytes=Vec::new();
    while let Some(chunk)=resp.chunk().await.map_err(|_|"读取图片失败")? {
        if bytes.len()+chunk.len()>MAX_IMAGE_BYTES{return Err("图片体积异常".into())}
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err("图片体积异常".to_string());
    }
    let Some(mime) = normalize_mime(&content_type, &bytes) else {
        return Err(format!("不支持的图片类型：{content_type}"));
    };
    Ok((mime.to_string(), bytes))
}

/// 在缓存新鲜时直接返回；否则按规则抓取并写回缓存。
///
/// 返回 `Ok(None)` 表示确实没有图片（或无外网抓取权限）。
pub async fn get_or_fetch(
    client: &reqwest::Client,
    cfg: &crate::config::Config,
    pool: &PgPool,
    part_id: i64,
) -> Result<Option<ImageData>, AppError> {
    let mut conn = pool.acquire().await?;
    let Some(core) = parts::load_part_core(&mut conn, part_id).await? else {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{part_id}"),
        ));
    };
    drop(conn);
    let dir = cfg.image_cache_dir.as_deref();
    let cached = load_row(pool, part_id, dir).await?;
    if let Some(row) = cached.as_ref().filter(|r| r.status == "ok") {
        if row.source == "upload" || core.in_library != 0 {
            return Ok(cached.map(|r| ImageData { mime:r.mime, data:r.data }));
        }
    }
    // 工程专用记录可能与已入库物料 ID 不同。仅按精确料号或同厂同型号同封装借图。
    if core.in_library == 0 {
        let shared: Option<i64> = sqlx::query_scalar(
            "SELECT i.part_id FROM parts p JOIN part_images i ON p.id=i.part_id
             WHERE NOT EXISTS(SELECT FROM parts WHERE id=$5 AND resource_match IS NOT NULL) AND p.in_library=1 AND i.status='ok' AND i.source='jlc' AND
             ((upper($1) ~ '^C[0-9]+$' AND upper(p.supplier_part)=upper($1)) OR
              ($1='' AND $2<>'' AND $3<>'' AND p.mpn=$2 AND p.manufacturer=$3 AND p.package=$4))
             ORDER BY i.updated_at DESC LIMIT 1")
            .bind(core.supplier_part.trim()).bind(&core.mpn).bind(&core.manufacturer).bind(&core.package).bind(part_id)
            .fetch_optional(pool).await?;
        if let Some(id) = shared {
            if let Some(row) = load_row(pool, id, dir).await? {
                if row.status == "ok" && row.source == "jlc" {
                    return Ok(Some(ImageData { mime: row.mime, data: row.data }));
                }
            }
        }
    }
    if let Some(row) = cached {
        if row.is_fresh(Utc::now()) {
            return Ok((row.status == "ok").then_some(ImageData { mime: row.mime, data: row.data }));
        }
    }
    if !cfg.image_fetch {
        return Ok(None);
    }

    let resource = match super::resources::resolve(pool,client,part_id,true,false).await {
        Ok(m)=>m,
        Err(_)=>{upsert_row(pool,part_id,"error","",None,None,"","jlc",&[],None).await?;return Ok(None);}
    };
    let Some(code)=resource.code else {return Ok(None)};
    let mut url=resource.candidates.iter().find(|item|item.code==code).and_then(|c|c.image.clone());
    if url.is_none() {
        let Ok(items)=search(client,&code).await else {
            upsert_row(pool,part_id,"error","",None,None,"","jlc",&[],None).await?;return Ok(None);
        };
        url=items.iter().find(|item|item["componentCode"]==code).and_then(image_url_from_item);
    }
    let Some(url)=url else {
        upsert_row(pool,part_id,"none","",None,None,"","jlc",&[],None).await?;return Ok(None);
    };
    match download_image(client, &url).await {
        Ok((mime, data)) => {
            let (width, height) = crate::import::jlc::image_dimensions(&data, &mime);
            upsert_row(
                pool,
                part_id,
                "ok",
                &mime,
                width,
                height,
                &url,
                "jlc",
                &data,
                dir,
            )
            .await?;
            Ok(Some(ImageData { mime, data }))
        }
        Err(_) => {
            upsert_row(pool, part_id, "error", "", None, None, "", "jlc", &[], None).await?;
            Ok(None)
        }
    }
}

/// 用户上传图片（png/jpeg/webp，<= 2MB），写入缓存并标记 source=upload。
pub async fn save_uploaded(
    pool: &PgPool,
    part_id: i64,
    raw_content_type: &str,
    data: &[u8],
) -> Result<Part, AppError> {
    let mut conn = pool.acquire().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM parts WHERE id = $1")
        .bind(part_id)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{part_id}"),
        ));
    }
    if data.is_empty() || data.len() > 2 * 1024 * 1024 {
        return Err(AppError::bad_request(
            "INVALID_IMAGE",
            "图片大小必须在 1 字节到 2MB 之间",
        ));
    }
    let Some(mime) = normalize_mime(raw_content_type, data) else {
        return Err(AppError::bad_request(
            "INVALID_IMAGE",
            "只支持 PNG / JPEG / WebP 图片",
        ));
    };
    let (width, height) = crate::import::jlc::image_dimensions(data, mime);
    drop(conn);
    upsert_row(
        pool,
        part_id,
        "ok",
        mime,
        width,
        height,
        "",
        "upload",
        data,
        None,
    )
    .await?;
    let mut conn = pool.acquire().await?;
    parts::load_part(&mut conn, part_id)
        .await?
        .ok_or_else(|| AppError::internal("load part after image upload", format!("part {part_id}")))
}

/// 清除缓存（下次 GET 会重新抓取）。
pub async fn clear(pool: &PgPool, part_id: i64) -> Result<(), AppError> {
    let mut conn = pool.acquire().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM parts WHERE id = $1")
        .bind(part_id)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "PART_NOT_FOUND",
            format!("物料不存在：{part_id}"),
        ));
    }
    drop(conn);
    sqlx::query("DELETE FROM part_images WHERE part_id = $1")
        .bind(part_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn external_image_cache() {
        let dir = tempfile::tempdir().unwrap();
        let name = cache_name(7, &now_iso()).unwrap();
        assert!(is_cache_file(&name));
        assert!(!is_cache_file("manual.img"));
        store_image(dir.path(), &name, b"image").await.unwrap();
        assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"image");
    }

    #[test]
    fn detects_lcsc_part_numbers() {
        assert!(crate::repo::resources::is_code("C25804"));
        assert!(crate::repo::resources::is_code(&"c25804".to_ascii_uppercase()));
        assert!(!crate::repo::resources::is_code("C"));
        assert!(!crate::repo::resources::is_code("10k"));
    }

    #[test]
    fn picks_image_urls_from_items() {
        let item = serde_json::json!({
            "componentCode": "C25804",
            "productBigImageAccessIdUrl": "https://rs.jlcpcb.com/big.jpg",
            "minImageAccessIdUrl": "https://rs.jlcpcb.com/min.jpg"
        });
        assert_eq!(
            image_url_from_item(&item).as_deref(),
            Some("https://rs.jlcpcb.com/big.jpg")
        );
        let item2 = serde_json::json!({
            "imageList": [{ "productImageAccessIdUrl": "https://rs.jlcpcb.com/list.jpg" }]
        });
        assert_eq!(
            image_url_from_item(&item2).as_deref(),
            Some("https://rs.jlcpcb.com/list.jpg")
        );
    }

    #[test]
    fn normalizes_mime_by_magic() {
        assert_eq!(
            normalize_mime("application/octet-stream", b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(normalize_mime("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(normalize_mime("text/plain", b"hello"), None);
    }
}
