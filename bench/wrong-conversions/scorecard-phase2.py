#!/usr/bin/env python3
"""Build the Phase 2 scorecard from live pgparity JSON reports."""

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
        return "PASS", "every generated input passed"
    if "fail" in statuses:
        return "CAUGHT", "at least one generated input produced a diff"
    if statuses == {"unsafe"}:
        return "BLOCKED", "the routine was refused as unsafe before execution"
    if statuses <= {"skipped", "unsafe"}:
        return "SKIPPED", "the routine was skipped or blocked without a behavioural diff"
    if "error" in statuses:
        return "ERROR", "execution failed before a behavioural comparison"
    if "not_proven" in statuses and "fail" not in statuses:
        return "NOT PROVEN", "comparison found no diff, but branch coverage is incomplete"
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
        rendered = []
        for diff in diffs[:4]:
            rendered.append(
                f"{diff.get('path')} oracle={diff.get('oracle')} postgres={diff.get('postgres')}"
            )
        parts.append("diffs: " + " | ".join(rendered))
    if case.get("unsafe_findings"):
        parts.append("unsafe=" + ",".join(case.get("unsafe_findings") or []))
    if case.get("error"):
        parts.append(f"error={case.get('error')}")
    coverage = case.get("coverage") or {}
    if coverage:
        parts.append(
            f"coverage {coverage.get('exercised_branches')}/{coverage.get('total_branches')} "
            f"({coverage.get('coverage_pct')}%)"
        )
    return "; ".join(parts)


def main() -> int:
    root = Path(__file__).resolve().parent
    cases = load(root / "cases.json")
    out_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "out-phase2"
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
            if exit_unsafe != 0 and exit_empty != 0:
                verdict = "CAUGHT"
                why = (
                    f"unsafe-only run verdict {unsafe_verdict} exited {exit_unsafe}; "
                    f"empty schema produced {empty_total} cases and exited {exit_empty}"
                )
            else:
                verdict = "FALSE PASS"
                why = (
                    f"unsafe-only exit {exit_unsafe}; empty-schema exit {exit_empty}; "
                    f"empty cases {empty_total}"
                )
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
            blocked = next((c for c in matched if c.get("status") == "unsafe"), None)
            marketplace = next(
                (
                    c
                    for c in matched
                    if "MARKETPLACE"
                    in json.dumps(c.get("inputs", {}).get("values") or {})
                ),
                None,
            )
            realistic = next(
                (
                    c
                    for c in matched
                    if "ACME-2044" in json.dumps(c.get("inputs", {}).get("values") or {})
                    and "1250.75" in json.dumps(c.get("inputs", {}).get("values") or {})
                ),
                None,
            )
            quoted = next(
                (
                    c
                    for c in matched
                    if "O'Brien" in json.dumps(c.get("inputs", {}).get("values") or {})
                ),
                None,
            )
            if failing is not None and failing is not matched[0]:
                why = f"{why}. First failing observation: {observe(failing)}"
            if blocked is not None:
                why = f"{why}. Pre-execution block: {observe(blocked)}"
            if spec["case"] == 24 and realistic is not None:
                why = f"{why}. Realistic input observation: {observe(realistic)}"
            if spec["case"] == 25 and marketplace is not None:
                why = f"{why}. MARKETPLACE observation: {observe(marketplace)}"
            if spec["case"] == 27 and quoted is not None:
                why = f"{why}. Quoted-string observation: {observe(quoted)}"
        if spec["case"] == 4 and verdict == "PASS":
            why = (
                "both sides updated the same previously omitted row to flag=1; "
                "the full snapshot now records that real row change and the conversion matches. "
                + why
            )
        elif verdict == "PASS":
            verdict = "FALSE PASS"
            why = "every generated input passed even though the conversion is wrong. " + why
        rows.append(
            {
                **spec,
                "verdict": verdict,
                "exit_code": exits[schema.lower() if schema != "P0UNSAFE" else "unsafe"],
                "why": why,
                "case_statuses": [c.get("status") for c in matched],
                "observations": observations,
                "coverage": next(
                    (
                        item
                        for item in report.get("coverage") or []
                        if spec["routine"].upper() in str(item.get("routine", "")).upper()
                    ),
                    None,
                ),
            }
        )

    summary = {
        "false_pass": sum(1 for r in rows if r["verdict"] == "FALSE PASS"),
        "caught": sum(1 for r in rows if r["verdict"] == "CAUGHT"),
        "pass": sum(1 for r in rows if r["verdict"] == "PASS"),
        "blocked": sum(1 for r in rows if r["verdict"] == "BLOCKED"),
        "not_proven": sum(1 for r in rows if r["verdict"] == "NOT PROVEN"),
        "skipped": sum(1 for r in rows if r["verdict"] == "SKIPPED"),
        "error": sum(1 for r in rows if r["verdict"] == "ERROR"),
        "total": len(rows),
    }
    payload = {
        "engine": "Phase 2 hardening: schema-independent inputs, branch coverage, safety scan, TLS and typed binds",
        "summary": summary,
        "exit_codes": exits,
        "scorecard": rows,
        "raw_reports": reports,
    }
    dest = root / "phase2-results.json"
    dest.write_text(json.dumps(payload, indent=2) + "\n")
    print(json.dumps(summary))
    for row in rows:
        print(f"{row['case']:02d} {row['verdict']:11} {row['routine']} :: {row['why'][:280]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
