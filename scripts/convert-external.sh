#!/usr/bin/env bash
# Convert vendored external Oracle routines to PostgreSQL with Ora2Pg 25.x.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BENCH="$ROOT/bench/external-100"
UP="$BENCH/upstream"
OUT="$BENCH/converted"
CONF="$BENCH/ora2pg.conf"
WORK="$BENCH/out/convert-work"

if ! command -v ora2pg >/dev/null 2>&1; then
  echo "ora2pg is required for the external conversion step" >&2
  exit 1
fi

version="$(ora2pg --version 2>/dev/null | head -1 || true)"
echo "using $version"

rm -rf "$OUT" "$WORK"
mkdir -p "$OUT" "$WORK"

convert_package() {
  local name="$1"
  local spec="$2"
  local body="$3"
  local combined="$WORK/${name}.sql"
  cat "$spec" "$body" > "$combined"
  ora2pg -c "$CONF" -p -t PACKAGE -i "$combined" -o "$OUT/${name}.sql" > "$WORK/${name}.log" 2>&1 || true
  if [[ ! -s "$OUT/${name}.sql" ]]; then
    echo "ora2pg produced no output for package $name" >&2
    cat "$WORK/${name}.log" >&2 || true
    exit 1
  fi
  # Ora2Pg enables ON_ERROR_STOP, which would hide later objects after the first failure.
  sed -i 's/\\set ON_ERROR_STOP ON/\\set ON_ERROR_STOP OFF/' "$OUT/${name}.sql"
  echo "converted package $name"
}

convert_file() {
  local name="$1"
  local kind="$2"
  local src="$3"
  ora2pg -c "$CONF" -p -t "$kind" -i "$src" -o "$OUT/${name}.sql" > "$WORK/${name}.log" 2>&1 || true
  if [[ ! -s "$OUT/${name}.sql" ]]; then
    echo "ora2pg produced no output for $name" >&2
    cat "$WORK/${name}.log" >&2 || true
    exit 1
  fi
  sed -i 's/\\set ON_ERROR_STOP ON/\\set ON_ERROR_STOP OFF/' "$OUT/${name}.sql"
  echo "converted $kind $name"
}

for spec in "$UP/alexandria-plsql-utils/ora/"*.pks; do
  pkg="$(basename "$spec" .pks)"
  convert_package "$pkg" "$spec" "$UP/alexandria-plsql-utils/ora/${pkg}.pkb"
done

convert_package plutil "$UP/plutil/source/plutil.pks" "$UP/plutil/source/plutil.pkb"

for spec in "$UP/oos-utils/source/packages/"*.pks; do
  pkg="$(basename "$spec" .pks)"
  convert_package "$pkg" "$spec" "$UP/oos-utils/source/packages/${pkg}.pkb"
done

convert_package utils "$UP/oracle_plsql_utils/lib/utils.pks" "$UP/oracle_plsql_utils/lib/utils.pkb"

for spec in "$UP/plsql_utilities/"*/*.pks; do
  pkg="$(basename "$spec" .pks)"
  body="${spec%.pks}.pkb"
  # Upstream packages qualify names with &&compile_schema. Strip that so Ora2Pg
  # emits a normal package schema instead of a name that starts with a dot.
  sed -e 's/&&compile_schema\.\.//g' \
      -e 's/&&d_arr_arr_varchar2_udt/arr_arr_varchar2_udt/g' \
      -e 's/&&d_arr_arr_clob_udt/arr_arr_clob_udt/g' \
      -e 's/&&d_arr_varchar2_udt/arr_varchar2_udt/g' \
      -e 's/&&d_arr_clob_udt/arr_clob_udt/g' \
      "$spec" > "$WORK/${pkg}.pks"
  sed -e 's/&&compile_schema\.\.//g' \
      -e 's/&&d_arr_arr_varchar2_udt/arr_arr_varchar2_udt/g' \
      -e 's/&&d_arr_arr_clob_udt/arr_arr_clob_udt/g' \
      -e 's/&&d_arr_varchar2_udt/arr_varchar2_udt/g' \
      -e 's/&&d_arr_clob_udt/arr_clob_udt/g' \
      "$body" > "$WORK/${pkg}.pkb"
  convert_package "$pkg" "$WORK/${pkg}.pks" "$WORK/${pkg}.pkb"
done

# Utility files mix comments, overloads, synonyms, and grants.
# Package files convert as a whole. Standalone files are split into one routine per Ora2Pg input.
BENCH="$BENCH" python3 - << 'PY'
from pathlib import Path
import os, re
bench = Path(os.environ["BENCH"])
src_dir = bench / "upstream/oracle-developer-utilities"
work = bench / "out/convert-work"
work.mkdir(parents=True, exist_ok=True)
unit_re = re.compile(
    r"CREATE\s+(?:OR\s+REPLACE\s+)?(FUNCTION|PROCEDURE)\b.*?(?:\n/\s*(?:\n|$))",
    re.I | re.S,
)
manifest = []
for src in sorted(src_dir.glob("*.sql")):
    text = src.read_text(errors="ignore")
    if re.search(r"CREATE\s+(?:OR\s+REPLACE\s+)?PACKAGE\b", text, re.I):
        manifest.append(f"{src.stem}\tPACKAGE\t{src}")
        continue
    units = list(unit_re.finditer(text))
    if not units:
        raise SystemExit(f"no CREATE units in {src}")
    for idx, match in enumerate(units, start=1):
        kind = match.group(1).upper()
        dest = work / f"{src.stem}_{idx}.sql"
        dest.write_text(match.group(0))
        manifest.append(f"{src.stem}_{idx}\t{kind}\t{dest}")
(work / "utilities-manifest.txt").write_text("\n".join(manifest) + "\n")
print(f"utility conversion inputs: {len(manifest)}")
PY

while IFS=$'\t' read -r name kind src; do
  [[ -z "${name:-}" ]] && continue
  convert_file "$name" "$kind" "$src"
done < "$WORK/utilities-manifest.txt"

# Sample-schema routines are extracted so Ora2Pg sees one unit at a time.
BENCH="$BENCH" python3 - << 'PY'
from pathlib import Path
import os
root = Path(os.environ["BENCH"])
hr = (root / "upstream/db-sample-schemas/human_resources/hr_code.sql").read_text(errors="ignore")
oe = (root / "upstream/db-sample-schemas/order_entry/poe_v3.sql").read_text(errors="ignore")
work = root / "out/convert-work"
work.mkdir(parents=True, exist_ok=True)

def extract(text, kind, name):
    import re
    pat = re.compile(rf"CREATE OR REPLACE {kind}\s+{name}\b.*?(?:\n/\s*\n)", re.I | re.S)
    m = pat.search(text)
    if not m:
        raise SystemExit(f"could not extract {kind} {name}")
    return m.group(0)

(work / "secure_dml.sql").write_text(extract(hr, "PROCEDURE", "secure_dml"))
(work / "add_job_history.sql").write_text(extract(hr, "PROCEDURE", "add_job_history"))
(work / "get_phone_number_f.sql").write_text(extract(oe, "FUNCTION", "get_phone_number_f"))
print("extracted sample-schema routines")
PY

convert_file secure_dml PROCEDURE "$WORK/secure_dml.sql"
convert_file add_job_history PROCEDURE "$WORK/add_job_history.sql"
convert_file get_phone_number_f FUNCTION "$WORK/get_phone_number_f.sql"

# Sample HR tables, converted so add_job_history has a PostgreSQL target.
ora2pg -c "$CONF" -p -t TABLE -i "$UP/db-sample-schemas/human_resources/hr_create.sql" -o "$OUT/samplehr_tables.sql" > "$WORK/samplehr_tables.log" 2>&1 || true
if [[ -s "$OUT/samplehr_tables.sql" ]]; then
  sed -i 's/\\set ON_ERROR_STOP ON/\\set ON_ERROR_STOP OFF/' "$OUT/samplehr_tables.sql"
  echo "converted sample HR tables"
else
  echo "warning: Ora2Pg did not emit sample HR tables; the installer will create a minimal job_history table" >&2
fi

echo "converted files: $(find "$OUT" -name '*.sql' | wc -l)"
