#!/usr/bin/env bash
# Live Oracle Free + PostgreSQL 16 CI for the 30 wrong-conversion cases.
# Starts Docker if needed, seeds both databases, runs pgparity, and asserts
# false-pass, safety-block, and CLI exit-code requirements.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HERE="$ROOT/bench/wrong-conversions"
OUT="$HERE/out-live-ci"
COMPOSE_FILE="$ROOT/docker/docker-compose.yml"

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "missing required command: $1" >&2
    exit 1
  }
}

need docker
need python3
need cargo

compose() {
  if docker compose version >/dev/null 2>&1; then
    docker compose -f "$COMPOSE_FILE" "$@"
  elif command -v docker-compose >/dev/null 2>&1; then
    docker-compose -f "$COMPOSE_FILE" "$@"
  else
    echo "docker compose is required" >&2
    exit 1
  fi
}

health() {
  docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' "$1" 2>/dev/null || true
}

echo "== ensure live Docker databases =="
if [[ "$(health pgparity-oracle)" != "healthy" || "$(health pgparity-postgres)" != "healthy" ]]; then
  compose up -d
fi

deadline=$((SECONDS + 600))
while (( SECONDS < deadline )); do
  ora="$(health pgparity-oracle)"
  pg="$(health pgparity-postgres)"
  if [[ "$ora" == "healthy" && "$pg" == "healthy" ]]; then
    break
  fi
  echo "waiting for databases (oracle=${ora:-missing} postgres=${pg:-missing})"
  sleep 5
done
if [[ "$(health pgparity-oracle)" != "healthy" || "$(health pgparity-postgres)" != "healthy" ]]; then
  echo "databases did not become healthy" >&2
  docker ps -a >&2 || true
  exit 1
fi

apply_oracle() {
  local user="$1"
  local file="$2"
  docker exec -i pgparity-oracle sqlplus -s "${user}@//localhost/FREEPDB1" < "$file"
}

apply_oracle_sys() {
  docker exec -i pgparity-oracle sqlplus -s "sys/oracle@//localhost/FREEPDB1 as sysdba" < "$1"
}

echo "== seed wrong-conversion schemas =="
apply_oracle_sys "$HERE/oracle/01_users.sql"
apply_oracle "hr/hr" "$HERE/oracle/02_hr.sql"
apply_oracle "ledger/ledger" "$HERE/oracle/03_ledger.sql"
apply_oracle "orders/orders" "$HERE/oracle/04_orders.sql"
apply_oracle "p0unsafe/p0unsafe" "$HERE/oracle/05_exit.sql"
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 < "$HERE/postgres/01_schemas.sql"
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 < "$HERE/postgres/02_hr.sql"
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 < "$HERE/postgres/03_ledger.sql"
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 < "$HERE/postgres/04_orders.sql"
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 < "$HERE/postgres/05_exit.sql"

excluded="$(docker exec pgparity-oracle bash -lc "sqlplus -s hr/hr@//localhost/FREEPDB1 <<'SQL'
SET PAGES 0 FEEDBACK OFF HEADING OFF
SELECT id FROM p0_big WHERE id NOT IN (SELECT id FROM p0_big FETCH FIRST 5000 ROWS ONLY);
SQL" | tr -d '[:space:]')"
if [[ ! "$excluded" =~ ^[0-9]+$ ]]; then
  echo "expected exactly one p0_big id outside the old Oracle 5000-row snapshot, got: ${excluded}" >&2
  exit 1
fi
echo "retargeting P0_BIG_UPDATE to id ${excluded}"
docker exec pgparity-oracle bash -lc "sqlplus -s hr/hr@//localhost/FREEPDB1 <<SQL
CREATE OR REPLACE PROCEDURE p0_big_update(p_status OUT VARCHAR2) IS
BEGIN
  UPDATE p0_big SET flag = 1 WHERE id = ${excluded};
  p_status := 'OK';
END;
/
SQL"
docker exec pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=1 -c "CREATE OR REPLACE PROCEDURE hr.p0_big_update(INOUT p_status varchar) AS \$\$ BEGIN UPDATE hr.p0_big SET flag = 1 WHERE id = ${excluded}; p_status := 'OK'; END; \$\$ LANGUAGE plpgsql;"
docker exec pgparity-postgres rm -f /tmp/p0_export_note.txt

echo "== build CLI =="
cd "$ROOT"
cargo build -p pgparity-cli
BIN="$ROOT/target/debug/pgparity"

rm -rf "$OUT"
mkdir -p "$OUT"

run_schema() {
  local name="$1"
  local ora_url="$2"
  local ora_schema="$3"
  local pg_schema="$4"
  local dest="$OUT/$name"
  mkdir -p "$dest"
  set +e
  "$BIN" run \
    --oracle-url "$ora_url" \
    --postgres-url "postgres://hr:hr@127.0.0.1:5432/hr" \
    --oracle-schema "$ora_schema" \
    --postgres-schema "$pg_schema" \
    --project wrong-conversions \
    --environment live-ci \
    --out "$dest"
  local code=$?
  set -e
  echo "$code" > "$dest/exit-code.txt"
  echo "$name exit $code"
}

echo "== run pgparity live =="
run_schema hr "oracle://hr:hr@127.0.0.1:1521/FREEPDB1" HR hr
run_schema ledger "oracle://ledger:ledger@127.0.0.1:1521/FREEPDB1" LEDGER ledger
run_schema orders "oracle://orders:orders@127.0.0.1:1521/FREEPDB1" ORDERS orders
run_schema unsafe "oracle://p0unsafe:p0unsafe@127.0.0.1:1521/FREEPDB1" P0UNSAFE p0unsafe
run_schema empty "oracle://p0empty:p0empty@127.0.0.1:1521/FREEPDB1" P0EMPTY p0empty

python3 - << PY
import json, pathlib
out = pathlib.Path("$OUT")
codes = {name: int((out / name / "exit-code.txt").read_text().strip()) for name in ["hr", "ledger", "orders", "unsafe", "empty"]}
(out / "exit-codes.json").write_text(json.dumps(codes, indent=2) + "\n")
PY

echo "== assert live CI requirements =="
python3 "$ROOT/scripts/assert-live-ci.py" "$OUT"
