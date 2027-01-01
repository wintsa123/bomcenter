#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CERT="${BOMCENTER_FPK_CERT:-$ROOT/../developer.crt}"
KEY="${BOMCENTER_FPK_KEY:-$ROOT/../developer.key}"
mkdir -p "$ROOT/dist"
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
    assert {'manifest', 'META-INF/checksums.json', 'META-INF/signature.json', 'app.tgz', 'cmd/install_init', 'cmd/install_callback', 'cmd/upgrade_init', 'cmd/upgrade_callback'} <= names
    manifest = archive.extractfile('manifest').read().decode()
    assert __import__('re').search(r'^version\s*=\s*0.5.3$', manifest, __import__('re').M)
    app = tarfile.open(fileobj=io.BytesIO(archive.extractfile('app.tgz').read()), mode='r:gz')
    app_names = set(app.getnames())
    assert {'docker/docker-compose.yaml', 'ui/config'} <= app_names
    compose = app.extractfile('docker/docker-compose.yaml').read().decode()
    assert '${POSTGRES_PASSWORD:-' in compose
print('FPK 原生签名包结构与数据库配置检查通过。')
PY
  sha256sum bomcenter.fpk > bomcenter.fpk.sha256
)
VERSION="$(awk -F= '$1 == "version" {gsub(/[[:space:]]/, "", $2); print $2; exit}' "$ROOT/fpk/manifest")"
cp "$ROOT/dist/bomcenter.fpk" "$ROOT/../bomcenter-$VERSION.fpk"
(cd "$ROOT/.." && sha256sum "bomcenter-$VERSION.fpk" > "bomcenter-$VERSION.fpk.sha256")
