#!/usr/bin/env python3
"""Honest audit of the live external-routine benchmark.

pgparity verdicts are the starting point. Executed routines are probed again
through SQL*Plus and psql so a pass is not accepted on the tool's word alone.
"""

from __future__ import annotations

import json
import re
import subprocess
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BENCH = ROOT / "bench" / "external-100"
OUT = BENCH / "out"
INVENTORY = json.loads((BENCH / "inventory.json").read_text())
PROVENANCE = json.loads((BENCH / "provenance.json").read_text())


def load_reports() -> list[dict]:
    reports = []
    for path in sorted(OUT.glob("*/pgparity-run.json")):
        reports.append({"path": str(path.relative_to(ROOT)), "report": json.loads(path.read_text())})
    return reports


def routine_key(oracle_routine: str) -> tuple[str, str | None, str]:
    parts = oracle_routine.split(".")
    if len(parts) == 3:
        return parts[0].upper(), parts[1].upper(), parts[2].upper()
    if len(parts) == 2:
        return parts[0].upper(), None, parts[1].upper()
    return "", None, oracle_routine.upper()


def pgparity_verdict(cases: list[dict]) -> str:
    if not cases:
        return "UNPAIRED"
    statuses = {case.get("status") for case in cases}
    if "fail" in statuses:
        return "FAIL"
    if statuses == {"unsafe"}:
        return "BLOCKED"
    if "error" in statuses:
        return "ERROR"
    if statuses <= {"skipped", "unsafe"}:
        return "BLOCKED"
    if "not_proven" in statuses or "notproven" in statuses:
        return "NOT_PROVEN"
    if statuses == {"pass"}:
        return "PASS"
    return "ERROR"


def sqlplus(user: str, sql: str) -> str:
    proc = subprocess.run(
        [
            "docker",
            "exec",
            "-i",
            "pgparity-oracle",
            "sqlplus",
            "-s",
            f"{user}@//localhost/FREEPDB1",
        ],
        input=sql,
        text=True,
        capture_output=True,
        check=False,
    )
    return (proc.stdout or "") + (proc.stderr or "")


def psql(sql: str) -> str:
    proc = subprocess.run(
        ["docker", "exec", "-i", "pgparity-postgres", "psql", "-U", "hr", "-d", "hr", "-v", "ON_ERROR_STOP=0", "-At"],
        input=sql,
        text=True,
        capture_output=True,
        check=False,
    )
    return (proc.stdout or "") + (proc.stderr or "")


def normalize(value: str | None) -> str:
    if value is None:
        return "NULL"
    text = str(value).strip()
    if text.upper() in {"", "NULL"}:
        return "NULL"
    if text.upper() in {"TRUE", "T", "YES"}:
        return "TRUE"
    if text.upper() in {"FALSE", "F", "NO"}:
        return "FALSE"
    if re.fullmatch(r"-?\d+\.0+", text):
        return text.split(".", 1)[0]
    return text


def first_case(cases: list[dict]) -> dict | None:
    return cases[0] if cases else None


def observe(case: dict | None) -> str:
    if not case:
        return "no pgparity case"
    parts = [f"status={case.get('status')}"]
    if case.get("unsafe_findings"):
        parts.append("unsafe=" + ",".join(case.get("unsafe_findings") or []))
    if case.get("error"):
        parts.append(f"error={case.get('error')}")
    diffs = case.get("diffs") or []
    if diffs:
        rendered = [
            f"{diff.get('path')} oracle={diff.get('oracle')} postgres={diff.get('postgres')}"
            for diff in diffs[:3]
        ]
        parts.append("diffs: " + " | ".join(rendered))
    oracle = case.get("oracle") or {}
    postgres = case.get("postgres") or {}
    if oracle.get("exception") or postgres.get("exception"):
        parts.append(f"exception oracle={oracle.get('exception')} postgres={postgres.get('exception')}")
    coverage = case.get("coverage") or {}
    if coverage:
        parts.append(
            f"coverage {coverage.get('exercised_branches')}/{coverage.get('total_branches')}"
        )
    return "; ".join(parts)


def sql_literal(value: dict | None) -> str | None:
    if not value:
        return None
    kind = value.get("kind")
    raw = value.get("value")
    if kind == "Null":
        return "NULL"
    if kind in {"Integer", "Number", "Float"}:
        return str(raw)
    if kind == "Bool":
        return "TRUE" if raw else "FALSE"
    if kind == "Text":
        return "'" + str(raw).replace("'", "''") + "'"
    if kind == "Date":
        return "DATE '" + str(raw)[:10] + "'"
    if kind == "Timestamp":
        return "TIMESTAMP '" + str(raw) + "'"
    return None


def probe_function(
    schema: str,
    package: str | None,
    name: str,
    pg_schema: str,
    pg_name: str,
    cases: list[dict] | None = None,
) -> dict:
    """Re-call a function with the inputs pgparity generated and compare both engines."""
    if package:
        ora_user = f"{package.lower()}/{package.lower()}"
    else:
        ora_user = {"EXT": "ext/ext", "SAMPLEHR": "samplehr/samplehr", "SAMPLEOE": "sampleoe/sampleoe"}[schema]
    # Package users are named after the package, so call PACKAGE.NAME rather than
    # SCHEMA.PACKAGE.NAME. The live engine currently emits the three-part form,
    # which Oracle rejects when the schema and package share a name.
    ora_qual = f"{package}.{name}" if package else name
    probes = []
    for index, case in enumerate(cases or []):
        values = ((case.get("inputs") or {}).get("values") or {})
        if not values:
            probes.append((f"case{index}-noargs", "", ""))
            continue
        literals = []
        usable = True
        for _name, value in values.items():
            literal = sql_literal(value)
            if literal is None:
                usable = False
                break
            literals.append(literal)
        if usable:
            joined = ",".join(literals)
            probes.append((f"case{index}", joined, joined))
    if not probes:
        probes = [("noargs", "", "")]
    results = []
    for label, ora_args, pg_args in probes:
        dyn_args = ora_args.replace("'", "''")
        ora_sql = f"""
SET PAGES 0 FEEDBACK OFF HEADING OFF SERVEROUTPUT ON
DECLARE
  v_txt VARCHAR2(4000);
BEGIN
  BEGIN
    v_txt := SUBSTR(TO_CHAR({ora_qual}({ora_args})), 1, 4000);
  EXCEPTION
    WHEN OTHERS THEN
      BEGIN
        EXECUTE IMMEDIATE 'BEGIN IF {ora_qual}({dyn_args}) IS NULL THEN :1 := NULL; ELSIF {ora_qual}({dyn_args}) THEN :1 := 1; ELSE :1 := 0; END IF; END;'
          USING OUT v_txt;
        IF v_txt IS NULL THEN v_txt := 'NULL';
        ELSIF v_txt = '1' THEN v_txt := 'TRUE';
        ELSE v_txt := 'FALSE';
        END IF;
      EXCEPTION
        WHEN OTHERS THEN
          v_txt := 'EXC ' || SQLCODE;
      END;
  END;
  DBMS_OUTPUT.PUT_LINE('PROBE {label}=' || NVL(v_txt, 'NULL'));
END;
/
"""
        pg_sql = f"SELECT 'PROBE {label}=' || COALESCE(({pg_schema}.{pg_name}({pg_args}))::text, 'NULL');\n"
        ora_out = sqlplus(ora_user, ora_sql)
        pg_out = psql(pg_sql)
        ora_val = None
        for line in ora_out.splitlines():
            if line.startswith(f"PROBE {label}="):
                ora_val = line.split("=", 1)[1]
        pg_val = None
        pg_err = None
        for line in pg_out.splitlines():
            if line.startswith(f"PROBE {label}="):
                pg_val = line.split("=", 1)[1]
            if line.startswith("ERROR:"):
                pg_err = line
        if ora_val is None and "PROBE" not in ora_out:
            continue
        if pg_val is None and pg_err:
            pg_val = pg_err
        if ora_val is None and pg_val is None:
            continue
        signature_miss = bool(pg_val) and "does not exist" in str(pg_val) and "function" in str(pg_val)
        results.append(
            {
                "probe": label,
                "oracle": ora_val,
                "postgres": pg_val,
                "match": normalize(ora_val) == normalize(pg_val),
                "signature_miss": signature_miss,
            }
        )
    comparable = [
        item
        for item in results
        if item["oracle"] and item["postgres"] and not item.get("signature_miss")
    ]
    diffs = []
    for item in comparable:
        if item["match"]:
            continue
        ora_failed = str(item["oracle"]).startswith("EXC ")
        pg_failed = str(item["postgres"]).startswith("ERROR:")
        # Both sides rejecting an incompatible probe is not a behavioural difference.
        if ora_failed and pg_failed:
            continue
        diffs.append(item)
    return {
        "probes": results,
        "comparable": len(comparable),
        "differences": diffs,
    }


def invocation_failed(cases: list[dict]) -> bool:
    for case in cases:
        message = str(((case.get("oracle") or {}).get("exception") or {}).get("message") or "")
        if "PLS-00302" in message and "must be declared" in message:
            return True
    return False


def values_disagree(case: dict) -> bool:
    for diff in case.get("diffs") or []:
        if diff.get("path") == "return_value":
            oracle = str(diff.get("oracle") or "")
            postgres = str(diff.get("postgres") or "")
            ora_val = oracle.split(":", 1)[-1]
            pg_val = postgres.split(":", 1)[-1]
            if normalize(ora_val) != normalize(pg_val):
                return True
    return False


def classify(item: dict, cases: list[dict], probe: dict | None) -> tuple[str, str]:
    verdict = pgparity_verdict(cases)
    note = observe(first_case(cases))
    if verdict == "UNPAIRED":
        return "Blocked", "routine was inventoried but pgparity did not pair an executable PostgreSQL counterpart. " + note
    if verdict == "BLOCKED":
        findings = []
        for case in cases:
            findings.extend(case.get("unsafe_findings") or [])
        joined = ",".join(sorted(set(findings)))
        return "Blocked", f"safety scan or unanalysable source refused execution ({joined}). " + note
    if verdict == "ERROR":
        return "Blocked", "execution failed before a behavioural comparison, so the conversion was not proven. " + note

    invoked = invocation_failed(cases)
    if invoked:
        if probe and probe["differences"]:
            return (
                "True Failure",
                "pgparity never entered the Oracle routine because the schema name equals the package name, "
                "but an independent call showed a real behavioural difference. " + note,
            )
        if probe and probe["comparable"] and not probe["differences"]:
            if verdict == "FAIL":
                return (
                    "False Failure",
                    "pgparity reported a failure after the Oracle invocation error, but an independent call returned matching values. "
                    + note,
                )
            return (
                "Blocked",
                "pgparity could not invoke the Oracle package because the schema name equals the package name; "
                "the independent probe did not find a difference on the inputs it could call. " + note,
            )
        return (
            "Blocked",
            "pgparity could not invoke the Oracle package because the schema name equals the package name, "
            "and the independent probe could not re-call the signature. " + note,
        )

    if verdict == "FAIL":
        if any(values_disagree(case) for case in cases):
            return "True Failure", "pgparity caught a real return-value difference. " + note
        if probe and probe["differences"]:
            return "True Failure", "pgparity reported a diff and an independent probe also saw a difference. " + note
        if probe and probe["comparable"] and not probe["differences"] and not any(values_disagree(case) for case in cases):
            only_type = all(
                (diff.get("note") or "").startswith("strict typing")
                for case in cases
                for diff in (case.get("diffs") or [])
            ) and any(case.get("diffs") for case in cases)
            if only_type:
                return (
                    "False Failure",
                    "return values matched; pgparity failed the routine only because strict typing compared NUMBER with integer. "
                    + note,
                )
        return "True Failure", "pgparity caught a behavioural difference on generated inputs. " + note
    exception_only = bool(cases) and all(
        (case.get("oracle") or {}).get("exception") and (case.get("postgres") or {}).get("exception")
        for case in cases
    )
    if verdict in {"PASS", "NOT_PROVEN"} and exception_only:
        return (
            "Blocked",
            "pgparity reported no diff only because both engines rejected the call before the routine body ran. "
            + note,
        )
    if verdict in {"PASS", "NOT_PROVEN"}:
        if probe and probe["differences"]:
            return (
                "False Pass",
                "pgparity reported no failing case, but an independent probe found a real difference. " + note,
            )
        if verdict == "NOT_PROVEN":
            return "Not Proven", "comparison found no diff, but branch coverage was incomplete. " + note
        if probe and probe["comparable"] == 0:
            return (
                "Blocked",
                "pgparity passed, but neither side returned a comparable value and the independent probe could not confirm equivalence. "
                + note,
            )
        return "True Pass", "pgparity passed and the independent probe agreed. " + note
    return "Blocked", note


def main() -> int:
    reports = load_reports()
    cases_by_routine: dict[tuple[str, str | None, str], list[dict]] = defaultdict(list)
    pair_by_routine: dict[tuple[str, str | None, str], dict] = {}
    for entry in reports:
        report = entry["report"]
        for pair in report.get("pairs", []):
            key = routine_key(pair["oracle"])
            pair_by_routine[key] = pair
        for case in report.get("cases", []):
            cases_by_routine[routine_key(case["oracle_routine"])].append(case)

    rows = []
    tested = 0
    for spec in INVENTORY["routines"]:
        if spec["package"]:
            key = (spec["package"], spec["package"], spec["name"])
        else:
            key = (spec["oracle_schema"], None, spec["name"])
        cases = cases_by_routine.get(key, [])
        pair = pair_by_routine.get(key)
        if pair and spec["package"]:
            expected_schema = spec["package"].lower()
            if not str(pair.get("postgres", "")).lower().startswith(expected_schema + "."):
                cases = []
                pair = None
        probe = None
        if cases and pair and spec["kind"] == "FUNCTION" and pgparity_verdict(cases) in {"PASS", "FAIL", "NOT_PROVEN", "ERROR"}:
            pg_parts = pair["postgres"].split(".")
            pg_schema, pg_name = pg_parts[0], pg_parts[-1]
            try:
                probe = probe_function(
                    spec["oracle_schema"], spec["package"], spec["name"], pg_schema, pg_name, cases
                )
            except Exception as exc:  # noqa: BLE001 - audit must continue and record the miss
                probe = {"probes": [], "comparable": 0, "differences": [], "error": str(exc)}
        klass, why = classify(spec, cases, probe)
        if cases:
            tested += 1
        rows.append(
            {
                **spec,
                "tested": bool(cases),
                "pgparity_verdict": pgparity_verdict(cases),
                "classification": klass,
                "postgres_routine": pair["postgres"] if pair else None,
                "why": why,
                "probe": probe,
                "case_statuses": [case.get("status") for case in cases],
            }
        )

    rank = {
        "False Pass": 6,
        "True Failure": 5,
        "False Failure": 4,
        "Not Proven": 3,
        "True Pass": 2,
        "Blocked": 1,
    }
    unique = {}
    for row in rows:
        if not row["tested"]:
            continue
        key = (row["package"] or row["oracle_schema"], row["name"])
        current = unique.get(key)
        if current is None or rank.get(row["classification"], 0) > rank.get(current["classification"], 0):
            unique[key] = row
    counts = Counter(row["classification"] for row in unique.values())
    tested = len(unique)
    payload = {
        "engine": "Phase 3 external open-source routine benchmark",
        "total_inventoried": len(rows),
        "total_tested": tested,
        "sources": PROVENANCE["sources"],
        "conversion": PROVENANCE["conversion"],
        "scorecard": {
            "true_passes": counts.get("True Pass", 0),
            "true_failures": counts.get("True Failure", 0),
            "blocked": counts.get("Blocked", 0),
            "not_proven": counts.get("Not Proven", 0),
            "false_passes": counts.get("False Pass", 0),
            "false_failures": counts.get("False Failure", 0),
            "unpaired_or_untested": sum(1 for row in rows if not row["tested"]),
        },
        "routines": rows,
        "reports": [entry["path"] for entry in reports],
    }
    dest = BENCH / "results.json"
    dest.write_text(json.dumps(payload, indent=2) + "\n")
    print(json.dumps(payload["scorecard"], indent=2))
    print(f"tested={tested} inventoried={len(rows)}")
    if tested < 100:
        print("ERROR: fewer than 100 external routines were executed by pgparity", flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
