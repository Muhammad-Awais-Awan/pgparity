# Phase 1 results: truthful comparison, masking, errors, and exit codes

This scorecard records the Phase 1 engine against the same 30 deliberately wrong conversions used in Phase 0. The unfixed baseline remains in `docs/PHASE0_BASELINE.md` and `bench/wrong-conversions/baseline-results.json`. Raw Phase 1 CLI JSON is embedded in `bench/wrong-conversions/phase1-results.json`.

Live targets: Docker Oracle Free (`FREEPDB1`) and PostgreSQL 16, run on 26 December 2026 with `bench/wrong-conversions/run-phase1.sh`.

A case is a **FALSE PASS** when every generated input for that wrong conversion passed. A case is **CAUGHT** when at least one generated input failed. A case is **PASS** when the live conversion wrote the same observable result on both sides. The Why column records the observed reason.

## Headline

**Phase 0: 6 false passes / 30. Phase 1: 1 false pass / 30.**

Phase 1 caught every Phase-1-targeted case for the intended comparison reason. Case 4 now records the real row past the old 5,000-row cutoff; both procedures update that same row to `flag=1`, so the truthful verdict is PASS. Case 25 remains a false pass because generated inputs never enter the `MARKETPLACE` branch. That input-generation gap is Phase 2 work.

| | Phase 0 | Phase 1 |
| --- | --- | --- |
| False passes | 6 (cases 6, 7, 10, 11, 25, 26) | 1 (case 25) |
| Caught | 24 | 28 |
| Equivalent / visible row change | 0 | 1 (case 4) |
| Errors | 0 | 0 |

Schema exit codes:

| Schema run | Phase 0 | Phase 1 |
| --- | --- | --- |
| HR | 2 | 2 |
| LEDGER | 2 | 2 |
| ORDERS | 0 | 0 |
| P0UNSAFE | 0 | 3 |
| P0EMPTY | 0 | 3 |

`pgparity run` now exits 2 when `failed > 0` or `errors > 0`, and exits 3 when the run is incomplete (`unsafe_blocked > 0`, `skipped > 0`, or `total == 0`) unless `--allow-incomplete` is passed. Failures take precedence over the incomplete exit.

## Before / after scorecard

| Case | Category | Phase 0 | Phase 1 | Why Phase 1 reached this verdict |
| --- | --- | --- | --- | --- |
| 1 | Wrong column update | CAUGHT | CAUGHT | Both sides updated one `P0_PAY` row. Oracle changed `SAL` `100 -> 110` and left `COMM=10`. PostgreSQL left `SAL=100` and changed `COMM` `10 -> 20`. The PK diff reports both column mismatches. PostgreSQL `SAL`/`COMM` are numeric values, not NULL. |
| 2 | Swapped row values | CAUGHT | CAUGHT | Table names normalize to `P0_SWAP`. Oracle wrote `VAL` `B`/`A` for ids 1/2. PostgreSQL wrote `X`/`Y`. The diff is the column values, not a table-name mismatch. |
| 3 | No primary key | CAUGHT | CAUGHT | PK-less multiset diff: Oracle after-image is one `DUP/1` and one `DUP/9`. PostgreSQL after-image is two `DUP/9` rows. `QTY` is numeric and visible. |
| 4 | Snapshot cutoff | CAUGHT | PASS | Full snapshots include id 5001. Both sides updated that row `FLAG 0 -> 1`. The real row change is recorded. The conversion itself matches, so the case passes. |
| 5 | Trigger audit side effect | CAUGHT | CAUGHT | Trigger discovery added `P0_AUDIT` to the watched set. Oracle inserted `AMT=55 NOTE=oracle-audit`. PostgreSQL inserted `AMT=56 NOTE=pg-audit`. `P0_ACCT.BAL` changed on both sides. |
| 6 | NUMBER precision | FALSE PASS | CAUGHT | Returns are `number:9007199254740993` versus `number:9007199254740992`. Exact decimal comparison keeps those integers distinct. |
| 7 | Return type mismatch | FALSE PASS | CAUGHT | Oracle returned `number:10`. PostgreSQL returned `text:"10.00"`. Strict return typing rejects the type and representation mismatch. |
| 8 | `manager_id` masking | CAUGHT | CAUGHT | Default masking is off. OUT values are `number:100` versus `number:200`. |
| 9 | Routine-name clock mask | CAUGHT | CAUGHT | Default masking is off. `GET_KNOWN_BALANCE` returned `1250.75` versus `0`. |
| 10 | Date column clock mask | FALSE PASS | CAUGHT | Default masking is off. OUT `p_posted_date` is `2020-01-02 03:04:05` versus `2020-01-02 00:00:00`. |
| 11 | UUID masking | FALSE PASS | CAUGHT | Default masking is off. Returns are the two distinct UUID strings. |
| 12 | Application error | CAUGHT | CAUGHT | Root Oracle code is `ORA-20001`, parsed past the `ORA-06512` stack lines. On numeric inputs Oracle raised `ORA-20001` and PostgreSQL returned `0`. `ORA-20001` is not mapped to `P0001`. |
| 13 | Empty string vs NULL | CAUGHT | CAUGHT | Empty-string input returned `MISSING` versus `GOT:`. |
| 14 | DATE time component | CAUGHT | CAUGHT | Returns were `date:2020-01-02 09:15:00` versus `timestamp:2020-01-02 00:00:00`. |
| 15 | CHAR trailing spaces | CAUGHT | CAUGHT | Input `'RD  '` returned `20` on Oracle and raised `P0002` on PostgreSQL. |
| 16 | ROUND half | CAUGHT | CAUGHT | Returns were `3` versus `2`. |
| 17 | SUBSTR index | CAUGHT | CAUGHT | Returns were `AB` versus `A`. |
| 18 | NVL / DECODE NULL | CAUGHT | CAUGHT | Empty-string input returned `WAS_NULL` versus `''`. |
| 19 | Cursor NULL order | CAUGHT | CAUGHT | First cursor rows differed: Oracle started with id 3, PostgreSQL started with the NULL `sort_key` row. |
| 20 | Cursor row value | CAUGHT | CAUGHT | Cursor row 1 was `NONE` on Oracle and `CHANGED` on PostgreSQL. |
| 21 | Transitive COMMIT | CAUGHT | CAUGHT | Unsafe scan still does not see the helper COMMIT. PostgreSQL raised `2D000 invalid transaction termination`. Transitive unsafe detection is Phase 2. |
| 22 | Dynamic COMMIT helper | CAUGHT | CAUGHT | Same `2D000` catch. Dynamic-SQL safety is Phase 2. |
| 23 | PostgreSQL-only unsafe | CAUGHT | CAUGHT | The file write is still outside the unsafe scan. This run failed because Case 22's Oracle autonomous insert left `P0_NOTES` id 99 on Oracle only. Detecting `pg_file_write` is Phase 2. |
| 24 | Non-HR realistic inputs | CAUGHT | CAUGHT | Generated inputs still never used `ACME-2044` / `1250.75`. The case failed on `p_amount=''` (`22P02`) and other non-realistic traps. Schema-agnostic inputs are Phase 2. |
| 25 | Branch coverage | FALSE PASS | FALSE PASS | Generated inputs were `''`, NULL, `'  '`, and `'User@Example.COM'`. None entered `MARKETPLACE`. Both sides returned `5`. Branch coverage is Phase 2. |
| 26 | Zero-case / unsafe exit | FALSE PASS | CAUGHT | Unsafe-only run blocked the COMMIT routine and exited 3. Empty schema produced 0 cases and exited 3. |
| 27 | Quoted string argument | CAUGHT | CAUGHT | No generated input contained a single quote. The case failed on `''`: Oracle returned NULL and PostgreSQL returned `''`. Typed binds are Phase 2. |
| 28 | TO_CHAR format mask | CAUGHT | CAUGHT | Returns were `2020-01-02 09:15` versus `2020-01-02 09:01`. |
| 29 | NO_DATA_FOUND | CAUGHT | CAUGHT | Oracle raised `ORA-01403`. PostgreSQL succeeded with NULL. The root code is `ORA-01403`, not the `ORA-06512` stack line. |
| 30 | TOO_MANY_ROWS | CAUGHT | CAUGHT | Oracle raised `ORA-01422`. PostgreSQL returned `ONE`. |

## Phase 1 engine changes that made the catches truthful

- PostgreSQL snapshots decode `NUMERIC`/`DECIMAL`, integer, float, date/time, UUID, bool, text, and `BYTEA` by column type. Numeric columns keep their values.
- Watched table names drop schema prefixes, so `HR.P0_SWAP` and `p0_swap` compare as `P0_SWAP`.
- Primary keys are read from Oracle `ALL_CONSTRAINTS` / `ALL_CONS_COLUMNS` and PostgreSQL `pg_index` / `pg_attribute`. Updates report column-level old and new values.
- Tables without a primary key use a sorted row multiset with multiplicity counts.
- Snapshots read every row. A configured `--snapshot-limit` fails with `snapshot_limit_exceeded` instead of truncating.
- Triggers on watched tables add secondary tables to the snapshot set.
- Oracle `NUMBER` and PostgreSQL `NUMERIC` stay exact decimal strings. Return and OUT comparison is strict by default.
- Clock, sequence, and UUID masking are off unless `--mask-clocks`, `--mask-sequences`, or `--mask-uuids` is passed.
- `ORA-06512` is treated as a stack line. Application errors `ORA-20000`–`ORA-20999` keep their own codes. Custom maps load from `--error-map`.
- Unsafe, skipped, and zero-case runs are visible in CLI, JSON, JUnit, and HTML, and they exit non-zero by default.

## Intentionally left for Phase 2

These remaining gaps are outside Phase 1:

- Case 24: schema-agnostic / non-HR realistic inputs (`ACME-2044`, `1250.75`)
- Case 25: branch coverage for the `MARKETPLACE` path
- Cases 21–23: transitive COMMIT, dynamic SQL, and PostgreSQL-only unsafe calls such as `pg_file_write`
- Case 27: typed binds and quoted-literal generation
- PostgreSQL TLS and Team Server / dashboard hardening

## What this run does not claim

A Phase 1 catch means the engine compared the observable result and found a difference. Cases 21, 22, 23, 24, and 27 still fail for reasons other than the later-phase bug named in the fixture. Case 4 is an equivalent conversion once the full snapshot is visible. Case 25 is the remaining false pass.
