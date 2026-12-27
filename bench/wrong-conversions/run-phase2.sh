#!/usr/bin/env bash
# Re-run the 30 wrong conversions against the Phase 2 engine.
# Does not overwrite the Phase 0 baseline or Phase 1 artifacts.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/out-phase2"
mkdir -p "$OUT"

apply_oracle() {
  local user="$1"
  local file="$2"
  docker exec -i pgparity-oracle sqlplus -s "${user}@//localhost/FREEPDB1" < "$file"
}

apply_oracle_sys() {
  docker exec -i pgparity-oracle sqlplus -s "sys/oracle@//localhost/FREEPDB1 as sysdba" < "$1"
}

echo "== install wrong-conversion schemas =="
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

# Keep the Phase 0 retarget so Case 4 still mutates the row that the old
# 5,000-row cutoff omitted. Phase 1 snapshots the full table.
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

echo "== build Phase 2 CLI =="
cd "$ROOT"
cargo build -p pgparity-cli
BIN="$ROOT/target/debug/pgparity"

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
    --environment docker \
    --out "$dest"
  local code=$?
  set -e
  echo "$code" > "$dest/exit-code.txt"
  echo "$name exit $code"
}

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

python3 "$HERE/scorecard-phase2.py" "$OUT"
echo "wrote $HERE/phase2-results.json"
