#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

run_hook() {
  local hook="$1" mode="$2" base="$3"
  mkdir -p "$base/app" "$base/etc"
  TRIM_APPDEST="$base/app" TRIM_PKGETC="$base/etc" "$ROOT/fpk/cmd/$hook" "$mode"
}
read_password() {
  sed -n 's/^POSTGRES_PASSWORD=//p' "$1"
}

run_hook install_init fresh "$TMP/fresh"
run_hook install_callback fresh "$TMP/fresh"
fresh_file="$TMP/fresh/etc/bomcenter-docker.env"
fresh_password="$(read_password "$fresh_file")"
[[ "$fresh_password" =~ ^[0-9a-f]{64}$ ]]
[[ -L "$TMP/fresh/app/docker/.env" ]]
[[ "$(stat -c '%a' "$fresh_file")" == 600 ]]
run_hook install_callback fresh "$TMP/fresh"
[[ "$(read_password "$fresh_file")" == "$fresh_password" ]]

run_hook upgrade_init legacy "$TMP/upgrade"
run_hook upgrade_callback legacy "$TMP/upgrade"
upgrade_file="$TMP/upgrade/etc/bomcenter-docker.env"
upgrade_password="$(read_password "$upgrade_file")"
[[ "$upgrade_password" =~ ^[0-9a-f]{64}$ ]]
[[ "$(stat -c '%a' "$upgrade_file")" == 600 ]]
run_hook upgrade_callback legacy "$TMP/upgrade"
[[ "$(read_password "$upgrade_file")" == "$upgrade_password" ]]

printf 'FPK 数据库密码初始化与升级保留检查通过。\n'
