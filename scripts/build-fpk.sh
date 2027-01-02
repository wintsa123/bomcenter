#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CERT="${BOMCENTER_FPK_CERT:-$ROOT/../developer.crt}"
KEY="${BOMCENTER_FPK_KEY:-$ROOT/../developer.key}"
VERSION="$(awk -F= '$1 == "version" {gsub(/[[:space:]]/, "", $2); print $2; exit}' "$ROOT/fpk/manifest")"
mkdir -p "$ROOT/dist"
(
  cd "$ROOT/dist"
  if ! output=$(fnpack build --directory ../fpk --cert "$CERT" --key "$KEY" 2>&1); then
    printf '%s\n' "$output" >&2
    exit 1
  fi
  printf '%s\n' "$output"
  [[ "$output" == *"Packing successfully"* ]] || { echo "fnpack 未生成有效包。" >&2; exit 1; }
  python3 - "$VERSION" <<'PY'
import io, json, re, sys, tarfile
from pathlib import Path
package = Path('bomcenter.fpk')
with tarfile.open(package, 'r:gz') as archive:
    names = set(archive.getnames())
    assert {'manifest', 'META-INF/checksums.json', 'META-INF/signature.json', 'app.tgz', 'cmd/install_init', 'cmd/install_callback', 'cmd/upgrade_init', 'cmd/upgrade_callback'} <= names
    manifest = archive.extractfile('manifest').read().decode()
    assert re.search(r'^version\s*=\s*' + re.escape(sys.argv[1]) + '$', manifest, re.M)
    assert archive.getmember('cmd/main').mode & 0o111
    assert 'docker' in json.load(archive.extractfile('config/privilege'))['join-groups']
    assert json.load(archive.extractfile('config/resource'))['docker-project']['projects'] == [{'name':'bomcenter','path':'docker'}]
    app = tarfile.open(fileobj=io.BytesIO(archive.extractfile('app.tgz').read()), mode='r:gz')
    app_names = set(app.getnames())
    assert {'docker/docker-compose.yaml', 'ui/config'} <= app_names
    compose = app.extractfile('docker/docker-compose.yaml').read().decode()
    assert '${POSTGRES_PASSWORD:-' in compose
print('FPK 原生签名包结构与数据库配置检查通过。')
PY
  if [[ ${1:-} == --test ]]; then
    bash "$ROOT/scripts/test-fpk.sh" "$ROOT/dist/bomcenter.fpk"
  fi
  sha256sum bomcenter.fpk > bomcenter.fpk.sha256
)
cp "$ROOT/dist/bomcenter.fpk" "$ROOT/../bomcenter-$VERSION.fpk"
(cd "$ROOT/.." && sha256sum "bomcenter-$VERSION.fpk" > "bomcenter-$VERSION.fpk.sha256")
