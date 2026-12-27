#!/usr/bin/env bash
# Install, convert, run, and audit the 100+ external Oracle routine benchmark.
# Each package is installed in its own Oracle user so pairing cannot steal a
# PostgreSQL routine that belongs to a different package.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BENCH="$ROOT/bench/external-100"
UP="$BENCH/upstream"
OUT="$BENCH/out"
CONV="$BENCH/converted"

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "missing required command: $1" >&2
    exit 1
  }
}

need docker
need python3
need cargo
need ora2pg

health() {
  docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' "$1" 2>/dev/null || true
}

if [[ "$(health pgparity-oracle)" != "healthy" || "$(health pgparity-postgres)" != "healthy" ]]; then
  echo "live Docker databases are not healthy; start docker/docker-compose.yml first" >&2
  exit 1
fi

mkdir -p "$OUT"
python3 "$ROOT/scripts/build-external-inventory.py"

oracle_sys() {
  docker exec -i pgparity-oracle sqlplus -s "sys/oracle@//localhost/FREEPDB1 as sysdba"
}

oracle_install() {
  local user="$1"
  local file="$2"
  docker cp "$file" "pgparity-oracle:/tmp/ext_install.sql"
  docker exec pgparity-oracle bash -lc "sqlplus -s ${user}@//localhost/FREEPDB1 <<'SQL'
SET DEFINE OFF
WHENEVER SQLERROR CONTINUE
@/tmp/ext_install.sql
SQL" >> "$OUT/install.log" 2>&1 || true
}

create_user() {
  local user="$1"
  local pass="$2"
  oracle_sys << SQL
WHENEVER SQLERROR CONTINUE
BEGIN EXECUTE IMMEDIATE 'DROP USER ${user} CASCADE'; EXCEPTION WHEN OTHERS THEN NULL; END;
/
CREATE USER ${user} IDENTIFIED BY ${pass};
GRANT CONNECT, RESOURCE, CREATE SESSION, CREATE TABLE, CREATE PROCEDURE, CREATE TYPE, CREATE VIEW, CREATE TRIGGER, CREATE SEQUENCE, CREATE SYNONYM, UNLIMITED TABLESPACE TO ${user};
GRANT EXECUTE ON SYS.DBMS_CRYPTO TO ${user};
GRANT EXECUTE ON SYS.DBMS_LOCK TO ${user};
SQL
}

subst_plsql_utilities() {
  local src="$1"
  local dest="$2"
  sed -e 's/&&compile_schema\.\.//g' \
      -e 's/&&d_arr_arr_varchar2_udt/arr_arr_varchar2_udt/g' \
      -e 's/&&d_arr_arr_clob_udt/arr_arr_clob_udt/g' \
      -e 's/&&d_arr_varchar2_udt/arr_varchar2_udt/g' \
      -e 's/&&d_arr_clob_udt/arr_clob_udt/g' \
      "$src" > "$dest"
}

echo "== recreate benchmark Oracle users =="
: > "$OUT/install.log"
create_user ext ext
create_user samplehr samplehr
create_user sampleoe sampleoe

# Package users are named after the upstream package so discover stays isolated.
PACKAGES=()
for spec in "$UP/alexandria-plsql-utils/ora/"*.pks; do
  PACKAGES+=("$(basename "$spec" .pks)")
done
PACKAGES+=(plutil oos_util oos_util_string oos_util_date oos_util_validation oos_util_bit oos_util_lob oos_util_crypto oos_util_totp oos_util_web utils app_csv_pkg app_lob app_parameter as_zip perlish_util_pkg counter csort merge_counter stk timer)

for pkg in "${PACKAGES[@]}"; do
  user="$(echo "$pkg" | tr '[:lower:]' '[:upper:]')"
  pass="$(echo "$pkg" | tr '[:upper:]' '[:lower:]')"
  create_user "$user" "$pass"
done

echo "== install shared types and prerequisite packages =="
# Alexandria types live in every Alexandria package user.
for spec in "$UP/alexandria-plsql-utils/ora/"*.pks; do
  user="$(basename "$spec" .pks | tr '[:lower:]' '[:upper:]')"
  pass="$(basename "$spec" .pks)"
  oracle_install "${pass}/${pass}" "$UP/alexandria-plsql-utils/setup/types.sql"
done

# string_util_pkg and regexp_util_pkg are installed in their own users, then
# granted to dependents through synonyms.
oracle_install string_util_pkg/string_util_pkg "$UP/alexandria-plsql-utils/ora/string_util_pkg.pks"
oracle_install string_util_pkg/string_util_pkg "$UP/alexandria-plsql-utils/ora/string_util_pkg.pkb"
oracle_install regexp_util_pkg/regexp_util_pkg "$UP/alexandria-plsql-utils/ora/regexp_util_pkg.pks"
oracle_install regexp_util_pkg/regexp_util_pkg "$UP/alexandria-plsql-utils/ora/regexp_util_pkg.pkb"
oracle_sys << 'SQL'
GRANT EXECUTE ON STRING_UTIL_PKG.STRING_UTIL_PKG TO DATE_UTIL_PKG, ENCODE_UTIL_PKG, FILE_UTIL_PKG, RANDOM_UTIL_PKG, URI_TEMPLATE_UTIL_PKG, XML_UTIL_PKG;
GRANT EXECUTE ON REGEXP_UTIL_PKG.REGEXP_UTIL_PKG TO VALIDATION_UTIL_PKG;
SQL
for dep in date_util_pkg encode_util_pkg file_util_pkg random_util_pkg uri_template_util_pkg xml_util_pkg; do
  oracle_sys << SQL
CREATE SYNONYM ${dep}.string_util_pkg FOR string_util_pkg.string_util_pkg;
SQL
done
oracle_sys << 'SQL'
CREATE SYNONYM validation_util_pkg.regexp_util_pkg FOR regexp_util_pkg.regexp_util_pkg;
SQL

echo "== install packages into isolated users =="
for spec in "$UP/alexandria-plsql-utils/ora/"*.pks; do
  pkg="$(basename "$spec" .pks)"
  [[ "$pkg" == "string_util_pkg" || "$pkg" == "regexp_util_pkg" ]] && continue
  oracle_install "${pkg}/${pkg}" "$spec"
  oracle_install "${pkg}/${pkg}" "$UP/alexandria-plsql-utils/ora/${pkg}.pkb"
done

oracle_install plutil/plutil "$UP/plutil/source/plutil.pks"
oracle_install plutil/plutil "$UP/plutil/source/plutil.pkb"

oracle_install oos_util/oos_util "$UP/oos-utils/source/tables/oos_util_values.sql"
oracle_install oos_util/oos_util "$UP/oos-utils/source/packages/oos_util.pks"
oracle_install oos_util/oos_util "$UP/oos-utils/source/packages/oos_util.pkb"
oracle_sys << 'SQL'
GRANT EXECUTE ON OOS_UTIL.OOS_UTIL TO OOS_UTIL_STRING, OOS_UTIL_LOB, OOS_UTIL_WEB;
SQL
for pkg in oos_util_string oos_util_date oos_util_validation oos_util_bit oos_util_lob oos_util_crypto oos_util_totp oos_util_web; do
  user="$(echo "$pkg" | tr '[:lower:]' '[:upper:]')"
  if [[ "$pkg" == "oos_util_string" || "$pkg" == "oos_util_lob" || "$pkg" == "oos_util_web" ]]; then
    oracle_install "${pkg}/${pkg}" "$UP/oos-utils/source/tables/oos_util_values.sql"
    oracle_sys << SQL
CREATE SYNONYM ${user}.oos_util FOR oos_util.oos_util;
SQL
  fi
  oracle_install "${pkg}/${pkg}" "$UP/oos-utils/source/packages/${pkg}.pks"
  oracle_install "${pkg}/${pkg}" "$UP/oos-utils/source/packages/${pkg}.pkb"
done

python3 - << PY
from pathlib import Path
text = Path("$UP/oracle_plsql_utils/lib/install_utils.sql").read_text(errors="ignore")
start = text.index("CREATE TABLE log_lines")
end = text.index("PROMPT Packages creation")
Path("$OUT/utils_types.sql").write_text(text[start:end])
PY
oracle_install utils/utils "$OUT/utils_types.sql"
oracle_install utils/utils "$UP/oracle_plsql_utils/lib/utils.pks"
oracle_install utils/utils "$UP/oracle_plsql_utils/lib/utils.pkb"

for tps in "$UP/plsql_utilities/app_types/"*.tps; do
  for pkg in app_csv_pkg perlish_util_pkg; do
    oracle_install "${pkg}/${pkg}" "$tps"
  done
done
oracle_install app_parameter/app_parameter "$UP/plsql_utilities/app_parameter/app_parameters.sql"
for spec in "$UP/plsql_utilities/"*/*.pks; do
  pkg="$(basename "$spec" .pks)"
  subst_plsql_utilities "$spec" "$OUT/subst_spec.sql"
  subst_plsql_utilities "${spec%.pks}.pkb" "$OUT/subst_body.sql"
  oracle_install "${pkg}/${pkg}" "$OUT/subst_spec.sql"
  oracle_install "${pkg}/${pkg}" "$OUT/subst_body.sql"
done

for pkg in counter csort merge_counter stk timer; do
  oracle_install "${pkg}/${pkg}" "$UP/oracle-developer-utilities/${pkg}.sql"
done

echo "== install standalone and sample-schema routines =="
for src in "$UP/oracle-developer-utilities/"*.sql; do
  base="$(basename "$src" .sql)"
  case "$base" in
    counter|csort|merge_counter|stk|timer) continue ;;
  esac
  oracle_install ext/ext "$src"
done

oracle_install samplehr/samplehr "$UP/db-sample-schemas/human_resources/hr_create.sql"
oracle_install samplehr/samplehr "$UP/db-sample-schemas/human_resources/hr_code.sql"
python3 - << PY
from pathlib import Path
oe = Path("$UP/db-sample-schemas/order_entry/oe_cre.sql").read_text(errors="ignore")
start = oe.index("CREATE TYPE phone_list_typ")
end = oe.index("/", start)
Path("$OUT/phone_list_typ.sql").write_text(oe[start:end+1] + "\n")
poe = Path("$UP/db-sample-schemas/order_entry/poe_v3.sql").read_text(errors="ignore")
fstart = poe.index("CREATE OR REPLACE FUNCTION get_phone_number_f")
fend = poe.index("/", fstart)
Path("$OUT/get_phone_number_f.sql").write_text(poe[fstart:fend+1] + "\n")
PY
oracle_install sampleoe/sampleoe "$OUT/phone_list_typ.sql"
oracle_install sampleoe/sampleoe "$OUT/get_phone_number_f.sql"

echo "== convert with Ora2Pg =="
bash "$ROOT/scripts/convert-external.sh"

echo "== load PostgreSQL conversions =="
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=0 << 'SQL'
DROP SCHEMA IF EXISTS ext CASCADE;
CREATE SCHEMA ext;
CREATE SCHEMA IF NOT EXISTS samplehr;
CREATE SCHEMA IF NOT EXISTS sampleoe;
CREATE TABLE IF NOT EXISTS samplehr.job_history (
  employee_id integer,
  start_date timestamp,
  end_date timestamp,
  job_id varchar(10),
  department_id integer
);
SQL

for file in "$CONV/"*.sql; do
  base="$(basename "$file")"
  docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=0 < "$file" > "$OUT/load-${base}.log" 2>&1 || true
done

# Standalone Ora2Pg output lands in the hr schema because that is the login user.
# Move those functions into ext/samplehr/sampleoe so they cannot pair with HR fixtures.
docker exec -i pgparity-postgres psql -U hr -d hr -v ON_ERROR_STOP=0 << 'SQL'
DO $$
DECLARE r record;
BEGIN
  FOR r IN
    SELECT p.oid, p.proname, pg_get_function_identity_arguments(p.oid) AS args, p.prokind
    FROM pg_proc p
    JOIN pg_namespace n ON n.oid = p.pronamespace
    WHERE n.nspname = 'hr'
      AND p.proname IN ('is_number','replacef','ccard','data_dump','put_line','secure_dml','add_job_history','get_phone_number_f')
  LOOP
    BEGIN
      IF r.proname IN ('secure_dml','add_job_history') THEN
        IF r.prokind = 'p' THEN
          EXECUTE format('ALTER PROCEDURE hr.%I(%s) SET SCHEMA samplehr', r.proname, r.args);
        ELSE
          EXECUTE format('ALTER FUNCTION hr.%I(%s) SET SCHEMA samplehr', r.proname, r.args);
        END IF;
      ELSIF r.proname = 'get_phone_number_f' THEN
        EXECUTE format('ALTER FUNCTION hr.%I(%s) SET SCHEMA sampleoe', r.proname, r.args);
      ELSE
        IF r.prokind = 'p' THEN
          EXECUTE format('ALTER PROCEDURE hr.%I(%s) SET SCHEMA ext', r.proname, r.args);
        ELSE
          EXECUTE format('ALTER FUNCTION hr.%I(%s) SET SCHEMA ext', r.proname, r.args);
        END IF;
      END IF;
    EXCEPTION WHEN duplicate_function OR duplicate_object THEN
      NULL;
    END;
  END LOOP;
END $$;
SQL

echo "== build CLI =="
cd "$ROOT"
cargo build -p pgparity-cli
BIN="$ROOT/target/debug/pgparity"

run_pair() {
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
    --project external-100 \
    --environment docker \
    --out "$dest"
  local code=$?
  set -e
  echo "$code" > "$dest/exit-code.txt"
  echo "$name exit $code"
}

echo "== run pgparity live on external routines =="
for pkg in "${PACKAGES[@]}"; do
  user="$(echo "$pkg" | tr '[:lower:]' '[:upper:]')"
  pass="$(echo "$pkg" | tr '[:upper:]' '[:lower:]')"
  schema="$(echo "$pkg" | tr '[:upper:]' '[:lower:]')"
  run_pair "pkg-${schema}" "oracle://${pass}:${pass}@127.0.0.1:1521/FREEPDB1" "$user" "$schema"
done

run_pair samplehr "oracle://samplehr:samplehr@127.0.0.1:1521/FREEPDB1" SAMPLEHR samplehr
run_pair sampleoe "oracle://sampleoe:sampleoe@127.0.0.1:1521/FREEPDB1" SAMPLEOE sampleoe
run_pair standalone "oracle://ext:ext@127.0.0.1:1521/FREEPDB1" EXT ext

echo "== audit =="
python3 "$ROOT/scripts/audit-external.py"
echo "wrote $BENCH/results.json"
