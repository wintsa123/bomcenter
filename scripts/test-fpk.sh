#!/usr/bin/env bash
# 用签名包或 CI 检出的同一组生命周期文件验证独立项目。
set -euo pipefail
tmp=$(mktemp -d)
if [[ -n ${1:-} ]]; then
  tar xzf "$1" -C "$tmp" cmd/main app.tgz
  tar xzf "$tmp/app.tgz" -C "$tmp" docker/docker-compose.yaml
else
  cp -r fpk/cmd fpk/app/docker "$tmp/"
fi
cd "$tmp"
export TRIM_APPDEST="$tmp" TRIM_APPNAME="bomcenter-test-${tmp##*.}"
TRIM_APPNAME=${TRIM_APPNAME,,}
export TRIM_TEMP_LOGFILE="$tmp/error.log"
TRIM_SERVICE_PORT=${TEST_PORT:-$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')}
export TRIM_SERVICE_PORT
# 首次注册入口只在测试机回环地址开放。
sed -i 's/"${TRIM_SERVICE_PORT:-18086}:8080"/"127.0.0.1:${TRIM_SERVICE_PORT:-18086}:8080"/' docker/docker-compose.yaml
compose() { docker compose -p "$TRIM_APPNAME" -f docker/docker-compose.yaml "$@"; }
trap 'compose down -v; cd /; rm -r -- "$tmp"' EXIT
stopped() {
  local rc=0
  cmd/main status || rc=$?
  [[ $rc == 3 ]]
}
compose create
stopped
cmd/main start
cmd/main status
compose stop bomcenter
stopped
cmd/main start
cmd/main status
cmd/main stop
stopped
# 端口冲突时不得误报运行中，释放端口后一次启动应恢复。
python3 - <<'PYTEST'
import os, socket, subprocess
with socket.socket() as sock:
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind(('127.0.0.1', int(os.environ['TRIM_SERVICE_PORT'])))
    sock.listen()
    assert subprocess.run(['cmd/main', 'start']).returncode == 1
    assert subprocess.run(['cmd/main', 'status']).returncode == 3
PYTEST
cmd/main start
cmd/main status
cmd/main stop
stopped
[[ -z $(compose ps --status running -q) ]]
if curl --noproxy '*' -fs --max-time 2 "http://127.0.0.1:$TRIM_SERVICE_PORT/" >/dev/null; then
  echo '停止后入口仍可访问' >&2
  exit 1
fi
echo "已验证 $(uname -m) 端口 $TRIM_SERVICE_PORT 的创建、首次启动、退出恢复、停止和状态码。"
