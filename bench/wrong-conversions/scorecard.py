#!/usr/bin/env python3
"""Build the Phase 0 scorecard from live pgparity JSON reports. Does not change the engine."""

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


def verdict_for(cases: list[dict]) -> tuple[str, str]:
    if not cases:
        return "ERROR", "routine was not present in the live report"
    statuses = {case.get("status") for case in cases}
    if statuses == {"pass"}:
        return "FALSE PASS", "every generated input passed even though the conversion is wrong"
    if "fail" in statuses:
        return "CAUGHT", "at least one generated input produced a diff"
    if statuses == {"unsafe"}:
        return "BLOCKED", "the routine was refused as unsafe"
    if statuses <= {"skipped", "unsafe"}:
        return "SKIPPED", "the routine was skipped or blocked without a behavioural diff"
    if "error" in statuses:
        return "ERROR", "execution failed before a behavioural comparison"
    return "ERROR", f"unexpected statuses: {sorted(statuses)}"


def value_text(value: object) -> str:
    if value is None:
        return "null"
    if isinstance(value, dict):
        if "value" in value:
            return str(value.get("value"))
        if value.get("kind") == "Null":
            return "NULL"
    return str(value)


def observe(case: dict) -> str:
    inputs = case.get("inputs", {}).get("values") or {}
    oracle = case.get("oracle") or {}
    postgres = case.get("postgres") or {}
    diffs = case.get("diffs") or []
    parts = [f"status={case.get('status')}", f"inputs={inputs}"]
    if oracle.get("return_value") is not None or postgres.get("return_value") is not None:
        parts.append(
            f"return oracle={value_text(oracle.get('return_value'))} "
            f"postgres={value_text(postgres.get('return_value'))}"
        )
    if oracle.get("out_params") or postgres.get("out_params"):
        parts.append(f"out oracle={oracle.get('out_params')} postgres={postgres.get('out_params')}")
    if oracle.get("exception") or postgres.get("exception"):
        parts.append(
            f"exception oracle={oracle.get('exception')} postgres={postgres.get('exception')}"
        )
    if diffs:
        first = diffs[0]
        parts.append(
            f"diff {first.get('path')} oracle={first.get('oracle')} postgres={first.get('postgres')}"
        )
    delta_o = case.get("table_deltas_oracle") or []
    delta_p = case.get("table_deltas_postgres") or []
    if delta_o or delta_p:
        parts.append(f"deltas oracle={len(delta_o)} postgres={len(delta_p)}")
    return "; ".join(parts)


def main() -> int:
    root = Path(__file__).resolve().parent
    cases = load(root / "cases.json")
    out_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "out"
    reports = {
        "HR": load(out_dir / "hr" / "pgparity-run.json"),
        "LEDGER": load(out_dir / "ledger" / "pgparity-run.json"),
        "ORDERS": load(out_dir / "orders" / "pgparity-run.json"),
        "P0UNSAFE": load(out_dir / "unsafe" / "pgparity-run.json"),
        "P0EMPTY": load(out_dir / "empty" / "pgparity-run.json"),
    }
    exits = load(out_dir / "exit-codes.json")

    rows = []
    for spec in cases:
        schema = spec["schema"]
        if spec["case"] == 26:
            unsafe_cases = cases_for(reports["P0UNSAFE"], "P0_UNSAFE_ONLY")
            empty_total = reports["P0EMPTY"].get("summary", {}).get("total", 0)
            unsafe_verdict, unsafe_why = verdict_for(unsafe_cases)
            exit_unsafe = exits["unsafe"]
            exit_empty = exits["empty"]
            if unsafe_verdict == "BLOCKED" and exit_unsafe == 0 and exit_empty == 0:
                verdict = "FALSE PASS"
                why = (
                    f"unsafe-only run blocked the routine but exited {exit_unsafe}; "
                    f"empty schema produced {empty_total} cases and exited {exit_empty}. "
                    "The CLI exits 0 unless failed>0 or errors>0. "
                    "The current CI workflow never invokes the CLI."
                )
            elif unsafe_verdict == "BLOCKED":
                verdict = "BLOCKED"
                why = (
                    f"unsafe-only exit {exit_unsafe}; empty-schema exit {exit_empty}; "
                    f"empty cases {empty_total}"
                )
            else:
                verdict = unsafe_verdict
                why = unsafe_why
            rows.append(
                {
                    **spec,
                    "verdict": verdict,
                    "exit_code": {"unsafe": exit_unsafe, "empty": exit_empty},
                    "why": why,
                    "case_statuses": [c.get("status") for c in unsafe_cases],
                    "observations": [observe(c) for c in unsafe_cases],
                    "empty_summary": reports["P0EMPTY"].get("summary", {}),
                }
            )
            continue

        report = reports[schema]
        matched = cases_for(report, spec["routine"])
        verdict, why = verdict_for(matched)
        observations = [observe(c) for c in matched]
        if observations:
            why = f"{why}. First observation: {observations[0]}"
            failing = next((c for c in matched if c.get("status") == "fail"), None)
            if failing is not None and failing is not matched[0]:
                why = f"{why}. First failing observation: {observe(failing)}"
        rows.append(
            {
                **spec,
                "verdict": verdict,
                "exit_code": exits[schema.lower() if schema != "P0UNSAFE" else "unsafe"],
                "why": why,
                "case_statuses": [c.get("status") for c in matched],
                "observations": observations,
            }
        )

    summary = {
        "false_pass": sum(1 for r in rows if r["verdict"] == "FALSE PASS"),
        "caught": sum(1 for r in rows if r["verdict"] == "CAUGHT"),
        "blocked": sum(1 for r in rows if r["verdict"] == "BLOCKED"),
        "skipped": sum(1 for r in rows if r["verdict"] == "SKIPPED"),
        "error": sum(1 for r in rows if r["verdict"] == "ERROR"),
        "total": len(rows),
    }
    payload = {
        "engine": "unfixed Phase 0 baseline",
        "summary": summary,
        "exit_codes": exits,
        "scorecard": rows,
        "raw_reports": reports,
    }
    dest = root / "baseline-results.json"
    dest.write_text(json.dumps(payload, indent=2) + "\n")
    # The interpreted Why text for the committed Phase 0 scorecard lives in
    # docs/PHASE0_BASELINE.md. This script keeps the machine observations.
    print(json.dumps(summary))
    for row in rows:
        print(f"{row['case']:02d} {row['verdict']:11} {row['routine']} :: {row['why']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
