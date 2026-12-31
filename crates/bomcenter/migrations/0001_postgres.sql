CREATE TABLE categories (
    id            BIGSERIAL PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
);

CREATE TABLE parts (
    id             BIGSERIAL PRIMARY KEY,
    dedupe_key     TEXT    NOT NULL UNIQUE,
    category_id    BIGINT NOT NULL REFERENCES categories(id) ON DELETE RESTRICT,
    value          TEXT    NOT NULL DEFAULT '',
    package        TEXT    NOT NULL DEFAULT '',
    mpn            TEXT    NOT NULL DEFAULT '',
    manufacturer   TEXT    NOT NULL DEFAULT '',
    supplier       TEXT    NOT NULL DEFAULT '',
    supplier_part  TEXT    NOT NULL DEFAULT '',
    description    TEXT    NOT NULL DEFAULT '',
    datasheet_url  TEXT    NOT NULL DEFAULT '',
    created_at     TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')),
    updated_at     TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
);
CREATE INDEX ix_parts_category ON parts(category_id);
CREATE INDEX ix_parts_manufacturer ON parts(manufacturer);
CREATE INDEX ix_parts_mpn ON parts(mpn);

CREATE TABLE attribute_defs (
    id          BIGSERIAL PRIMARY KEY,
    key         TEXT    NOT NULL UNIQUE,
    label       TEXT    NOT NULL,
    data_type   TEXT    NOT NULL DEFAULT 'text' CHECK (data_type IN ('text', 'number')),
    unit        TEXT    NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0,
    filterable BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE part_attributes (
    part_id       BIGINT NOT NULL REFERENCES parts(id) ON DELETE CASCADE,
    attribute_id  BIGINT NOT NULL REFERENCES attribute_defs(id) ON DELETE CASCADE,
    value_text    TEXT    NOT NULL,
    value_num     DOUBLE PRECISION,
    PRIMARY KEY (part_id, attribute_id)
);
CREATE INDEX ix_part_attributes_text ON part_attributes(attribute_id, value_text);
CREATE INDEX ix_part_attributes_num ON part_attributes(attribute_id, value_num);

CREATE TABLE projects (
    id             BIGSERIAL PRIMARY KEY,
    name           TEXT    NOT NULL,
    description    TEXT    NOT NULL DEFAULT '',
    source_type    TEXT    NOT NULL DEFAULT 'manual',
    source_file    TEXT    NOT NULL DEFAULT '',
    created_at     TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')),
    updated_at     TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
);

CREATE TABLE bom_items (
    id              BIGSERIAL PRIMARY KEY,
    project_id      BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    part_id         BIGINT NOT NULL REFERENCES parts(id) ON DELETE RESTRICT,
    designators     TEXT    NOT NULL DEFAULT '',
    qty             BIGINT NOT NULL DEFAULT 1 CHECK (qty >= 0),
    note            TEXT    NOT NULL DEFAULT '',
    assembly        TEXT    NOT NULL DEFAULT '',
    confirm_status  TEXT    NOT NULL DEFAULT '',
    created_at      TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')),
    updated_at      TEXT    NOT NULL DEFAULT (to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
);
CREATE INDEX ix_bom_items_project ON bom_items(project_id);
CREATE INDEX ix_bom_items_part ON bom_items(part_id);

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

INSERT INTO attribute_defs (key, label, data_type, unit, sort_order, filterable) VALUES
    ('voltage_rating',   '耐压',       'number', 'V', 10, TRUE),
    ('tolerance',        '容差',       'number', '%', 20, TRUE),
    ('tempco',           '温度系数',   'text',   '',  30, TRUE),
    ('power',            '功率',       'number', 'W', 40, TRUE),
    ('operating_temp',   '工作温度',   'text',   '',  50, TRUE),
    ('rated_voltage_max','最大额定电压','number', 'V', 60, TRUE),
    ('rated_current',    '额定电流',   'number', 'A', 70, TRUE),
    ('impedance',        '阻抗',       'number', 'Ω', 80, TRUE);

ALTER TABLE parts ADD COLUMN stock_qty BIGINT NOT NULL DEFAULT 0;

ALTER TABLE projects ADD COLUMN status TEXT NOT NULL DEFAULT 'active';

ALTER TABLE projects ADD COLUMN stock_consumed BIGINT NOT NULL DEFAULT 0;

ALTER TABLE projects ADD COLUMN consumed_at TEXT;

CREATE TABLE stock_movements (
    id          BIGSERIAL PRIMARY KEY,
    batch_id    TEXT    NOT NULL,
    part_id     BIGINT NOT NULL REFERENCES parts(id) ON DELETE CASCADE,
    project_id  BIGINT REFERENCES projects(id) ON DELETE SET NULL,
    delta       BIGINT NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('set', 'adjust', 'consume', 'unconsume')),
    note        TEXT    NOT NULL DEFAULT '',
    created_at  TEXT    NOT NULL
);
CREATE INDEX ix_stock_movements_part ON stock_movements(part_id, id DESC);
CREATE INDEX ix_stock_movements_batch ON stock_movements(batch_id);
CREATE INDEX ix_stock_movements_project ON stock_movements(project_id, id DESC);

CREATE TABLE settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE project_assets (
    id          BIGSERIAL PRIMARY KEY,
    project_id  BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL,
    name        TEXT    NOT NULL DEFAULT '',
    doc_uuid    TEXT    NOT NULL DEFAULT '',
    mime        TEXT    NOT NULL,
    width       BIGINT,
    height      BIGINT,
    byte_size   BIGINT NOT NULL,
    data        BYTEA    NOT NULL,
    created_at  TEXT    NOT NULL
);
CREATE INDEX ix_project_assets_project ON project_assets(project_id, id);

ALTER TABLE parts ADD COLUMN in_library BIGINT NOT NULL DEFAULT 1;
CREATE INDEX ix_parts_in_library ON parts(in_library);

ALTER TABLE projects ADD COLUMN board_model TEXT;

CREATE TABLE part_images (
    part_id     BIGINT PRIMARY KEY REFERENCES parts(id) ON DELETE CASCADE,
    
    status      TEXT    NOT NULL CHECK (status IN ('ok', 'none', 'error')),
    mime        TEXT    NOT NULL DEFAULT '',
    width       BIGINT,
    height      BIGINT,
    source_url  TEXT    NOT NULL DEFAULT '',
    
    source      TEXT    NOT NULL DEFAULT '',
    data        BYTEA    NOT NULL,
    checked_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);
CREATE UNIQUE INDEX projects_name_key ON projects(lower(name));

-- 只改变物料库可见性，保留工程关联、图片和流水。撤销扣减恢复库存时重新显示。
CREATE FUNCTION sync_library_stock() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.stock_qty IS DISTINCT FROM OLD.stock_qty THEN
        NEW.in_library := CASE WHEN NEW.stock_qty > 0 THEN 1 ELSE 0 END;
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER sync_library_stock BEFORE UPDATE OF stock_qty ON parts
    FOR EACH ROW EXECUTE FUNCTION sync_library_stock();
