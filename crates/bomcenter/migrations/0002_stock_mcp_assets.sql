-- BOM 配件库 0.2.0：库存、工程状态（草稿/已扣减）、设置、工程图片资产
PRAGMA foreign_keys = ON;

-- 物料现有库存（手头实物数量，可为负：仅在允许负库存扣减时出现）
ALTER TABLE parts ADD COLUMN stock_qty INTEGER NOT NULL DEFAULT 0;

-- 工程状态：active = 正式工程（占用库存），draft = 草稿工程（不占用库存）
ALTER TABLE projects ADD COLUMN status TEXT NOT NULL DEFAULT 'active';
-- 是否已按 BOM 装配扣减库存（0 未扣减 / 1 已扣减）
ALTER TABLE projects ADD COLUMN stock_consumed INTEGER NOT NULL DEFAULT 0;
-- 最近一次装配扣减时间
ALTER TABLE projects ADD COLUMN consumed_at TEXT;

-- 库存流水（每次设置/调整/扣减/撤销都会写一条，按 batch_id 归组）
CREATE TABLE stock_movements (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id    TEXT    NOT NULL,
    part_id     INTEGER NOT NULL REFERENCES parts(id) ON DELETE CASCADE,
    project_id  INTEGER REFERENCES projects(id) ON DELETE SET NULL,
    delta       INTEGER NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('set', 'adjust', 'consume', 'unconsume')),
    note        TEXT    NOT NULL DEFAULT '',
    created_at  TEXT    NOT NULL
);
CREATE INDEX ix_stock_movements_part ON stock_movements(part_id, id DESC);
CREATE INDEX ix_stock_movements_batch ON stock_movements(batch_id);
CREATE INDEX ix_stock_movements_project ON stock_movements(project_id, id DESC);

-- 站点设置（key/value）
CREATE TABLE settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- 工程图片资产（嘉立创工程包内的原理图/PCB 预览图，直接存 BLOB 随数据卷备份）
CREATE TABLE project_assets (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id  INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL,
    name        TEXT    NOT NULL DEFAULT '',
    doc_uuid    TEXT    NOT NULL DEFAULT '',
    mime        TEXT    NOT NULL,
    width       INTEGER,
    height      INTEGER,
    byte_size   INTEGER NOT NULL,
    data        BLOB    NOT NULL,
    created_at  TEXT    NOT NULL
);
CREATE INDEX ix_project_assets_project ON project_assets(project_id, id);
