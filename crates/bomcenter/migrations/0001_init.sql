-- BOM 配件库 initial schema
PRAGMA foreign_keys = ON;

CREATE TABLE categories (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT    NOT NULL UNIQUE,
    sort_order    INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE parts (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    dedupe_key     TEXT    NOT NULL UNIQUE,
    category_id    INTEGER NOT NULL REFERENCES categories(id) ON DELETE RESTRICT,
    value          TEXT    NOT NULL DEFAULT '',
    package        TEXT    NOT NULL DEFAULT '',
    mpn            TEXT    NOT NULL DEFAULT '',
    manufacturer   TEXT    NOT NULL DEFAULT '',
    supplier       TEXT    NOT NULL DEFAULT '',
    supplier_part  TEXT    NOT NULL DEFAULT '',
    description    TEXT    NOT NULL DEFAULT '',
    datasheet_url  TEXT    NOT NULL DEFAULT '',
    created_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX ix_parts_category ON parts(category_id);
CREATE INDEX ix_parts_manufacturer ON parts(manufacturer);
CREATE INDEX ix_parts_mpn ON parts(mpn);

CREATE TABLE attribute_defs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    key         TEXT    NOT NULL UNIQUE,
    label       TEXT    NOT NULL,
    data_type   TEXT    NOT NULL DEFAULT 'text' CHECK (data_type IN ('text', 'number')),
    unit        TEXT    NOT NULL DEFAULT '',
    sort_order  INTEGER NOT NULL DEFAULT 0,
    filterable  INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE part_attributes (
    part_id       INTEGER NOT NULL REFERENCES parts(id) ON DELETE CASCADE,
    attribute_id  INTEGER NOT NULL REFERENCES attribute_defs(id) ON DELETE CASCADE,
    value_text    TEXT    NOT NULL,
    value_num     REAL,
    PRIMARY KEY (part_id, attribute_id)
);
CREATE INDEX ix_part_attributes_text ON part_attributes(attribute_id, value_text);
CREATE INDEX ix_part_attributes_num ON part_attributes(attribute_id, value_num);

CREATE TABLE projects (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    description    TEXT    NOT NULL DEFAULT '',
    source_type    TEXT    NOT NULL DEFAULT 'manual',
    source_file    TEXT    NOT NULL DEFAULT '',
    created_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE bom_items (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id      INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    part_id         INTEGER NOT NULL REFERENCES parts(id) ON DELETE RESTRICT,
    designators     TEXT    NOT NULL DEFAULT '',
    qty             INTEGER NOT NULL DEFAULT 1 CHECK (qty >= 0),
    note            TEXT    NOT NULL DEFAULT '',
    assembly        TEXT    NOT NULL DEFAULT '',
    confirm_status  TEXT    NOT NULL DEFAULT '',
    created_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX ix_bom_items_project ON bom_items(project_id);
CREATE INDEX ix_bom_items_part ON bom_items(part_id);

-- 内置分类（sort_order 即固定展示顺序，后续可改名）
INSERT INTO categories (name, sort_order) VALUES
    ('电阻', 10),
    ('电容', 20),
    ('电感/变压器', 30),
    ('二极管/LED', 40),
    ('晶体管/MOS', 50),
    ('集成电路/模块', 60),
    ('连接器', 70),
    ('开关/按键', 80),
    ('晶振/振荡器', 90),
    ('传感器', 100),
    ('射频/天线', 110),
    ('保护器件', 120),
    ('机电/其他', 130);

-- 内置属性定义
INSERT INTO attribute_defs (key, label, data_type, unit, sort_order, filterable) VALUES
    ('voltage_rating',   '耐压',       'number', 'V', 10, 1),
    ('tolerance',        '容差',       'number', '%', 20, 1),
    ('tempco',           '温度系数',   'text',   '',  30, 1),
    ('power',            '功率',       'number', 'W', 40, 1),
    ('operating_temp',   '工作温度',   'text',   '',  50, 1),
    ('rated_voltage_max','最大额定电压','number', 'V', 60, 1),
    ('rated_current',    '额定电流',   'number', 'A', 70, 1),
    ('impedance',        '阻抗',       'number', 'Ω', 80, 1);
