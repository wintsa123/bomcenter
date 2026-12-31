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
import io
import tarfile
from pathlib import Path
package = Path('com.wintsa.bomcenter.fpk')
with tarfile.open(package, 'r:gz') as archive:
    files = [(member, archive.extractfile(member).read() if member.isfile() else None) for member in archive]
with tarfile.open(package, 'w:gz') as archive:
    for member, data in files:
        archive.addfile(member, io.BytesIO(data) if data is not None else None)
    archive.add('../fpk/app/ui', arcname='ui')
with tarfile.open(package, 'r:gz') as archive:
    assert 'manifest' in archive.getnames()
    assert 'ui/config' in archive.getnames()
    compose = tarfile.open(fileobj=archive.extractfile('app.tgz'), mode='r:gz')
    assert 'docker/docker-compose.yaml' in compose.getnames()
    assert 'ui/config' in compose.getnames()
print('FPK 结构和 Docker 项目检查通过。')
PY
  sha256sum com.wintsa.bomcenter.fpk > com.wintsa.bomcenter.fpk.sha256
)
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"
cp "$ROOT/dist/com.wintsa.bomcenter.fpk" "$ROOT/../com.wintsa.bomcenter-$VERSION.fpk"
(cd "$ROOT/.." && sha256sum "com.wintsa.bomcenter-$VERSION.fpk" > "com.wintsa.bomcenter-$VERSION.fpk.sha256")
