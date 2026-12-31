//! 数据库访问层：按领域拆分为分类、属性、物料、工程、BOM 行、Facets 及查询解析辅助。
//!
//! 写操作的高层函数（`*_part`、`create_category` 等）自行开启事务；
//! 需要被其它写操作复用的底层函数（如 `find_or_create_part`、`upsert_attribute`）
//! 接收 `&mut PgConnection`，由调用方在事务中组合。

pub mod attributes;
pub mod assets;
pub mod categories;
pub mod facets;
pub mod images;
pub mod resources;
pub mod items;
pub mod parts;
pub mod projects;
pub mod query;
pub mod settings;
pub mod stock;

/// 判断 sqlx 错误是否为唯一约束冲突（UNIQUE constraint failed）。
pub fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .map(|d| d.is_unique_violation())
        .unwrap_or(false)
}
