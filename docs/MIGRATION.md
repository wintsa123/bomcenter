# 从 SQLite 迁移到 PostgreSQL 16

以下命令适用于 0.3.0 的 SQLite 库和全新的 PostgreSQL 库。先按[快速开始](../README.md#快速开始)创建密码文件，暂不启动新应用，保留旧容器和镜像。迁移工具用 Python 标准库只读打开备份，事务内检查表行数与实物总量。迁移失败时保留备份并启动旧容器。

```bash
set -eo pipefail
umask 077
dc() { docker compose -f docker/docker-compose.yml "$@"; }
backup=$(mktemp -d)
echo "备份目录 $backup"
dc build bomcenter
dc up -d --wait db
dc run --rm --no-deps bomcenter --migrate-only
docker stop bomcenter
docker cp bomcenter:/data/. "$backup/"
python3 scripts/migrate-sqlite.py "$backup/bomcenter.db" | dc exec -T db psql -X -q -U bomcenter -d bomcenter
dc up -d --wait
```

## 核对迁移结果

确认应用和数据库健康，核对物料数、库存总量和工程数。确认无误前请保留原始数据卷和备份目录。

```bash
dc ps
dc exec -T db psql -U bomcenter -d bomcenter -c 'SELECT count(*) AS parts, coalesce(sum(stock_qty), 0) AS stock FROM parts; SELECT count(*) AS projects FROM projects;'
curl -fsS http://localhost:18086/api/health
```

后续备份请使用 [PostgreSQL 备份命令](../README.md#数据备份与离线部署)。
