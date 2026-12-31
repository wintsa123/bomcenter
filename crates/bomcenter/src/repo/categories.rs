//! 分类（categories）的数据库访问。

use crate::api_types::{Category, CategoryCreate, CategoryPatch};
use crate::error::AppError;
use crate::repo::is_unique_violation;
use sqlx::{FromRow, PgConnection, PgPool};

/// categories 表的行（含聚合出来的 part_count）。
#[derive(Debug, Clone, FromRow)]
pub struct CategoryRow {
    pub id: i64,
    pub name: String,
    pub sort_order: i32,
    pub part_count: i64,
}

impl From<CategoryRow> for Category {
    fn from(r: CategoryRow) -> Self {
        Category {
            id: r.id,
            name: r.name,
            sort_order: r.sort_order,
            part_count: r.part_count,
        }
    }
}

const CATEGORY_LIST_SQL: &str = "SELECT c.id, c.name, c.sort_order, COUNT(p.id) AS part_count \
     FROM categories c LEFT JOIN parts p ON p.category_id = c.id AND p.in_library = 1 \
     GROUP BY c.id ORDER BY c.sort_order ASC, c.id ASC";

/// 列出全部分类（含每个分类的物料数），按 sort_order, id 排序。
pub async fn list_categories(conn: &mut PgConnection) -> Result<Vec<Category>, AppError> {
    let rows: Vec<CategoryRow> = sqlx::query_as(CATEGORY_LIST_SQL).fetch_all(&mut *conn).await?;
    Ok(rows.into_iter().map(Category::from).collect())
}

/// 读取单个分类（含物料数）；不存在返回 None。
pub async fn get_category(
    conn: &mut PgConnection,
    id: i64,
) -> Result<Option<Category>, AppError> {
    let row: Option<CategoryRow> = sqlx::query_as(
        "SELECT c.id, c.name, c.sort_order, COUNT(p.id) AS part_count \
         FROM categories c LEFT JOIN parts p ON p.category_id = c.id AND p.in_library = 1 \
         WHERE c.id = $1 GROUP BY c.id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(Category::from))
}

/// 按名称精确查找分类 id。
pub async fn find_id_by_name(
    conn: &mut PgConnection,
    name: &str,
) -> Result<Option<i64>, AppError> {
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE name = $1")
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(id)
}

/// 查找除 `exclude_id` 之外的同名分类 id（用于改名时的重名校验）。
async fn find_other_id_by_name(
    conn: &mut PgConnection,
    name: &str,
    exclude_id: i64,
) -> Result<Option<i64>, AppError> {
    let id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM categories WHERE name = $1 AND id <> $2")
            .bind(name)
            .bind(exclude_id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(id)
}

/// 确保分类存在，否则返回 404 `CATEGORY_NOT_FOUND`。
pub async fn ensure_exists(conn: &mut PgConnection, id: i64) -> Result<(), AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if found.is_none() {
        return Err(AppError::not_found_code(
            "CATEGORY_NOT_FOUND",
            format!("分类不存在：{id}"),
        ));
    }
    Ok(())
}

fn name_exists_error(name: &str, existing_id: i64) -> AppError {
    AppError::conflict(
        "CATEGORY_NAME_EXISTS",
        format!("分类名称已存在：{name}"),
    )
    .with_details(serde_json::json!({ "existing_id": existing_id }))
}

/// 校验并 trim 分类名称。
fn validate_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(AppError::bad_request(
            "CATEGORY_NAME_REQUIRED",
            "分类名称不能为空",
        ));
    }
    Ok(name.to_string())
}

/// 新建分类：name trim 非空且唯一；sort_order 缺省取当前最大值 + 10。
pub async fn create_category(
    pool: &PgPool,
    input: &CategoryCreate,
) -> Result<Category, AppError> {
    let name = validate_name(&input.name)?;
    let mut tx = pool.begin().await?;
    if let Some(existing) = find_id_by_name(&mut tx, &name).await? {
        return Err(name_exists_error(&name, existing));
    }
    let sort_order = match input.sort_order {
        Some(s) => s,
        None => {
            let next: i64 =
                sqlx::query_scalar("SELECT COALESCE(MAX(sort_order), 0)::bigint + 10 FROM categories")
                    .fetch_one(&mut *tx)
                    .await?;
            next as i32
        }
    };
    let res = sqlx::query_scalar::<_, i64>("INSERT INTO categories (name, sort_order) VALUES ($1, $2) RETURNING id")
        .bind(&name)
        .bind(sort_order)
        .fetch_one(&mut *tx)
        .await;
    let res = match res {
        Ok(r) => r,
        Err(err) if is_unique_violation(&err) => {
            tx.rollback().await?;
            let mut tx = pool.acquire().await?;
            // 并发插入同名分类：尽量查出已有 id 返回 409
            let existing = find_id_by_name(&mut tx, &name).await?.unwrap_or(0);
            return Err(name_exists_error(&name, existing));
        }
        Err(err) => return Err(AppError::from(err)),
    };
    let id = res;
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    let cat = get_category(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load category after create", format!("id {id}")))?;
    Ok(cat)
}

/// 修改分类（name / sort_order 均可选）。
pub async fn update_category(
    pool: &PgPool,
    id: i64,
    input: &CategoryPatch,
) -> Result<Category, AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "CATEGORY_NOT_FOUND",
            format!("分类不存在：{id}"),
        ));
    }
    if let Some(raw_name) = &input.name {
        let name = validate_name(raw_name)?;
        if let Some(other) = find_other_id_by_name(&mut tx, &name, id).await? {
            return Err(name_exists_error(&name, other));
        }
        let res = sqlx::query("UPDATE categories SET name = $1 WHERE id = $2")
            .bind(&name)
            .bind(id)
            .execute(&mut *tx)
            .await;
        if let Err(err) = res {
            if is_unique_violation(&err) {
                tx.rollback().await?;
                let mut tx = pool.acquire().await?;
                let other = find_other_id_by_name(&mut tx, &name, id).await?.unwrap_or(0);
                return Err(name_exists_error(&name, other));
            }
            return Err(AppError::from(err));
        }
    }
    if let Some(sort_order) = input.sort_order {
        sqlx::query("UPDATE categories SET sort_order = $1 WHERE id = $2")
            .bind(sort_order)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let mut conn = pool.acquire().await?;
    get_category(&mut conn, id)
        .await?
        .ok_or_else(|| AppError::internal("load category after update", format!("id {id}")))
}

/// 删除分类：仍有物料引用时返回 409 `CATEGORY_IN_USE`；否则 204。
pub async fn delete_category(pool: &PgPool, id: i64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "CATEGORY_NOT_FOUND",
            format!("分类不存在：{id}"),
        ));
    }
    let part_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM parts WHERE category_id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if part_count > 0 {
        return Err(AppError::conflict(
            "CATEGORY_IN_USE",
            format!("该分类下还有 {part_count} 个物料，无法删除"),
        )
        .with_details(serde_json::json!({ "part_count": part_count })));
    }
    sqlx::query("DELETE FROM categories WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
