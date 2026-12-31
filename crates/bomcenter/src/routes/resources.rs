use crate::{
    error::AppError,
    repo::resources::{self, Matching},
    state::AppState,
};
use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use tokio::fs;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/parts/{id}/match", get(info).post(refresh).put(choose))
        .route("/parts/{id}/step", get(step).put(upload).delete(remove))
        .route("/models/kicad", get(kicad))
        .layer(DefaultBodyLimit::max(9 << 20))
}
fn enabled() -> bool {
    std::env::var("BOM_MODEL_FETCH").as_deref() != Ok("0")
}

#[derive(serde::Deserialize)]
struct Lookup {
    #[serde(default)]
    preview: bool,
}
async fn info(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<Lookup>,
) -> Result<Json<Matching>, AppError> {
    if q.preview {
        let row: Option<(String, Option<String>, bool)> = sqlx::query_as(
            "SELECT supplier_part,resource_match,step_model IS NOT NULL FROM parts WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&s.db)
        .await?;
        if let Some((original, cached, uploaded)) = row {
            let mut m = cached
                .as_ref()
                .and_then(|v| serde_json::from_str::<Matching>(v).ok())
                .unwrap_or_default();
            if cached.is_none() && resources::is_code(&original.to_ascii_uppercase()) {
                m.code = Some(original.to_ascii_uppercase());
                m.source = "原始料号".into();
            }
            if cached.is_some() || m.code.is_some() || uploaded || !enabled() {
                m.uploaded = uploaded;
                m.candidates.clear();
                return Ok(Json(m));
            }
        }
    }
    Ok(Json(
        resources::resolve(&s.db, &s.http, id, enabled() || s.cfg.image_fetch, false).await?,
    ))
}
async fn refresh(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Matching>, AppError> {
    Ok(Json(
        resources::resolve(&s.db, &s.http, id, enabled() || s.cfg.image_fetch, true).await?,
    ))
}
#[derive(serde::Deserialize)]
struct Pick {
    code: String,
}
async fn choose(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Pick>,
) -> Result<Json<Matching>, AppError> {
    let code = body.code.trim().to_ascii_uppercase();
    if !code.is_empty() && !resources::is_code(&code) {
        return Err(AppError::bad_request("BAD_CODE", "请填写有效的立创料号"));
    }
    let (cached, version, uploaded): (Option<String>, String, bool) = sqlx::query_as(
        "SELECT resource_match,updated_at,step_model IS NOT NULL FROM parts WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| AppError::not_found("物料不存在"))?;
    let mut result = cached
        .as_ref()
        .and_then(|v| serde_json::from_str::<Matching>(v).ok())
        .unwrap_or_default();
    result.code = (!code.is_empty()).then_some(code);
    result.source = if result.code.is_some() {
        "手动指定"
    } else {
        "已取消关联"
    }
    .into();
    result.uploaded = uploaded;
    resources::store(&s.db, id, &result, cached.as_deref(), &version, true).await?;
    Ok(Json(result))
}

fn valid_step(data: &[u8]) -> bool {
    data.starts_with(b"ISO-10303-21;") && data.windows(17).any(|s| s == b"END-ISO-10303-21;")
}
async fn upload(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    mut form: Multipart,
) -> Result<StatusCode, AppError> {
    let invalid = || AppError::bad_request("INVALID_STEP", "请上传有效的 STEP 文件，最大 8 MB");
    let data = form
        .next_field()
        .await
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?
        .bytes()
        .await
        .map_err(|_| invalid())?;
    if data.len() > 8 << 20 || !valid_step(&data) {
        return Err(invalid());
    }
    if sqlx::query("UPDATE parts SET step_model=$1 WHERE id=$2")
        .bind(data.as_ref())
        .bind(id)
        .execute(&s.db)
        .await?
        .rows_affected()
        == 0
    {
        return Err(AppError::not_found("物料不存在"));
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn remove(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, AppError> {
    sqlx::query("UPDATE parts SET step_model=NULL WHERE id=$1")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn step(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Response, AppError> {
    let data: Vec<u8> =
        sqlx::query_scalar("SELECT step_model FROM parts WHERE id=$1 AND step_model IS NOT NULL")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or_else(|| AppError::not_found("没有上传模型"))?;
    Ok(([(header::CONTENT_TYPE, "application/step")], data).into_response())
}
#[derive(serde::Deserialize)]
struct Model {
    path: String,
}
async fn kicad(
    State(s): State<AppState>,
    Query(Model { path }): Query<Model>,
) -> Result<Response, AppError> {
    let valid = |v: &str| {
        !v.is_empty()
            && v.len() <= 150
            && !v.contains("..")
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    };
    let Some((dir, file)) = path
        .split_once('/')
        .filter(|(d, f)| valid(d) && valid(f) && d.ends_with(".3dshapes") && f.ends_with(".step"))
    else {
        return Err(AppError::bad_request(
            "INVALID_MODEL",
            "不支持的 KiCad 路径",
        ));
    };
    let root = s.cfg.data_dir.join("easyeda");
    let local = root.join(format!("kicad-{dir}-{file}"));
    let _slot = s.model_slots.acquire().await.unwrap();
    let data = if let Ok(data) = fs::read(&local).await {
        data
    } else {
        if !enabled() {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        let mut model = None;
        for prefix in [
            "https://gitlab.com/kicad/libraries/kicad-packages3D/-/raw/master",
            "https://raw.githubusercontent.com/KiCad/kicad-packages3D/master",
        ] {
            if let Some(data) =
                super::models::download(&s.models, format!("{prefix}/{path}"), 8 << 20)
                    .await
                    .filter(|d| valid_step(d))
            {
                model = Some(data);
                break;
            }
        }
        let Some(data) = model else {
            return Ok(StatusCode::NO_CONTENT.into_response());
        };
        let tmp = root.join(uuid::Uuid::new_v4().to_string());
        if fs::create_dir_all(&root).await.is_err()
            || fs::write(&tmp, &data).await.is_err()
            || fs::rename(&tmp, &local).await.is_err()
        {
            let _ = fs::remove_file(tmp).await;
            tracing::warn!("无法缓存 KiCad 模型");
        }
        data
    };
    Ok(([(header::CONTENT_TYPE, "application/step")], data).into_response())
}
