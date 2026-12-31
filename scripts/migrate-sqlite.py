"""从停机备份迁移至刚初始化的 PostgreSQL。标准输出只供 psql -X 使用。"""
import sqlite3
import sys
from pathlib import Path

tables = "categories attribute_defs parts part_attributes projects bom_items stock_movements project_assets settings part_images".split()


def field(value):
    if value is None:
        return r"\N"
    if isinstance(value, bytes):
        return r"\\x" + value.hex()
    return str(value).replace("\\", "\\\\").replace("\n", r"\n").replace("\t", r"\t").replace("\r", r"\r")


def migrate(path):
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    db.execute("BEGIN")
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)] or db.execute("PRAGMA foreign_key_check").fetchone():
        raise ValueError("备份完整性检查失败")
    print(r"\set ON_ERROR_STOP on")
    print("BEGIN; LOCK TABLE " + ", ".join(tables) + " IN ACCESS EXCLUSIVE MODE;")
    print("DO $$ BEGIN IF " + " OR ".join(f"EXISTS(SELECT FROM {t})" for t in tables[2:]) +
          " OR EXISTS(SELECT FROM _sqlx_migrations WHERE version NOT IN (1, 2)) THEN RAISE EXCEPTION '目标库非空或版本不匹配'; END IF; END $$;")
    print("DELETE FROM attribute_defs; DELETE FROM categories;")
    for table in tables:
        rows = db.execute(f"SELECT * FROM {table}")
        columns = [c[0] for c in rows.description]
        if not all(c.isascii() and c.isidentifier() for c in columns):
            raise ValueError("列名异常")
        print(f"COPY {table} ({','.join(columns)}) FROM stdin;")
        count = 0
        for row in rows:
            print("\t".join(map(field, row)))
            count += 1
        print(r"\.")
        print(f"DO $$ BEGIN IF (SELECT count(*) FROM {table}) <> {count} THEN RAISE EXCEPTION '行数不匹配'; END IF; END $$;")
        if "id" in columns:
            print(f"SELECT setval(pg_get_serial_sequence('{table}','id'), coalesce(max(id),1), max(id) IS NOT NULL) FROM {table};")
        print(table, count, file=sys.stderr)
    stock = db.execute("SELECT coalesce(sum(stock_qty),0) FROM parts").fetchone()[0]
    print(f"DO $$ BEGIN IF (SELECT coalesce(sum(stock_qty),0) FROM parts) <> {int(stock)} THEN RAISE EXCEPTION '库存不匹配'; END IF; END $$;")
    print("COMMIT;")
    print("库存总数", stock, file=sys.stderr)


if __name__ == "__main__":
    migrate(Path(sys.argv[1]))
