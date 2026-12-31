use crate::{error::AppError, state::AppState};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use ring::{digest, pbkdf2};
use uuid::Uuid;

pub fn public() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/setup", get(setup))
}
async fn setup(State(state): State<AppState>) -> Result<impl IntoResponse, AppError> {
    let pending: bool = sqlx::query_scalar("SELECT username IS NULL FROM admin_account")
        .fetch_one(&state.db)
        .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(pending)))
}
pub fn private() -> Router<AppState> {
    Router::new()
        .route("/auth/session", get(|| async { StatusCode::NO_CONTENT }))
        .route("/auth/logout", post(logout))
        .route("/auth/password", post(change))
}

fn hash(token: &str) -> Vec<u8> {
    digest::digest(&digest::SHA256, token.as_bytes())
        .as_ref()
        .to_vec()
}
fn token(headers: &HeaderMap) -> Result<Vec<u8>, AppError> {
    headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.split(';')
                .find_map(|c| c.trim().strip_prefix("bom_session="))
        })
        .map(hash)
        .ok_or_else(expired)
}
fn expired() -> AppError {
    AppError::unauthorized("LOGIN_REQUIRED", "请登录后继续")
}

pub async fn guard(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM admin_sessions WHERE token_hash=$1 AND expires>now())",
    )
    .bind(token(req.headers())?)
    .fetch_one(&state.db)
    .await?;
    if !valid {
        return Err(expired());
    }
    let mut res = next.run(req).await;
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    Ok(res)
}
#[derive(serde::Deserialize)]
struct Login {
    username: String,
    password: String,
}
#[derive(serde::Deserialize)]
struct Change {
    password: String,
    new_password: String,
}

async fn authenticate(
    state: &AppState,
    username: Option<&str>,
    password: String,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, AppError> {
    let mut tx = state.db.begin().await?;
    let (salt, stored, blocked, registered): (Vec<u8>, Vec<u8>, bool, Option<String>) = sqlx::query_as(
        "SELECT salt,password_hash,coalesce(retry_at>now(),false),username FROM admin_account FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await?;
    if let Some(name) = username {
        if name.is_empty()
            || name.chars().count() > 64
            || password.trim().is_empty()
            || password.len() > 256
        {
            return Err(AppError::bad_request(
                "INVALID_ACCOUNT",
                "请填写用户名和密码，用户名最多 64 个字符，密码最多 256 字节",
            ));
        }
        if registered.is_none() {
            sqlx::query("UPDATE admin_account SET username=$1")
                .bind(name)
                .execute(&mut *tx)
                .await?;
            save_password(&mut tx, password).await?;
            return Ok(tx);
        }
        if registered.as_deref() != Some(name) {
            return Err(AppError::unauthorized("INVALID_LOGIN", "用户名或密码错误"));
        }
    } else if registered.is_none() {
        return Err(expired());
    }
    if blocked {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "LOGIN_LIMIT",
            "尝试次数过多，请一分钟后再试",
        ));
    }
    let valid = tokio::task::spawn_blocking(move || {
        password.len() <= 256
            && pbkdf2::verify(
                pbkdf2::PBKDF2_HMAC_SHA256,
                600000.try_into().unwrap(),
                &salt,
                password.as_bytes(),
                &stored,
            )
            .is_ok()
    })
    .await
    .map_err(|e| AppError::internal("校验密码", e))?;
    if !valid {
        sqlx::query("UPDATE admin_account SET failures=(failures+1)%5,retry_at=CASE WHEN failures>=4 THEN now()+interval '1 minute' END").execute(&mut *tx).await?;
        tx.commit().await?;
        return Err(AppError::unauthorized("INVALID_LOGIN", "用户名或密码错误"));
    }
    sqlx::query("UPDATE admin_account SET failures=0,retry_at=NULL")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

fn cookie(value: &str, age: u32) -> Response {
    (
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            format!("bom_session={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={age}"),
        )],
    )
        .into_response()
}

async fn login(
    State(state): State<AppState>,
    Json(body): Json<Login>,
) -> Result<Response, AppError> {
    let mut tx = authenticate(&state, Some(body.username.trim()), body.password).await?;
    let key = Uuid::new_v4().simple().to_string();
    sqlx::query("DELETE FROM admin_sessions WHERE expires<=now()")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO admin_sessions VALUES($1,now()+interval '7 days')")
        .bind(hash(&key))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(cookie(&key, 604800))
}
async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, AppError> {
    sqlx::query("DELETE FROM admin_sessions WHERE token_hash=$1")
        .bind(token(&headers)?)
        .execute(&state.db)
        .await?;
    Ok(cookie("", 0))
}
async fn change(
    State(state): State<AppState>,
    Json(body): Json<Change>,
) -> Result<Response, AppError> {
    if body.new_password.chars().count() < 8
        || body.new_password.len() > 256
        || body.password == body.new_password
    {
        return Err(AppError::bad_request(
            "INVALID_PASSWORD",
            "新密码需至少 8 个字符、最多 256 字节，且与旧密码不同",
        ));
    }
    let mut tx = authenticate(&state, None, body.password).await?;
    save_password(&mut tx, body.new_password).await?;
    tx.commit().await?;
    Ok(cookie("", 0))
}

async fn save_password(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    password: String,
) -> Result<(), AppError> {
    let salt = Uuid::new_v4();
    let stored = tokio::task::spawn_blocking(move || {
        let mut out = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            600000.try_into().unwrap(),
            salt.as_bytes(),
            password.as_bytes(),
            &mut out,
        );
        out
    })
    .await
    .map_err(|e| AppError::internal("更新密码", e))?;
    sqlx::query("UPDATE admin_account SET salt=$1,password_hash=$2,failures=0,retry_at=NULL")
        .bind(salt.as_bytes().as_slice())
        .bind(stored.as_slice())
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM admin_sessions")
        .execute(&mut **tx)
        .await?;
    Ok(())
}
