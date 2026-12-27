#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${ROOT}/bench/out"
mkdir -p "$OUT"

cd "$ROOT"
if ! command -v cargo >/dev/null; then
  echo "cargo is required" >&2
  exit 1
fi

cargo build -p pgparity-cli --release
BIN="$ROOT/target/release/pgparity"

echo "== offline demo benchmark =="
"$BIN" demo --out "$OUT/demo"

if docker compose -f "$ROOT/docker/docker-compose.yml" ps >/dev/null 2>&1; then
  echo "== live docker benchmark (if clones are healthy) =="
  if docker compose -f "$ROOT/docker/docker-compose.yml" ps --status running | grep -q oracle; then
    "$BIN" run \
      --oracle-url "oracle://hr:hr@127.0.0.1:1521/FREEPDB1" \
      --postgres-url "postgres://hr:hr@127.0.0.1:5432/hr" \
      --oracle-schema HR \
      --postgres-schema hr \
      --postgres-flavour community \
      --project hr-sample \
      --environment docker \
      --out "$OUT/live" || true
  fi
fi

python3 - << PY
import json, pathlib
out = pathlib.Path("$OUT/demo/pgparity-run.json")
report = json.loads(out.read_text())
s = report["summary"]
print("benchmark summary")
print(f"  total={s['total']} pass={s['passed']} fail={s['failed']} unsafe={s['unsafe_blocked']} error={s['errors']}")
print(f"  html={pathlib.Path('$OUT/demo/pgparity-report.html')}")
print(f"  junit={pathlib.Path('$OUT/demo/pgparity-junit.xml')}")
PY
