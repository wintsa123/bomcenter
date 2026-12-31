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
    assert {'manifest', 'META-INF/checksums.json', 'META-INF/signature.json', 'app.tgz'} <= names
    app = tarfile.open(fileobj=io.BytesIO(archive.extractfile('app.tgz').read()), mode='r:gz')
    assert {'docker/docker-compose.yaml', 'ui/config'} <= set(app.getnames())
print('FPK 原生签名包结构检查通过。')
PY
  sha256sum bomcenter.fpk > bomcenter.fpk.sha256
)
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"
cp "$ROOT/dist/bomcenter.fpk" "$ROOT/../bomcenter-$VERSION.fpk"
(cd "$ROOT/.." && sha256sum "bomcenter-$VERSION.fpk" > "bomcenter-$VERSION.fpk.sha256")
