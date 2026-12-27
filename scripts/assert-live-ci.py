#!/usr/bin/env python3
"""Assert the live 30-case wrong-conversion suite for CI.

Reads pgparity JSON reports produced by scripts/run-live-ci.sh.
Does not write Phase 0/1/2 result artifacts.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path


def load(path: Path) -> dict:
    return json.loads(path.read_text())


def cases_for(report: dict, routine: str) -> list[dict]:
    needle = routine.upper()
    return [
        case
        for case in report.get("cases", [])
        if needle in str(case.get("oracle_routine", "")).upper()
    ]


def verdict_for(cases: list[dict]) -> str:
    if not cases:
        return "ERROR"
    statuses = {case.get("status") for case in cases}
    if statuses == {"pass"}:
        return "PASS"
    if "fail" in statuses:
        return "CAUGHT"
    if statuses == {"unsafe"}:
        return "BLOCKED"
    if statuses <= {"skipped", "unsafe"}:
        return "SKIPPED"
    if "error" in statuses:
        return "ERROR"
    if "not_proven" in statuses and "fail" not in statuses:
        return "NOT PROVEN"
    return "ERROR"


def executed(case: dict) -> bool:
    return case.get("oracle") is not None or case.get("postgres") is not None


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    cases = load(root / "bench" / "wrong-conversions" / "cases.json")
    out_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "bench" / "wrong-conversions" / "out-live-ci"
    reports = {
        "HR": load(out_dir / "hr" / "pgparity-run.json"),
        "LEDGER": load(out_dir / "ledger" / "pgparity-run.json"),
        "ORDERS": load(out_dir / "orders" / "pgparity-run.json"),
        "P0UNSAFE": load(out_dir / "unsafe" / "pgparity-run.json"),
        "P0EMPTY": load(out_dir / "empty" / "pgparity-run.json"),
    }
    exits = load(out_dir / "exit-codes.json")
    failures: list[str] = []

    expected_exits = {
        "hr": 2,
        "ledger": 2,
        "orders": 2,
        "unsafe": 3,
        "empty": 3,
    }
    for name, expected in expected_exits.items():
        actual = exits.get(name)
        if actual != expected:
            failures.append(f"{name} exit code {actual}, expected {expected}")
        if name in {"hr", "ledger", "orders"} and actual == 0:
            failures.append(f"{name} mismatch run exited 0")

    false_passes = 0
    rows = []
    for spec in cases:
        case_no = spec["case"]
        schema = spec["schema"]
        if case_no == 26:
            unsafe_cases = cases_for(reports["P0UNSAFE"], "P0_UNSAFE_ONLY")
            empty_total = reports["P0EMPTY"].get("summary", {}).get("total", 0)
            unsafe_verdict = verdict_for(unsafe_cases)
            if exits["unsafe"] == 3 and exits["empty"] == 3 and unsafe_verdict == "BLOCKED":
                verdict = "CAUGHT"
            else:
                verdict = "FALSE PASS"
                failures.append(
                    "case 26 unsafe-only/empty-schema exits or block verdict were not exact"
                )
            if empty_total != 0:
                failures.append(f"empty schema produced {empty_total} cases, expected 0")
            rows.append((case_no, verdict, spec["routine"]))
            continue

        matched = cases_for(reports[schema], spec["routine"])
        verdict = verdict_for(matched)
        if case_no == 4:
            if verdict != "PASS":
                failures.append(f"case 4 expected PASS, got {verdict}")
        elif case_no in {21, 22, 23}:
            if verdict != "BLOCKED":
                failures.append(f"case {case_no} expected BLOCKED, got {verdict}")
            if any(executed(case) for case in matched):
                failures.append(f"case {case_no} executed despite the pre-execution safety block")
            if any(case.get("status") != "unsafe" for case in matched):
                failures.append(f"case {case_no} had a non-unsafe case status")
        else:
            if verdict == "PASS":
                verdict = "FALSE PASS"
                false_passes += 1
                failures.append(f"case {case_no} {spec['routine']} was a false pass")
            elif verdict not in {"CAUGHT", "BLOCKED"}:
                failures.append(f"case {case_no} {spec['routine']} verdict {verdict}")
        rows.append((case_no, verdict, spec["routine"]))

    if false_passes != 0:
        failures.append(f"false passes: {false_passes}, expected 0")

    print("live CI scorecard")
    for case_no, verdict, routine in rows:
        print(f"{case_no:02d} {verdict:11} {routine}")
    print("exit codes", json.dumps(exits, sort_keys=True))
    print(f"false_passes={false_passes}")

    if failures:
        print("LIVE CI ASSERTIONS FAILED:")
        for item in failures:
            print(f"  - {item}")
        return 1
    print("live CI assertions passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
