//! 通过立创料号查询标准版封装中的公开 OBJ 编号。仅向第三方发送料号和模型编号。
use crate::{error::AppError, state::AppState};
use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::Value;
use tokio::fs;

fn model_id(data: &[u8]) -> Option<String> {
    let json: Value = serde_json::from_slice(data).ok()?;
    json["result"]["packageDetail"]["dataStr"]["shape"]
        .as_array()?
        .iter()
        .find_map(|s| {
            let node: Value = serde_json::from_str(s.as_str()?.strip_prefix("SVGNODE~")?).ok()?;
            let attrs = &node["attrs"];
            let id = attrs["uuid"].as_str()?;
            (attrs["c_etype"] == "outline3D"
                && id.len() == 32
                && id.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| id.to_owned())
        })
}

pub(super) async fn download(client: &reqwest::Client, url: String, limit: usize) -> Option<Vec<u8>> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| tracing::warn!("模型下载失败 {}", err.without_url()))
        .ok()?;
    if !response.status().is_success() || response.content_length().unwrap_or(0) > limit as u64 {
        tracing::warn!("模型服务响应 {}", response.status());
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if data.len() + chunk.len() > limit {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

async fn fetch(client: &reqwest::Client, code: &str) -> Option<Vec<u8>> {
    let product = download(
        client,
        format!("https://lceda.cn/api/products/{code}/components?version=6.4.19.5"),
        4 << 20,
    )
    .await?;
    let id = model_id(&product)?;
    let data = download(
        client,
        format!("https://modules.lceda.cn/3dmodel/{id}"),
        8 << 20,
    )
    .await?;
    let text = std::str::from_utf8(&data).ok()?;
    if !text.lines().any(|s| s.starts_with("v ")) || !text.contains("\nf ") {
        return None;
    }
    Some(data)
}

pub async fn get(
    State(state): State<AppState>,
    Path((project, code)): Path<(i64, String)>,
) -> Result<Response, AppError> {
    if !(2..=13).contains(&code.len())
        || !code.starts_with('C')
        || !code[1..].bytes().all(|b| b.is_ascii_digit())
    {
        return Err(AppError::bad_request("INVALID_CODE", "无效立创料号"));
    }
    let belongs:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM bom_items b JOIN parts p ON p.id=b.part_id WHERE b.project_id=$1 AND (upper(p.supplier_part)=$2 OR p.resource_match::jsonb->>'code'=$2))")
        .bind(project).bind(&code).fetch_one(&state.db).await?;
    if !belongs {
        return Err(AppError::not_found_code(
            "PART_NOT_IN_PROJECT",
            "工程中没有该料号",
        ));
    }
    let dir = state.cfg.data_dir.join("easyeda");
    let path = dir.join(format!("{code}.obj"));
    let data = match fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(_) => {
            if std::env::var("BOM_MODEL_FETCH").as_deref() == Ok("0") {
                return Ok(axum::http::StatusCode::NO_CONTENT.into_response());
            }
            let _permit = state.model_slots.acquire().await.expect("模型下载队列关闭");
            let Some(bytes) = fetch(&state.models, &code).await else {
                return Ok(axum::http::StatusCode::NO_CONTENT.into_response());
            };
            let tmp = dir.join(uuid::Uuid::new_v4().to_string());
            if fs::create_dir_all(&dir).await.is_err()
                || fs::write(&tmp, &bytes).await.is_err()
                || fs::rename(&tmp, &path).await.is_err()
            {
                let _ = fs::remove_file(tmp).await;
                tracing::warn!("模型缓存写入失败 {code}");
            }
            bytes
        }
    };
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}

#[test]
fn takes_only_outline_model_uuid() {
    let data = serde_json::json!({"result":{"packageDetail":{"dataStr":{"shape":["SVGNODE~{\"attrs\":{\"c_etype\":\"outline3D\",\"uuid\":\"0123456789abcdef0123456789abcdef\"}}"]}}}});
    assert_eq!(
        model_id(&serde_json::to_vec(&data).unwrap()).unwrap(),
        "0123456789abcdef0123456789abcdef"
    );
    assert_eq!(model_id(b"{}"), None);
}
