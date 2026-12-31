-- BOM 配料库 0.3.0：物料入库标记、物料图片缓存、工程 PCB 3D 模型
PRAGMA foreign_keys = ON;

-- 物料是否已入库（1 = 在物料库中显示；0 = 由工程导入生成、尚未加入物料库）
ALTER TABLE parts ADD COLUMN in_library INTEGER NOT NULL DEFAULT 1;
CREATE INDEX ix_parts_in_library ON parts(in_library);

-- 工程 PCB 3D 模型（JSON 文本；NULL 表示该工程没有可用的 PCB 数据）
ALTER TABLE projects ADD COLUMN board_model TEXT;

-- 物料图片缓存（由 LCSC/JLCPCB 抓取或用户上传；data 直接随数据卷备份）
CREATE TABLE part_images (
    part_id     INTEGER PRIMARY KEY REFERENCES parts(id) ON DELETE CASCADE,
    -- ok = 有图片；none = 查无图片；error = 抓取失败（稍后重试）
    status      TEXT    NOT NULL CHECK (status IN ('ok', 'none', 'error')),
    mime        TEXT    NOT NULL DEFAULT '',
    width       INTEGER,
    height      INTEGER,
    source_url  TEXT    NOT NULL DEFAULT '',
    -- jlc | upload
    source      TEXT    NOT NULL DEFAULT '',
    data        BLOB    NOT NULL,
    checked_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);
