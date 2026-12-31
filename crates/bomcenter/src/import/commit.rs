//! 导入提交：在单个 PostgreSQL 事务内完成工程创建/覆盖/合并、分类与属性定义、
//! 物料 find_or_create 与 BOM 行合并。
//!
//! 约定：
//! - 事务内任何错误（含业务错误：409/404/400）都会回滚，不会留下半成品；
//! - 只有提交成功后才删除暂存文件；失败时暂存保留，可调整参数重试；
//! - `lines_created` = 实际插入的 BOM 行数；`lines_merged` = 因同一 part 合并不再
//!   新增的行数（创建/覆盖模式为“本次输入行数 - 实际插入行数”，合并模式为命中已有
//!   BOM 行并合并的次数）；`lines_removed` 仅覆盖模式非零（被清空的旧行数）。

use crate::api_types::{
    ImportCommitRequest, ImportCommitResponse, ImportMode, ImportWarning, PreviewRow,
};
use crate::domain::{attr, category, dedupe, designator};
use crate::error::AppError;
use crate::import::staging::{self, KIND_JLC, KIND_TABLE};
use crate::import::table::{self, analyze_table, merge_notes};
use crate::import::warning;
use crate::state::AppState;
use crate::util::now_iso;
use sqlx::{Postgres, PgConnection, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_COMMIT_WARNINGS_PER_CODE: usize = 20;
const UNNAMED_PART_VALUE: &str = "未命名物料";

#[derive(Default)]
struct Counters {
    parts_created: i64,
    parts_reused: i64,
    parts_updated: i64,
    lines_created: i64,
    lines_merged: i64,
}

/// 提交阶段提示收集器：同一 code 最多保留 20 条，避免刷屏。
#[derive(Default)]
struct CommitWarnings {
    warnings: Vec<ImportWarning>,
    counts: HashMap<&'static str, usize>,
}

impl CommitWarnings {
    fn push(&mut self, code: &'static str, message: impl Into<String>) {
        let count = self.counts.entry(code).or_insert(0);
        if *count >= MAX_COMMIT_WARNINGS_PER_CODE {
            return;
        }
        *count += 1;
        self.warnings.push(warning(None, "warn", code, message));
    }
}

#[derive(Debug, Clone)]
struct AttrDefRow {
    id: i64,
    label: String,
    data_type: String,
    unit: String,
}

struct RowAttr {
    def: AttrDefRow,
    value_text: String,
    value_num: Option<f64>,
}

struct MergedLine {
    part_id: i64,
    designators: Vec<String>,
    qty: i64,
    note: String,
    assembly: String,
    confirm_status: String,
    row_no: usize,
}

// ---------------------------------------------------------------------------
// 行 / 属性 / 分类预处理
// ---------------------------------------------------------------------------

/// 提交阶段的最终归一化：trim、value 回退、supplier_part 大写、位号规范化、qty 范围校验。
fn prepare_row(row: &PreviewRow) -> Result<PreviewRow, AppError> {
    if !(0..=table::MAX_QTY).contains(&row.qty) {
        return Err(AppError::bad_request(
            "INVALID_QTY",
            format!(
                "第 {} 行数量 {} 超出允许范围（0..={}）",
                row.row,
                row.qty,
                table::MAX_QTY
            ),
        ));
    }
    let mut out = PreviewRow::empty(row.row);
    out.source_ref = row.source_ref.clone();
    out.designators = designator::normalize_designators(row.designators.trim());
    out.qty = row.qty;
    out.value = row.value.trim().to_string();
    out.package = row.package.trim().to_string();
    out.mpn = row.mpn.trim().to_string();
    out.manufacturer = row.manufacturer.trim().to_string();
    out.supplier = row.supplier.trim().to_string();
    out.supplier_part = dedupe::normalize_supplier_part(row.supplier_part.trim());
    out.assembly = row.assembly.trim().to_string();
    out.confirm_status = row.confirm_status.trim().to_string();
    out.note = row.note.trim().to_string();
    out.description = row.description.trim().to_string();
    out.datasheet_url = row.datasheet_url.trim().to_string();
    out.category = row.category.trim().to_string();
    out.attributes = row.attributes.clone();
    // value 回退：mpn → supplier_part → “未命名物料”。
    if out.value.is_empty() {
        if !out.mpn.is_empty() {
            out.value = out.mpn.clone();
        } else if !out.supplier_part.is_empty() {
            out.value = out.supplier_part.clone();
        } else {
            out.value = UNNAMED_PART_VALUE.to_string();
        }
    }
    Ok(out)
}

async fn ensure_category(
    tx: &mut Transaction<'_, Postgres>,
    name: &str,
) -> Result<i64, AppError> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM categories WHERE name = $1")
        .bind(name)
        .fetch_optional(&mut **tx)
        .await?
    {
        return Ok(id);
    }
    let sort_order = category::sort_index(name);
    let result = sqlx::query_scalar::<_, i64>("INSERT INTO categories (name, sort_order) VALUES ($1, $2) RETURNING id")
        .bind(name)
        .bind(sort_order)
        .fetch_one(&mut **tx)
        .await?;
    Ok(result)
}

async fn ensure_attribute_def(
    tx: &mut Transaction<'_, Postgres>,
    key: &str,
    label: &str,
    data_type: &str,
    unit: &str,
    sort_order: i32,
) -> Result<AttrDefRow, AppError> {
    if let Some((id, existing_label, existing_type, existing_unit)) = sqlx::query_as::<
        _,
        (i64, String, String, String),
    >("SELECT id, label, data_type, unit FROM attribute_defs WHERE key = $1")
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(AttrDefRow {
            id,
            label: existing_label,
            data_type: existing_type,
            unit: existing_unit,
        });
    }
    let result = sqlx::query_scalar::<_, i64>(
        "INSERT INTO attribute_defs (key, label, data_type, unit, sort_order, filterable) VALUES ($1, $2, $3, $4, $5, TRUE) RETURNING id",
    )
    .bind(key)
    .bind(label)
    .bind(data_type)
    .bind(unit)
    .bind(sort_order)
    .fetch_one(&mut **tx)
    .await?;
    Ok(AttrDefRow {
        id: result,
        label: label.to_string(),
        data_type: data_type.to_string(),
        unit: unit.to_string(),
    })
}

/// 把行的属性（显示标签 → 值）转换为属性定义与值：过滤空值/`-`/`N/A`，
/// 同 key 只保留第一个非空值；未知属性按样本值推断 data_type/unit 并自动注册。
async fn prepare_attrs(
    tx: &mut Transaction<'_, Postgres>,
    attributes: &BTreeMap<String, String>,
) -> Result<Vec<RowAttr>, AppError> {
    let mut out: Vec<RowAttr> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (label, raw_value) in attributes {
        let value_text = raw_value.trim();
        if table::is_blank_attr_value(value_text) {
            continue;
        }
        let spec = attr::attr_spec(label);
        if !seen.insert(spec.key.clone()) {
            continue;
        }
        let (data_type, unit) = match spec.data_type {
            Some(dt) => (dt, spec.unit.unwrap_or("").to_string()),
            None => {
                let (dt, unit) = attr::suggest_data_type(&spec, value_text);
                (dt, unit)
            }
        };
        let label = if spec.label.is_empty() {
            label.trim().to_string()
        } else {
            spec.label.clone()
        };
        let def = ensure_attribute_def(tx, &spec.key, &label, data_type, &unit, spec.sort_order)
            .await?;
        let value_num = attr::compute_value_num(value_text, &def.data_type, &def.unit);
        out.push(RowAttr {
            def,
            value_text: value_text.to_string(),
            value_num,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 物料 find_or_create 与属性补齐
// ---------------------------------------------------------------------------

async fn apply_attrs_to_existing(
    tx: &mut Transaction<'_, Postgres>,
    part_id: i64,
    attrs: &[RowAttr],
    warnings: &mut CommitWarnings,
) -> Result<(), AppError> {
    let existing: Vec<(i64, String)> = sqlx::query_as(
        "SELECT attribute_id, value_text FROM part_attributes WHERE part_id = $1",
    )
    .bind(part_id)
    .fetch_all(&mut **tx)
    .await?;
    let existing: HashMap<i64, String> = existing.into_iter().collect();
    for attr in attrs {
        if let Some(old) = existing.get(&attr.def.id) {
            if old.trim() != attr.value_text.trim() {
                warnings.push(
                    "ATTR_CONFLICT",
                    format!(
                        "物料已有属性“{}”=“{}”，保留原值，未覆盖本次值“{}”",
                        attr.def.label, old, attr.value_text
                    ),
                );
            }
            continue;
        }
        sqlx::query(
            "INSERT INTO part_attributes (part_id, attribute_id, value_text, value_num) VALUES ($1, $2, $3, $4)",
        )
        .bind(part_id)
        .bind(attr.def.id)
        .bind(&attr.value_text)
        .bind(attr.value_num)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn find_or_create_part(
    tx: &mut Transaction<'_, Postgres>,
    row: &PreviewRow,
    category_id: i64,
    attrs: &[RowAttr],
    counters: &mut Counters,
    warnings: &mut CommitWarnings,
) -> Result<i64, AppError> {
    let dedupe_key = dedupe::dedupe_key(
        &row.value,
        &row.package,
        &row.mpn,
        &row.manufacturer,
        &row.supplier_part,
        category_id,
    );
    let mut existing = sqlx::query_as::<_, (i64, String, String, String, String, String, String, String, String)>(
        "SELECT id, value, package, mpn, manufacturer, supplier, supplier_part, description, datasheet_url FROM parts WHERE dedupe_key = $1",
    )
    .bind(&dedupe_key)
    .fetch_optional(&mut **tx)
    .await?;
    // 导入匹配：精确去重键未命中时，按立创料号 / MPN+封装 / 数值+封装+厂家 / 数值+封装
    // 回退匹配已有物料（优先已入库物料），避免同一颗料因品牌/分类/缺字段被重复创建。
    if existing.is_none() {
        if let Some(matched_id) = find_fallback_match(&mut **tx, row).await? {
            existing = sqlx::query_as::<_, (i64, String, String, String, String, String, String, String, String)>(
                "SELECT id, value, package, mpn, manufacturer, supplier, supplier_part, description, datasheet_url FROM parts WHERE id = $1",
            )
            .bind(matched_id)
            .fetch_optional(&mut **tx)
            .await?;
        }
    }

    if let Some(values) = existing {
        let part_id = values.0;
        let mut current = [
            values.1, values.2, values.3, values.4, values.5, values.6, values.7, values.8,
        ];
        let incoming = [
            &row.value,
            &row.package,
            &row.mpn,
            &row.manufacturer,
            &row.supplier,
            &row.supplier_part,
            &row.description,
            &row.datasheet_url,
        ];
        let mut changed = false;
        for index in 0..8 {
            if current[index].trim().is_empty() && !incoming[index].is_empty() {
                current[index] = incoming[index].clone();
                changed = true;
            }
        }
        if changed {
            let now = now_iso();
            sqlx::query(
                "UPDATE parts SET value = $1, package = $2, mpn = $3, manufacturer = $4, supplier = $5, supplier_part = $6, description = $7, datasheet_url = $8, updated_at = $9 WHERE id = $10",
            )
            .bind(&current[0])
            .bind(&current[1])
            .bind(&current[2])
            .bind(&current[3])
            .bind(&current[4])
            .bind(&current[5])
            .bind(&current[6])
            .bind(&current[7])
            .bind(&now)
            .bind(part_id)
            .execute(&mut **tx)
            .await?;
            counters.parts_updated += 1;
        }
        counters.parts_reused += 1;
        // 已有属性不覆盖，只补齐缺失 key；冲突给出 ATTR_CONFLICT 提示。
        apply_attrs_to_existing(tx, part_id, attrs, warnings).await?;
        return Ok(part_id);
    }

    let now = now_iso();
    let result = sqlx::query_scalar::<_, i64>(
        "INSERT INTO parts (dedupe_key, category_id, value, package, mpn, manufacturer, supplier, supplier_part, description, datasheet_url, created_at, updated_at, in_library) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 0) RETURNING id",
    )
    .bind(&dedupe_key)
    .bind(category_id)
    .bind(&row.value)
    .bind(&row.package)
    .bind(&row.mpn)
    .bind(&row.manufacturer)
    .bind(&row.supplier)
    .bind(&row.supplier_part)
    .bind(&row.description)
    .bind(&row.datasheet_url)
    .bind(&now)
    .bind(&now)
    .fetch_one(&mut **tx)
    .await?;
    let part_id = result;
    counters.parts_created += 1;
    for attr in attrs {
        sqlx::query(
            "INSERT INTO part_attributes (part_id, attribute_id, value_text, value_num) VALUES ($1, $2, $3, $4)",
        )
        .bind(part_id)
        .bind(attr.def.id)
        .bind(&attr.value_text)
        .bind(attr.value_num)
        .execute(&mut **tx)
        .await?;
    }
    Ok(part_id)
}

/// 回退匹配已有物料：按以下顺序查找，命中第一个非空规则即返回（优先已入库物料）。
/// 1. 立创料号（归一化后忽略大小写）
/// 2. MPN + 封装
/// 3. 数值 + 封装 + 厂家
/// 4. 数值 + 封装
async fn find_fallback_match(
    conn: &mut PgConnection,
    row: &PreviewRow,
) -> Result<Option<i64>, AppError> {
    async fn first_id(
        conn: &mut PgConnection,
        sql: &str,
        binds: &[&str],
    ) -> Result<Option<i64>, AppError> {
        let mut q = sqlx::query_scalar::<_, i64>(sql);
        for b in binds {
            q = q.bind(*b);
        }
        Ok(q.fetch_optional(&mut *conn).await?)
    }
    let supplier_part = row.supplier_part.trim();
    if !supplier_part.is_empty() {
        let found = first_id(
            conn,
            "SELECT id FROM parts WHERE supplier_part <> '' AND lower(trim(supplier_part)) = lower($1) ORDER BY in_library DESC, id ASC LIMIT 1",
            &[supplier_part],
        )
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    let mpn = row.mpn.trim();
    let package = row.package.trim();
    if !mpn.is_empty() && !package.is_empty() {
        let found = first_id(
            conn,
            "SELECT id FROM parts WHERE lower(trim(mpn)) = lower($1) AND lower(trim(package)) = lower($2) ORDER BY in_library DESC, id ASC LIMIT 1",
            &[mpn, package],
        )
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    let value = row.value.trim();
    if !value.is_empty() && !package.is_empty() && value != UNNAMED_PART_VALUE {
        let manufacturer = row.manufacturer.trim();
        if !manufacturer.is_empty() {
            let found = first_id(
                conn,
                "SELECT id FROM parts WHERE lower(trim(value)) = lower($1) AND lower(trim(package)) = lower($2) AND lower(trim(manufacturer)) = lower($3) ORDER BY in_library DESC, id ASC LIMIT 1",
                &[value, package, manufacturer],
            )
            .await?;
            if found.is_some() {
                return Ok(found);
            }
        }
        let found = first_id(
            conn,
            "SELECT id FROM parts WHERE lower(trim(value)) = lower($1) AND lower(trim(package)) = lower($2) AND in_library = 1 ORDER BY stock_qty DESC, id ASC LIMIT 1",
            &[value, package],
        )
        .await?;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// 工程模式
// ---------------------------------------------------------------------------

fn invalid_project_name() -> AppError {
    AppError::bad_request(
        "INVALID_PROJECT_NAME",
        "工程名称不能为空，且长度不能超过 100 个字符",
    )
}

fn require_target_project(target_project_id: Option<i64>, mode: &ImportMode) -> Result<i64, AppError> {
    target_project_id.ok_or_else(|| {
        AppError::bad_request(
            "TARGET_PROJECT_REQUIRED",
            format!("{} 模式需要提供 target_project_id", mode.as_str()),
        )
    })
}

async fn load_project(
    tx: &mut Transaction<'_, Postgres>,
    id: i64,
) -> Result<(i64, String), AppError> {
    sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM projects WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            AppError::not_found_code("PROJECT_NOT_FOUND", format!("目标工程 {id} 不存在"))
        })
}

/// 处理工程创建/覆盖/合并，返回 (project_id, project_name, lines_removed)。
async fn setup_project(
    tx: &mut Transaction<'_, Postgres>,
    req: &ImportCommitRequest,
    source_type: &str,
    source_file: &str,
) -> Result<(i64, String, i64), AppError> {
    let now = now_iso();
    let description = req.project.description.trim();
    match req.mode {
        ImportMode::Create => {
            let name = req.project.name.trim();
            if name.is_empty() || name.chars().count() > staging::MAX_PROJECT_NAME_LEN {
                return Err(invalid_project_name());
            }
            // 工程名按小写唯一索引去重。
            if let Some(existing_id) =
                sqlx::query_scalar::<_, i64>("SELECT id FROM projects WHERE lower(name) = lower($1)")
                    .bind(name)
                    .fetch_optional(&mut **tx)
                    .await?
            {
                return Err(AppError::conflict(
                    "PROJECT_NAME_EXISTS",
                    format!("工程“{name}”已存在"),
                )
                .with_details(serde_json::json!({ "existing_project_id": existing_id })));
            }
            let result = sqlx::query_scalar::<_, i64>(
                "INSERT INTO projects (name, description, source_type, source_file, status, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
            )
            .bind(name)
            .bind(description)
            .bind(source_type)
            .bind(source_file)
            .bind("active")
            .bind(&now)
            .bind(&now)
            .fetch_one(&mut **tx)
            .await?;
            Ok((result, name.to_string(), 0))
        }
        ImportMode::Replace => {
            let target = require_target_project(req.target_project_id, &req.mode)?;
            let (id, name) = load_project(tx, target).await?;
            crate::repo::projects::ensure_not_consumed(&mut **tx, id).await?;
            let removed = sqlx::query("DELETE FROM bom_items WHERE project_id = $1")
                .bind(id)
                .execute(&mut **tx)
                .await?
                .rows_affected() as i64;
            sqlx::query(
                "UPDATE projects SET source_type = $1, source_file = $2, description = CASE WHEN $3 <> '' THEN $4 ELSE description END, updated_at = $5 WHERE id = $6",
            )
            .bind(source_type)
            .bind(source_file)
            .bind(description)
            .bind(description)
            .bind(&now)
            .bind(id)
            .execute(&mut **tx)
            .await?;
            Ok((id, name, removed))
        }
        ImportMode::Merge => {
            let target = require_target_project(req.target_project_id, &req.mode)?;
            let (id, name) = load_project(tx, target).await?;
            crate::repo::projects::ensure_not_consumed(&mut **tx, id).await?;
            sqlx::query(
                "UPDATE projects SET source_type = $1, source_file = $2, description = CASE WHEN $3 <> '' THEN $4 ELSE description END, updated_at = $5 WHERE id = $6",
            )
            .bind(source_type)
            .bind(source_file)
            .bind(description)
            .bind(description)
            .bind(&now)
            .bind(id)
            .execute(&mut **tx)
            .await?;
            Ok((id, name, 0))
        }
    }
}

// ---------------------------------------------------------------------------
// BOM 行写入
// ---------------------------------------------------------------------------

async fn insert_bom_item(
    tx: &mut Transaction<'_, Postgres>,
    project_id: i64,
    line: &MergedLine,
) -> Result<i64, AppError> {
    let now = now_iso();
    let designators = line.designators.join(",");
    let result = sqlx::query_scalar::<_, i64>(
        "INSERT INTO bom_items (project_id, part_id, designators, qty, note, assembly, confirm_status, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(project_id)
    .bind(line.part_id)
    .bind(&designators)
    .bind(line.qty)
    .bind(&line.note)
    .bind(&line.assembly)
    .bind(&line.confirm_status)
    .bind(&now)
    .bind(&now)
    .fetch_one(&mut **tx)
    .await?;
    Ok(result)
}

/// 把内存中合并后的导入行写入项目 BOM：创建/覆盖直接插入；合并模式命中已有同 part
/// 行时更新（位号并集、数量相加、备注去重拼接、空字段补齐）。
async fn write_bom_lines(
    tx: &mut Transaction<'_, Postgres>,
    project_id: i64,
    lines: &[MergedLine],
    input_rows: usize,
    mode: &ImportMode,
    counters: &mut Counters,
    warnings: &mut CommitWarnings,
) -> Result<(), AppError> {
    match mode {
        ImportMode::Create | ImportMode::Replace => {
            counters.lines_created = lines.len() as i64;
            counters.lines_merged = input_rows as i64 - lines.len() as i64;
            for line in lines {
                insert_bom_item(tx, project_id, line).await?;
            }
        }
        ImportMode::Merge => {
            for line in lines {
                let existing = sqlx::query_as::<_, (i64, String, i64, String, String, String)>(
                    "SELECT id, designators, qty, note, assembly, confirm_status FROM bom_items WHERE project_id = $1 AND part_id = $2 ORDER BY id LIMIT 1",
                )
                .bind(project_id)
                .bind(line.part_id)
                .fetch_optional(&mut **tx)
                .await?;
                if let Some((id, old_designators, old_qty, old_note, old_assembly, old_confirm)) =
                    existing
                {
                    let new_designators = table::merge_designators(
                        &old_designators,
                        &line.designators.join(","),
                    );
                    let new_qty = old_qty + line.qty;
                    let new_note = merge_notes(&old_note, &line.note);
                    let new_assembly = if old_assembly.trim().is_empty() {
                        line.assembly.clone()
                    } else {
                        old_assembly
                    };
                    let new_confirm = if old_confirm.trim().is_empty() {
                        line.confirm_status.clone()
                    } else {
                        old_confirm
                    };
                    if !line.assembly.is_empty()
                        && !new_assembly.trim().is_empty()
                        && line.assembly != new_assembly
                    {
                        warnings.push(
                            "LINE_FIELD_CONFLICT",
                            format!("第 {} 行：物料已存在 BOM 行的装配状态不同，保留原值", line.row_no),
                        );
                    }
                    if !line.confirm_status.is_empty()
                        && !new_confirm.trim().is_empty()
                        && line.confirm_status != new_confirm
                    {
                        warnings.push(
                            "LINE_FIELD_CONFLICT",
                            format!(
                                "第 {} 行：物料已存在 BOM 行的确认状态不同，保留原值",
                                line.row_no
                            ),
                        );
                    }
                    let now = now_iso();
                    sqlx::query(
                        "UPDATE bom_items SET designators = $1, qty = $2, note = $3, assembly = $4, confirm_status = $5, updated_at = $6 WHERE id = $7",
                    )
                    .bind(&new_designators)
                    .bind(new_qty)
                    .bind(&new_note)
                    .bind(&new_assembly)
                    .bind(&new_confirm)
                    .bind(&now)
                    .bind(id)
                    .execute(&mut **tx)
                    .await?;
                    counters.lines_merged += 1;
                } else {
                    insert_bom_item(tx, project_id, line).await?;
                    counters.lines_created += 1;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 提交导入：读取暂存、重新生成待导入行，在单个事务内落库。
pub async fn commit_import(
    state: &AppState,
    req: ImportCommitRequest,
) -> Result<ImportCommitResponse, AppError> {
    let cfg = &state.cfg;
    staging::cleanup_staging(cfg);
    let staged = staging::load_staged(cfg, &req.preview.token)?;

    let (input_rows, preview_warnings) = import_rows(&staged, &req.preview)?;
    let source_type = staged.detected_format.clone();
    let source_file = staged.original_name.clone();
    let input_count = input_rows.len();

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|e| AppError::internal("begin import transaction", e))?;

    let (project_id, project_name, lines_removed) =
        setup_project(&mut tx, &req, &source_type, &source_file).await?;

    let (lines, mut counters, mut commit_warnings) = merge_parts(&mut tx, &input_rows).await?;

    write_bom_lines(
        &mut tx,
        project_id,
        &lines,
        input_count,
        &req.mode,
        &mut counters,
        &mut commit_warnings,
    )
    .await?;

    // PCB 3D 模型：create/replace 采用本次解析结果（BOM 文件没有 PCB 数据时清空旧模型）；
    // merge 仅在本次带 PCB 模型时更新，避免用纯 BOM 合并覆盖已有 3D 数据。
    let board_model_json: Option<String> = staged.board_model.as_ref().map(|v| v.to_string());
    match req.mode {
        ImportMode::Create | ImportMode::Replace => {
            sqlx::query("UPDATE projects SET board_model = $1 WHERE id = $2")
                .bind(&board_model_json)
                .bind(project_id)
                .execute(&mut *tx)
                .await?;
        }
        ImportMode::Merge => {
            if let Some(json) = &board_model_json {
                sqlx::query("UPDATE projects SET board_model = $1 WHERE id = $2")
                    .bind(json)
                    .bind(project_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }

    // 工程图片资产：replace 先清空旧资产；create 写入；merge 同 doc_uuid 替换、否则追加。
    if matches!(req.mode, ImportMode::Replace) {
        crate::repo::assets::delete_assets_for_project(&mut tx, project_id).await?;
    }
    let assets_saved: i64 = {
        let mut saved: i64 = 0;
        for meta in &staged.assets {
            let Some(data) = staging::load_asset_blob(cfg, &req.preview.token, &meta.key) else {
                continue;
            };
            let new_asset = crate::repo::assets::NewAsset {
                kind: meta.kind.clone(),
                name: meta.name.clone(),
                doc_uuid: meta.doc_uuid.clone(),
                mime: meta.mime.clone(),
                width: meta.width,
                height: meta.height,
                data,
            };
            match req.mode {
                ImportMode::Create | ImportMode::Replace => {
                    crate::repo::assets::insert_asset(&mut tx, project_id, &new_asset).await?;
                }
                ImportMode::Merge => {
                    crate::repo::assets::upsert_asset_by_doc_uuid(&mut tx, project_id, &new_asset)
                        .await?;
                }
            }
            saved += 1;
        }
        saved
    };

    let mut designator_union: HashSet<String> = HashSet::new();
    let mut total_qty: i64 = 0;
    for line in &lines {
        total_qty += line.qty;
        for d in &line.designators {
            designator_union.insert(d.clone());
        }
    }
    let designator_count = designator_union.len();

    tx.commit()
        .await
        .map_err(|e| AppError::internal("commit import transaction", e))?;

    // 只有提交成功后才删除暂存文件。
    staging::remove_staged(cfg, &req.preview.token);

    let mut warnings = preview_warnings;
    warnings.extend(commit_warnings.warnings);

    Ok(ImportCommitResponse {
        project_id,
        project_name,
        mode: req.mode,
        parts_created: counters.parts_created,
        parts_reused: counters.parts_reused,
        parts_updated: counters.parts_updated,
        lines_created: counters.lines_created,
        lines_merged: counters.lines_merged,
        lines_removed,
        designator_count,
        total_qty,
        assets_saved,
        warnings,
    })
}

async fn merge_parts(
    tx: &mut Transaction<'_, Postgres>,
    input_rows: &[PreviewRow],
) -> Result<(Vec<MergedLine>, Counters, CommitWarnings), AppError> {
    let mut counters = Counters::default();
    let mut commit_warnings = CommitWarnings::default();
    let mut lines: Vec<MergedLine> = Vec::new();
    let mut line_index: HashMap<i64, usize> = HashMap::new();

    for raw_row in input_rows {
        let row = prepare_row(raw_row)?;

        // 分类：行内 category（内置分类名）→ 缺失时按位号/文本推断 → 兜底默认分类。
        let category_name = if row.category.is_empty() {
            category::infer_category(
                None,
                &[],
                &row.designators,
                &format!("{} {}", row.value, row.description),
            )
            .to_string()
        } else {
            row.category.clone()
        };
        let category_name = if category_name.is_empty() {
            category::DEFAULT_CATEGORY.to_string()
        } else {
            category_name
        };
        let category_id = ensure_category(tx, &category_name).await?;

        // 属性定义与数值（未知属性按首个样本值推断类型/单位）。
        let attr_rows = prepare_attrs(tx, &row.attributes).await?;

        // 物料 find_or_create。
        let part_id = find_or_create_part(
            tx,
            &row,
            category_id,
            &attr_rows,
            &mut counters,
            &mut commit_warnings,
        )
        .await?;

        // 内存中按 part_id 合并本次导入的行。
        let mut designator_list = designator::parse_designators(&row.designators);
        designator_list.sort_by(|a, b| designator::natural_cmp(a, b));
        designator_list.dedup();
        match line_index.get(&part_id) {
            Some(&index) => {
                let line = &mut lines[index];
                line.designators.extend(designator_list);
                line.designators
                    .sort_by(|a, b| designator::natural_cmp(a, b));
                line.designators.dedup();
                line.qty += row.qty;
                line.note = merge_notes(&line.note, &row.note);
                if line.assembly.is_empty() {
                    line.assembly = row.assembly.clone();
                } else if !row.assembly.is_empty() && row.assembly != line.assembly {
                    commit_warnings.push(
                        "LINE_FIELD_CONFLICT",
                        format!(
                            "第 {} 行：同一物料的装配状态“{}”与先前行“{}”不一致，保留先出现的值",
                            row.row, row.assembly, line.assembly
                        ),
                    );
                }
                if line.confirm_status.is_empty() {
                    line.confirm_status = row.confirm_status.clone();
                } else if !row.confirm_status.is_empty()
                    && row.confirm_status != line.confirm_status
                {
                    commit_warnings.push(
                        "LINE_FIELD_CONFLICT",
                        format!(
                            "第 {} 行：同一物料的确认状态“{}”与先前行“{}”不一致，保留先出现的值",
                            row.row, row.confirm_status, line.confirm_status
                        ),
                    );
                }
            }
            None => {
                line_index.insert(part_id, lines.len());
                lines.push(MergedLine {
                    part_id,
                    designators: designator_list,
                    qty: row.qty,
                    note: row.note.clone(),
                    assembly: row.assembly.clone(),
                    confirm_status: row.confirm_status.clone(),
                    row_no: row.row,
                });
            }
        }
    }

    Ok((lines, counters, commit_warnings))
}

#[derive(serde::Serialize)]
pub struct LibraryResult {
    added: usize,
    skipped: usize,
    total_qty: i64,
    warnings: Vec<ImportWarning>,
}

fn import_rows(
    staged: &staging::StagedData,
    req: &crate::api_types::PreviewJsonRequest,
) -> Result<(Vec<PreviewRow>, Vec<ImportWarning>), AppError> {
    // 生成待导入行与预览阶段提示。
    let (input_rows, preview_warnings) = match staged.kind.as_str() {
        KIND_TABLE => {
            let table = staged
                .table
                .as_ref()
                .ok_or_else(|| AppError::internal("staging table missing", "暂存数据缺少表格内容"))?;
            let analyzed = analyze_table(
                table,
                req.sheet.as_deref(),
                req.header_row,
                req.mapping.as_ref(),
                req.attribute_columns.as_deref(),
            )?;
            (analyzed.rows, analyzed.warnings)
        }
        KIND_JLC => (
            staged.jlc_items.clone().unwrap_or_default(),
            staged.jlc_warnings.clone(),
        ),
        other => {
            return Err(AppError::internal(
                "staging kind unknown",
                format!("未知的暂存数据类型：{other}"),
            ));
        }
    };
    if input_rows.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "没有可导入的有效数据行，请检查表头/映射或文件内容",
        ));
    }

    Ok((input_rows, preview_warnings))
}

pub fn library_rows(
    state: &AppState, req: &crate::api_types::PreviewJsonRequest,
) -> Result<Vec<PreviewRow>, AppError> {
    let staged = staging::load_staged(&state.cfg, &req.token)?;
    Ok(import_rows(&staged, req)?.0)
}

#[derive(serde::Deserialize)]
pub struct LibraryRequest {
    #[serde(flatten)]
    preview: crate::api_types::PreviewJsonRequest,
    quantities: Option<Vec<i64>>,
}

pub async fn import_library(
    state: &AppState, req: LibraryRequest,
) -> Result<LibraryResult, AppError> {
    let staged = staging::load_staged(&state.cfg, &req.preview.token)?;
    let (mut rows, warnings) = import_rows(&staged, &req.preview)?;
    let restock = req.quantities.is_some();
    if let Some(quantities) = req.quantities {
        if quantities.len() != rows.len() {
            return Err(AppError::bad_request("INVALID_QTY", "入库数量必须与预览行一一对应"));
        }
        for (row, qty) in rows.iter_mut().zip(quantities) {
            row.qty = qty;
        }
    } else if staged.kind != KIND_TABLE || warnings.iter().any(|w| matches!(w.code.as_str(), "QTY_INVALID" | "QTY_MISSING")) {
        return Err(AppError::bad_request("INVALID_QTY", "请确认每种物料的实物数量"));
    }
    rows.retain(|row| row.qty != 0);
    if rows.is_empty() {
        return Err(AppError::bad_request("INVALID_QTY", "至少选择一种物料入库"));
    }
    let mut tx = state.db.begin().await?;
    let (lines, _, commit_warnings) = merge_parts(&mut tx, &rows).await?;
    let batch = uuid::Uuid::new_v4().to_string();
    let mut result = LibraryResult { added: 0, skipped: 0, total_qty: 0, warnings };
    result.warnings.extend(commit_warnings.warnings);
    for line in lines {
        if crate::repo::projects::stock_library_part(
            &mut tx, &batch, None, line.part_id, line.qty, restock,
        ).await? {
            result.added += 1;
            result.total_qty += line.qty;
        } else {
            result.skipped += 1;
        }
    }
    tx.commit().await?;
    staging::remove_staged(&state.cfg, &req.preview.token);
    Ok(result)
}
