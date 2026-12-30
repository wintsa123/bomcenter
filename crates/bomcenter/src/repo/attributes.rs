//! 属性定义（attribute_defs）与属性值（part_attributes）的数据库访问。

use crate::api_types::{AttributeCreate, AttributeDef, AttributePatch};
use crate::domain::attr::compute_value_num;
use crate::error::AppError;
use crate::repo::is_unique_violation;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use std::collections::{BTreeMap, HashMap};

/// attribute_defs 表的行。
#[derive(Debug, Clone, FromRow)]
pub struct AttributeDefRow {
    pub id: i64,
    pub key: String,
    pub label: String,
    pub data_type: String,
    pub unit: String,
    pub sort_order: i32,
    pub filterable: bool,
}

impl AttributeDefRow {
    /// 转成 API 结构；`part_count` 为引用该属性的 part_attributes 行数。
    pub fn to_api(&self, part_count: i64) -> AttributeDef {
        AttributeDef {
            id: self.id,
            key: self.key.clone(),
            label: self.label.clone(),
            data_type: self.data_type.clone(),
            unit: self.unit.clone(),
            sort_order: self.sort_order,
            filterable: self.filterable,
            part_count,
        }
    }
}

/// 一条已解析定义的属性输入：`value = None` 表示删除该属性。
#[derive(Debug, Clone)]
pub struct ResolvedAttr {
    pub def: AttributeDefRow,
    pub value: Option<String>,
}

const DEF_COLUMNS: &str =
    "d.id, d.key, d.label, d.data_type, d.unit, d.sort_order, d.filterable";

#[derive(Debug, FromRow)]
struct CountRow {
    attribute_id: i64,
    cnt: i64,
}

/// 加载全部属性定义（不含 part_count），按 sort_order, id 排序。
pub async fn load_defs(conn: &mut SqliteConnection) -> Result<Vec<AttributeDefRow>, AppError> {
    let sql = format!(
        "SELECT {DEF_COLUMNS} FROM attribute_defs d ORDER BY d.sort_order ASC, d.id ASC"
    );
    let rows: Vec<AttributeDefRow> = sqlx::query_as(&sql).fetch_all(&mut *conn).await?;
    Ok(rows)
}

/// 按 id 查找属性定义。
pub async fn find_def_by_id(
    conn: &mut SqliteConnection,
    id: i64,
) -> Result<Option<AttributeDefRow>, AppError> {
    let sql = format!("SELECT {DEF_COLUMNS} FROM attribute_defs d WHERE d.id = ?");
    let row: Option<AttributeDefRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row)
}

/// 按 key 查找属性定义。
pub async fn find_def_by_key(
    conn: &mut SqliteConnection,
    key: &str,
) -> Result<Option<AttributeDefRow>, AppError> {
    let sql = format!("SELECT {DEF_COLUMNS} FROM attribute_defs d WHERE d.key = ?");
    let row: Option<AttributeDefRow> = sqlx::query_as(&sql)
        .bind(key)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row)
}

/// 列出全部属性定义，并附带引用计数（part_attributes 行数）。
pub async fn list_attributes(
    conn: &mut SqliteConnection,
) -> Result<Vec<AttributeDef>, AppError> {
    let defs = load_defs(conn).await?;
    let counts: Vec<CountRow> =
        sqlx::query_as("SELECT attribute_id, COUNT(*) AS cnt FROM part_attributes GROUP BY attribute_id")
            .fetch_all(&mut *conn)
            .await?;
    let count_map: HashMap<i64, i64> = counts.into_iter().map(|r| (r.attribute_id, r.cnt)).collect();
    Ok(defs
        .into_iter()
        .map(|d| {
            let c = *count_map.get(&d.id).unwrap_or(&0);
            d.to_api(c)
        })
        .collect())
}

/// 属性 key 只允许字母、数字和下划线且非空。
pub fn is_valid_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_data_type(raw: &str) -> Result<String, AppError> {
    let t = raw.trim();
    if t == "text" || t == "number" {
        Ok(t.to_string())
    } else {
        Err(AppError::bad_request(
            "INVALID_DATA_TYPE",
            format!("属性数据类型只能是 text 或 number：{raw}"),
        ))
    }
}

fn key_exists_error(key: &str) -> AppError {
    AppError::conflict("ATTRIBUTE_KEY_EXISTS", format!("属性键已存在：{key}"))
        .with_details(serde_json::json!({ "key": key }))
}

/// 新建属性定义。
pub async fn create_attribute(
    pool: &SqlitePool,
    input: &AttributeCreate,
) -> Result<AttributeDef, AppError> {
    let label = input.label.trim();
    if label.is_empty() {
        return Err(AppError::bad_request(
            "ATTRIBUTE_LABEL_REQUIRED",
            "属性名称不能为空",
        ));
    }
    // 复用领域规则：内置属性给出规范 key / 数据类型 / 单位 / 排序；未知属性给出 slug key
    let spec = crate::domain::attr::attr_spec(label);
    let key = match &input.key {
        Some(k) => k.trim().to_string(),
        None => spec.key.clone(),
    };
    if !is_valid_key(&key) {
        return Err(AppError::bad_request(
            "INVALID_ATTRIBUTE_KEY",
            format!("属性键只能包含字母、数字和下划线且不能为空：{key}"),
        ));
    }
    let data_type = match &input.data_type {
        Some(dt) => validate_data_type(dt)?,
        None => spec.data_type.unwrap_or("text").to_string(),
    };
    let unit = match &input.unit {
        Some(u) => u.trim().to_string(),
        None => spec.unit.unwrap_or("").to_string(),
    };
    let sort_order = input.sort_order.unwrap_or(spec.sort_order);
    let filterable = input.filterable.unwrap_or(true);

    let mut tx = pool.begin().await?;
    if find_def_by_key(&mut tx, &key).await?.is_some() {
        return Err(key_exists_error(&key));
    }
    let res = sqlx::query(
        "INSERT INTO attribute_defs (key, label, data_type, unit, sort_order, filterable) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&key)
    .bind(label)
    .bind(&data_type)
    .bind(&unit)
    .bind(sort_order)
    .bind(filterable)
    .execute(&mut *tx)
    .await;
    let res = match res {
        Ok(r) => r,
        Err(err) if is_unique_violation(&err) => return Err(key_exists_error(&key)),
        Err(err) => return Err(AppError::from(err)),
    };
    let id = res.last_insert_rowid();
    tx.commit().await?;
    Ok(AttributeDef {
        id,
        key,
        label: label.to_string(),
        data_type,
        unit,
        sort_order,
        filterable,
        part_count: 0,
    })
}

/// 修改属性定义（不允许改 key）。data_type 或 unit 变化时重算全部 part_attributes.value_num。
pub async fn update_attribute(
    pool: &SqlitePool,
    id: i64,
    input: &AttributePatch,
) -> Result<AttributeDef, AppError> {
    let mut tx = pool.begin().await?;
    let existing = find_def_by_id(&mut tx, id).await?.ok_or_else(|| {
        AppError::not_found_code("ATTRIBUTE_NOT_FOUND", format!("属性不存在：{id}"))
    })?;

    let label = match &input.label {
        Some(raw) => {
            let t = raw.trim();
            if t.is_empty() {
                return Err(AppError::bad_request(
                    "ATTRIBUTE_LABEL_REQUIRED",
                    "属性名称不能为空",
                ));
            }
            t.to_string()
        }
        None => existing.label.clone(),
    };
    let data_type = match &input.data_type {
        Some(dt) => validate_data_type(dt)?,
        None => existing.data_type.clone(),
    };
    let unit = match &input.unit {
        Some(u) => u.trim().to_string(),
        None => existing.unit.clone(),
    };
    let sort_order = input.sort_order.unwrap_or(existing.sort_order);
    let filterable = input.filterable.unwrap_or(existing.filterable);

    sqlx::query(
        "UPDATE attribute_defs SET label = ?, data_type = ?, unit = ?, sort_order = ?, filterable = ? WHERE id = ?",
    )
    .bind(&label)
    .bind(&data_type)
    .bind(&unit)
    .bind(sort_order)
    .bind(filterable)
    .bind(id)
    .execute(&mut *tx)
    .await?;

    // 数据类型或单位变化：重算该属性所有物料属性值的 value_num
    if data_type != existing.data_type || unit != existing.unit {
        recompute_values(&mut tx, id, &data_type, &unit).await?;
    }

    let part_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM part_attributes WHERE attribute_id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;

    Ok(AttributeDef {
        id,
        key: existing.key,
        label,
        data_type,
        unit,
        sort_order,
        filterable,
        part_count,
    })
}

/// 删除属性定义；级联删除 part_attributes（这里显式删除，避免依赖 PRAGMA）。
pub async fn delete_attribute(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM attribute_defs WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found_code(
            "ATTRIBUTE_NOT_FOUND",
            format!("属性不存在：{id}"),
        ));
    }
    sqlx::query("DELETE FROM part_attributes WHERE attribute_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM attribute_defs WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, FromRow)]
struct ValueTextRow {
    part_id: i64,
    value_text: String,
}

/// 按新的 data_type / unit 重算某属性全部物料的 value_num。
pub async fn recompute_values(
    conn: &mut SqliteConnection,
    attribute_id: i64,
    data_type: &str,
    unit: &str,
) -> Result<(), AppError> {
    let rows: Vec<ValueTextRow> = sqlx::query_as(
        "SELECT part_id, value_text FROM part_attributes WHERE attribute_id = ? ORDER BY part_id ASC",
    )
    .bind(attribute_id)
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let num = compute_value_num(&row.value_text, data_type, unit);
        sqlx::query(
            "UPDATE part_attributes SET value_num = ? WHERE part_id = ? AND attribute_id = ?",
        )
        .bind(num)
        .bind(row.part_id)
        .bind(attribute_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// 把 PartInput.attributes 解析成属性定义 + 规范化后的值（trim、空串视为删除）。
/// 任何未知 key 立即返回 400 `UNKNOWN_ATTRIBUTE`（details.key）。
pub async fn resolve_input_attributes(
    conn: &mut SqliteConnection,
    attrs: Option<&BTreeMap<String, Option<String>>>,
) -> Result<Vec<ResolvedAttr>, AppError> {
    let mut out = Vec::new();
    let Some(map) = attrs else {
        return Ok(out);
    };
    for (key, raw) in map {
        let key_trim = key.trim();
        let def = find_def_by_key(conn, key_trim).await?.ok_or_else(|| {
            AppError::bad_request("UNKNOWN_ATTRIBUTE", format!("未知的属性：{key}"))
                .with_details(serde_json::json!({ "key": key }))
        })?;
        let value = raw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push(ResolvedAttr { def, value });
    }
    Ok(out)
}

/// 写入（覆盖）单个属性值，value_num 由领域规则计算。
pub async fn upsert_attribute(
    conn: &mut SqliteConnection,
    part_id: i64,
    def: &AttributeDefRow,
    value_text: &str,
) -> Result<(), AppError> {
    let num = compute_value_num(value_text, &def.data_type, &def.unit);
    sqlx::query(
        "INSERT INTO part_attributes (part_id, attribute_id, value_text, value_num) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT(part_id, attribute_id) \
         DO UPDATE SET value_text = excluded.value_text, value_num = excluded.value_num",
    )
    .bind(part_id)
    .bind(def.id)
    .bind(value_text)
    .bind(num)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 删除单个物料的某个属性值。
pub async fn delete_attribute_value(
    conn: &mut SqliteConnection,
    part_id: i64,
    attribute_id: i64,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM part_attributes WHERE part_id = ? AND attribute_id = ?")
        .bind(part_id)
        .bind(attribute_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// 按“有值则 upsert、空值则删除”的语义写入一批属性。
pub async fn apply_attribute_changes(
    conn: &mut SqliteConnection,
    part_id: i64,
    attrs: &[ResolvedAttr],
) -> Result<(), AppError> {
    for attr in attrs {
        match &attr.value {
            Some(v) => upsert_attribute(conn, part_id, &attr.def, v).await?,
            None => delete_attribute_value(conn, part_id, attr.def.id).await?,
        }
    }
    Ok(())
}

/// 某物料现有属性值的 key 集合（用于复用物料时只添加缺失属性）。
pub async fn existing_attribute_keys(
    conn: &mut SqliteConnection,
    part_id: i64,
) -> Result<HashMap<i64, String>, AppError> {
    #[derive(FromRow)]
    struct Row {
        attribute_id: i64,
        key: String,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT pa.attribute_id, d.key FROM part_attributes pa \
         JOIN attribute_defs d ON d.id = pa.attribute_id WHERE pa.part_id = ?",
    )
    .bind(part_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(|r| (r.attribute_id, r.key)).collect())
}

/// 删除某物料的全部属性值（删除物料前使用，避免依赖外键级联）。
pub async fn delete_all_values(conn: &mut SqliteConnection, part_id: i64) -> Result<(), AppError> {
    sqlx::query("DELETE FROM part_attributes WHERE part_id = ?")
        .bind(part_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// 便于外部（如导入模块）在事务内确认属性定义存在时使用的辅助：
/// 若 key 不存在返回 400 `UNKNOWN_ATTRIBUTE`。
pub async fn require_def_by_key(
    conn: &mut SqliteConnection,
    key: &str,
) -> Result<AttributeDefRow, AppError> {
    find_def_by_key(conn, key).await?.ok_or_else(|| {
        AppError::bad_request("UNKNOWN_ATTRIBUTE", format!("未知的属性：{key}"))
            .with_details(serde_json::json!({ "key": key }))
    })
}
