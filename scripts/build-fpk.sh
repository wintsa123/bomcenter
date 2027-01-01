#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CERT="${BOMCENTER_FPK_CERT:-$ROOT/../developer.crt}"
KEY="${BOMCENTER_FPK_KEY:-$ROOT/../developer.key}"
mkdir -p "$ROOT/dist"
"$ROOT/scripts/test-fpk-db-env.sh"
(
  cd "$ROOT/dist"
  if ! output=$(fnpack build --directory ../fpk --cert "$CERT" --key "$KEY" 2>&1); then
    printf '%s\n' "$output" >&2
    exit 1
  fi
  printf '%s\n' "$output"
  [[ "$output" == *"Packing successfully"* ]] || { echo "fnpack 未生成有效包。" >&2; exit 1; }
  python3 - <<'PY'
import io, tarfile
from pathlib import Path
package = Path('bomcenter.fpk')
with tarfile.open(package, 'r:gz') as archive:
    names = set(archive.getnames())
    assert {'manifest', 'META-INF/checksums.json', 'META-INF/signature.json', 'app.tgz', 'cmd/ensure-db-env', 'cmd/install_init', 'cmd/install_callback', 'cmd/upgrade_init', 'cmd/upgrade_callback'} <= names
    manifest = archive.extractfile('manifest').read().decode()
    expected = __import__('re').search(r'^version\s*=\s*(.+)$', Path('../fpk/manifest').read_text(), __import__('re').M).group(1).strip()
    assert __import__('re').search(r'^version\s*=\s*' + __import__('re').escape(expected) + r'$', manifest, __import__('re').M)
    app = tarfile.open(fileobj=io.BytesIO(archive.extractfile('app.tgz').read()), mode='r:gz')
    app_names = set(app.getnames())
    assert {'docker/docker-compose.yaml', 'ui/config'} <= app_names
    compose = app.extractfile('docker/docker-compose.yaml').read().decode()
    assert '${POSTGRES_PASSWORD:' in compose
    assert '3ae5c7927d5e1b1032dbdcc2da3cc5236a89f94ec3a2924d0da6a40d7c770ac3' not in compose
print('FPK 原生签名包结构与数据库配置检查通过。')
PY
  sha256sum bomcenter.fpk > bomcenter.fpk.sha256
)
VERSION="$(awk -F= '$1 == "version" {gsub(/[[:space:]]/, "", $2); print $2; exit}' "$ROOT/fpk/manifest")"
cp "$ROOT/dist/bomcenter.fpk" "$ROOT/../bomcenter-$VERSION.fpk"
(cd "$ROOT/.." && sha256sum "bomcenter-$VERSION.fpk" > "bomcenter-$VERSION.fpk.sha256")
