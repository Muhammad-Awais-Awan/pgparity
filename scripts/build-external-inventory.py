#!/usr/bin/env python3
"""Build the external-routine inventory from vendored upstream sources."""

from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BENCH = ROOT / "bench" / "external-100"
UPSTREAM = BENCH / "upstream"
PROVENANCE = json.loads((BENCH / "provenance.json").read_text())

DECL = re.compile(
    r"(?im)^\s*(function|procedure)\s+([a-z0-9_$#]+)\s*(\(|;|return\b|is\b|as\b|$)"
)
STANDALONE = re.compile(
    r"(?im)^\s*create\s+(?:or\s+replace\s+)?(function|procedure)\s+([a-z0-9_$#]+)"
)
PACKAGE = re.compile(r"(?im)^\s*create\s+(?:or\s+replace\s+)?package\s+(?:&&\w+\.\.)?([a-z0-9_$#]+)")


def source_meta(source_id: str) -> dict:
    for item in PROVENANCE["sources"]:
        if item["id"] == source_id:
            return item
    raise KeyError(source_id)


def add_package(rows: list[dict], source_id: str, spec: Path, schema: str) -> None:
    text = spec.read_text(errors="ignore")
    pkg_match = PACKAGE.search(text)
    package = (pkg_match.group(1) if pkg_match else spec.stem).upper()
    meta = source_meta(source_id)
    seen: dict[str, int] = {}
    for kind, name, _ in DECL.findall(text):
        key = name.lower()
        seen[key] = seen.get(key, 0) + 1
        rows.append(
            {
                "id": f"{source_id}:{package}.{name.upper()}#{seen[key]}",
                "source_id": source_id,
                "repository": meta["repository"],
                "commit": meta["commit"],
                "license": meta["license"],
                "file": str(spec.relative_to(ROOT)),
                "oracle_schema": schema,
                "package": package,
                "name": name.upper(),
                "kind": kind.upper(),
                "overload": seen[key],
            }
        )


def add_standalone(rows: list[dict], source_id: str, path: Path, schema: str) -> None:
    text = path.read_text(errors="ignore")
    meta = source_meta(source_id)
    seen: dict[str, int] = {}
    for kind, name in STANDALONE.findall(text):
        key = name.lower()
        seen[key] = seen.get(key, 0) + 1
        rows.append(
            {
                "id": f"{source_id}:{name.upper()}#{seen[key]}",
                "source_id": source_id,
                "repository": meta["repository"],
                "commit": meta["commit"],
                "license": meta["license"],
                "file": str(path.relative_to(ROOT)),
                "oracle_schema": schema,
                "package": None,
                "name": name.upper(),
                "kind": kind.upper(),
                "overload": seen[key],
            }
        )


def main() -> int:
    rows: list[dict] = []
    alex = UPSTREAM / "alexandria-plsql-utils" / "ora"
    for spec in sorted(alex.glob("*.pks")):
        add_package(rows, "alexandria-plsql-utils", spec, "EXT")
    add_package(rows, "plutil", UPSTREAM / "plutil" / "source" / "plutil.pks", "EXT")
    for spec in sorted((UPSTREAM / "oos-utils" / "source" / "packages").glob("*.pks")):
        add_package(rows, "oos-utils", spec, "EXT")
    add_package(rows, "oracle_plsql_utils", UPSTREAM / "oracle_plsql_utils" / "lib" / "utils.pks", "EXT")
    for spec in sorted((UPSTREAM / "plsql_utilities").glob("*/*.pks")):
        add_package(rows, "plsql_utilities", spec, "EXT")
    for path in sorted((UPSTREAM / "oracle-developer-utilities").glob("*.sql")):
        text = path.read_text(errors="ignore")
        if PACKAGE.search(text):
            # Package utilities are inventoried from the package declaration block.
            pkg_match = PACKAGE.search(text)
            package = pkg_match.group(1).upper() if pkg_match else path.stem.upper()
            meta = source_meta("oracle-developer-utilities")
            seen: dict[str, int] = {}
            for kind, name, _ in DECL.findall(text):
                key = name.lower()
                seen[key] = seen.get(key, 0) + 1
                rows.append(
                    {
                        "id": f"oracle-developer-utilities:{package}.{name.upper()}#{seen[key]}",
                        "source_id": "oracle-developer-utilities",
                        "repository": meta["repository"],
                        "commit": meta["commit"],
                        "license": meta["license"],
                        "file": str(path.relative_to(ROOT)),
                        "oracle_schema": "EXT",
                        "package": package,
                        "name": name.upper(),
                        "kind": kind.upper(),
                        "overload": seen[key],
                    }
                )
        else:
            add_standalone(rows, "oracle-developer-utilities", path, "EXT")
    add_standalone(
        rows,
        "db-sample-schemas",
        UPSTREAM / "db-sample-schemas" / "human_resources" / "hr_code.sql",
        "SAMPLEHR",
    )
    # Keep only the standalone OE function, not view DDL.
    meta = source_meta("db-sample-schemas")
    rows.append(
        {
            "id": "db-sample-schemas:GET_PHONE_NUMBER_F#1",
            "source_id": "db-sample-schemas",
            "repository": meta["repository"],
            "commit": meta["commit"],
            "license": meta["license"],
            "file": "bench/external-100/upstream/db-sample-schemas/order_entry/poe_v3.sql",
            "oracle_schema": "SAMPLEOE",
            "package": None,
            "name": "GET_PHONE_NUMBER_F",
            "kind": "FUNCTION",
            "overload": 1,
        }
    )

    payload = {
        "total_inventoried": len(rows),
        "routines": rows,
    }
    dest = BENCH / "inventory.json"
    dest.write_text(json.dumps(payload, indent=2) + "\n")
    print(f"inventoried {len(rows)} routines -> {dest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
