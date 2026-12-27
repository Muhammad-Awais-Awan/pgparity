# Phase 2 results: schema-independent inputs, branch coverage, safety scan, TLS, and typed binds

This scorecard records the Phase 2 engine against the same 30 deliberately wrong conversions used in Phase 0 and Phase 1. The unfixed baseline remains in `docs/PHASE0_BASELINE.md`. Phase 1 remains in `docs/PHASE1_RESULTS.md`. Raw Phase 2 CLI JSON is embedded in `bench/wrong-conversions/phase2-results.json`.

Live targets: Docker Oracle Free (`FREEPDB1`) and PostgreSQL 16, run on 26 December 2026 with `bench/wrong-conversions/run-phase2.sh`.

A case is a **FALSE PASS** when every generated input for that wrong conversion passed. A case is **CAUGHT** when at least one generated input failed. A case is **BLOCKED** when the safety scan refused the routine before execution. A case is **PASS** when the live conversion wrote the same observable result on both sides. A case is **NOT PROVEN** when comparison found no diff but branch coverage stayed below the strict 100% threshold. The Why column records the observed reason.

## Headline

**Phase 0: 6 false passes / 30. Phase 1: 1 false pass / 30. Phase 2: 0 false passes / 30.**

Phase 2 generated schema- and source-derived inputs, entered the `MARKETPLACE` branch, blocked Cases 21–23 before execution, and preserved quoted arguments through typed binds. Case 4 remains PASS because both sides update the same previously omitted row. No wrong conversion was reported as a clean pass.

| | Phase 0 | Phase 1 | Phase 2 |
| --- | --- | --- | --- |
| False passes | 6 (cases 6, 7, 10, 11, 25, 26) | 1 (case 25) | 0 |
| Caught | 24 | 28 | 26 |
| Blocked pre-execution | 0 | 0 | 3 (cases 21, 22, 23) |
| Equivalent / visible row change | 0 | 1 (case 4) | 1 (case 4) |
| Not proven | 0 | 0 | 0 |
| Errors | 0 | 0 | 0 |

Schema exit codes:

| Schema run | Phase 0 | Phase 1 | Phase 2 |
| --- | --- | --- | --- |
| HR | 2 | 2 | 2 |
| LEDGER | 2 | 2 | 2 |
| ORDERS | 0 | 0 | 2 |
| P0UNSAFE | 0 | 3 | 3 |
| P0EMPTY | 0 | 3 | 3 |

`pgparity run` exits 2 when `failed > 0` or `errors > 0`, and exits 3 when the run is incomplete (`unsafe_blocked > 0`, `skipped > 0`, `not_proven > 0`, or `total == 0`) unless `--allow-incomplete` is passed. Failures take precedence over the incomplete exit. ORDERS now exits 2 because Case 25 failed on the generated `MARKETPLACE` input.

## Before / after scorecard

| Case | Category | Phase 0 | Phase 1 | Phase 2 | Why Phase 2 reached this verdict |
| --- | --- | --- | --- | --- | --- |
| 1 | Wrong column update | CAUGHT | CAUGHT | CAUGHT | Sampled `P0_PAY` id 1. Oracle changed `SAL` `100 -> 110`. PostgreSQL changed `COMM` `10 -> 20`. |
| 2 | Swapped row values | CAUGHT | CAUGHT | CAUGHT | Oracle wrote `VAL` `B`/`A`. PostgreSQL wrote `X`/`Y`. |
| 3 | No primary key | CAUGHT | CAUGHT | CAUGHT | PK-less multiset diff: Oracle after-image is one `DUP/9`; PostgreSQL has two. |
| 4 | Snapshot cutoff | CAUGHT | PASS | PASS | Full snapshots include id 5001. Both sides updated that row `FLAG 0 -> 1`. |
| 5 | Trigger audit side effect | CAUGHT | CAUGHT | CAUGHT | Trigger discovery watched `P0_AUDIT`. Oracle inserted `AMT=55`. PostgreSQL inserted `AMT=56`. |
| 6 | NUMBER precision | FALSE PASS | CAUGHT | CAUGHT | Returns are `9007199254740993` versus `9007199254740992`. |
| 7 | Return type mismatch | FALSE PASS | CAUGHT | CAUGHT | Oracle returned `number:10`. PostgreSQL returned `text:"10.00"`. |
| 8 | `manager_id` masking | CAUGHT | CAUGHT | CAUGHT | OUT values are `100` versus `200`. |
| 9 | Routine-name clock mask | CAUGHT | CAUGHT | CAUGHT | Sampled account `ACME-2044` returned `1250.75` versus `0`. |
| 10 | Date column clock mask | FALSE PASS | CAUGHT | CAUGHT | OUT `p_posted_date` is `2020-01-02 03:04:05` versus `2020-01-02 00:00:00`. |
| 11 | UUID masking | FALSE PASS | CAUGHT | CAUGHT | Returns are the two distinct UUID strings. |
| 12 | Application error | CAUGHT | CAUGHT | CAUGHT | Sampled account and source-derived amounts still raise `ORA-20001` on Oracle while PostgreSQL returns `0`. |
| 13 | Empty string vs NULL | CAUGHT | CAUGHT | CAUGHT | Empty-string input returned `MISSING` versus `GOT:`. |
| 14 | DATE time component | CAUGHT | CAUGHT | CAUGHT | Sampled event id 1 returned `2020-01-02 09:15:00` versus `2020-01-02 00:00:00`. |
| 15 | CHAR trailing spaces | CAUGHT | CAUGHT | CAUGHT | Sampled `P0_CODES.CODE` kept Oracle CHAR padding `'RD  '`. That input returned `20` on Oracle and raised `P0002` on PostgreSQL. |
| 16 | ROUND half | CAUGHT | CAUGHT | CAUGHT | Returns were `3` versus `2`. |
| 17 | SUBSTR index | CAUGHT | CAUGHT | CAUGHT | Returns were `AB` versus `A`. |
| 18 | NVL / DECODE NULL | CAUGHT | CAUGHT | CAUGHT | NULL and empty-string inputs returned `WAS_NULL` versus NULL/`''`. |
| 19 | Cursor NULL order | CAUGHT | CAUGHT | CAUGHT | First cursor rows differed: Oracle started with id 3, PostgreSQL started with the NULL `sort_key` row. |
| 20 | Cursor row value | CAUGHT | CAUGHT | CAUGHT | Cursor row 1 was `NONE` on Oracle and `CHANGED` on PostgreSQL. Coverage recorded the unevaluable `CASE` conditions `c.id = 2` and `ELSE`; the behavioural diff still fails the case. |
| 21 | Transitive COMMIT | CAUGHT | CAUGHT | BLOCKED | Pre-execution scan walked `P0_COMMIT_HELPER` / `p0_commit_helper` and refused `COMMIT`. The routine was not executed, so PostgreSQL never raised `2D000`. |
| 22 | Dynamic COMMIT helper | CAUGHT | CAUGHT | BLOCKED | Pre-execution scan walked `P0_AUTO_HELPER` and refused `COMMIT`, `PRAGMA AUTONOMOUS_TRANSACTION`, and `EXECUTE IMMEDIATE`. |
| 23 | PostgreSQL-only unsafe | CAUGHT | CAUGHT | BLOCKED | PostgreSQL body scan refused `pg_file_write` before execution. `/tmp/p0_export_note.txt` was not created. |
| 24 | Non-HR realistic inputs | CAUGHT | CAUGHT | CAUGHT | Source literals produced `ACME-2044` and `1250.75` with no HR table assumption. That input returned `12.5` versus `99.00`. Coverage was 2/2. |
| 25 | Branch coverage | FALSE PASS | FALSE PASS | CAUGHT | Source literal `MARKETPLACE` entered the fee branch. Returns were `15` versus `40`. Coverage was 2/2, including `NOT (p_channel = 'MARKETPLACE')`. ORDERS exited 2. |
| 26 | Zero-case / unsafe exit | FALSE PASS | CAUGHT | CAUGHT | Unsafe-only run blocked the COMMIT routine and exited 3. Empty schema produced 0 cases and exited 3. |
| 27 | Quoted string argument | CAUGHT | CAUGHT | CAUGHT | Generated `O'Brien` through typed `$1` / `:1` binds. Oracle returned `O'Brien`. PostgreSQL returned `OBrien`. Empty string still returns NULL versus `''`. Backslash input `back\slash` was preserved on both sides. |
| 28 | TO_CHAR format mask | CAUGHT | CAUGHT | CAUGHT | Returns were `2020-01-02 09:15` versus `2020-01-02 09:01`. |
| 29 | NO_DATA_FOUND | CAUGHT | CAUGHT | CAUGHT | Missing sampled/generated ids raised `ORA-01403` on Oracle. PostgreSQL succeeded with NULL. |
| 30 | TOO_MANY_ROWS | CAUGHT | CAUGHT | CAUGHT | Sampled `grp=1` raised `ORA-01422` on Oracle. PostgreSQL returned `ONE`. |

## Pre-execution safety blocks for Cases 21–23

These routines were refused before `BEGIN` / `CALL`. The live HR JSON records `status=unsafe` and no Oracle or PostgreSQL outcome.

| Case | Routine | Findings recorded by the scan |
| --- | --- | --- |
| 21 | `HR.P0_POST_BATCH` | `P0_COMMIT_HELPER: COMMIT`, `p0_commit_helper: COMMIT` |
| 22 | `HR.P0_AUDIT_NOW` | `P0_AUTO_HELPER: COMMIT`, `P0_AUTO_HELPER: PRAGMA AUTONOMOUS_TRANSACTION`, `P0_AUTO_HELPER: dynamic SQL (EXECUTE IMMEDIATE)`, `p0_auto_helper: COMMIT` |
| 23 | `HR.P0_EXPORT_NOTE` | `pg_file_write` |

The same HR run also blocked the helper routines themselves: `P0_COMMIT_HELPER`, `P0_AUTO_HELPER`, and `UNSAFE_COMMIT_AUDIT`. Dynamic SQL stays blocked unless `--allow-dynamic-sql` or `--dynamic-sql-allowlist` is passed. Wrapped, empty, opaque-language, and unfetchable user callables fail closed.

## Branch coverage output

Coverage uses static extraction of `IF` / `ELSIF` / `ELSE` / `CASE WHEN` / exception `WHEN` branches, then evaluates generated inputs against those conditions. Oracle `DBMS_PLSQL_CODE_COVERAGE` needs `EXECUTE` on that package and coverage tables. Stock PostgreSQL has no built-in PL/pgSQL coverage. Those profiler hooks are used only when present. The default threshold is 100%. An unhit branch turns a comparison pass into `not_proven` and prevents exit 0.

Live coverage from this run:

| Routine | Exercised / total | Uncovered | Effect on the case |
| --- | --- | --- | --- |
| `ORDERS.P0_CHANNEL_FEE` | 2/2 (100%) | none | `MARKETPLACE` and the complementary branch both ran. Case 25 failed on the fee diff. |
| `LEDGER.P0_LEDGER_FEE` | 2/2 (100%) | none | The `ACME-2044` / `1250.75` conjunction and its complement both ran. Case 24 failed on the fee diff. |
| `LEDGER.P0_WITHDRAW` | 0/2 (0%) | `v < 99999`, `NOT (v < 99999)` | The condition reads a local variable, so input evaluation cannot prove it. Every generated input already failed on `ORA-20001` versus `0`. |
| `HR.P0_CURSOR_VALUE` | 0/2 (0%) | `c.id = 2`, `ELSE` | The `CASE` reads a cursor column, not a parameter. The cursor-row diff still fails the case. |
| `HR.NORMALIZE_EMAIL`, `HR.P0_EMPTY_LABEL`, `HR.P0_NVL_DECODE` | 2/2 | none | NULL and non-NULL inputs covered the extracted branches. |

A dedicated unit/integration test covers the complementary rule: when a `SYS_CONTEXT` branch cannot be exercised, `pgparity` reports `not_proven` rather than `pass`, and the run exit code is non-zero.

## Phase 2 engine changes that made these verdicts possible

- Input generation reads parameter names, types, lengths, precisions, defaults, and `IN` / `IN OUT` modes. It extracts referenced tables, foreign keys, check constraints, and source literals from `IF` / `CASE` / `IN` / `=` comparisons, then samples real rows and adds missing keys plus systematic traps (`NULL`, `''`, `O'Brien`, trailing spaces, zero, negatives, high-precision decimals, dates with non-zero times). Case 24 and Case 25 inputs came from those sources. The generator does not hardcode benchmark case names.
- CLI, JSON, and HTML reports list exercised versus total branches and uncovered conditions. Incomplete coverage is `not_proven`, not a clean pass.
- The safety scan walks Oracle `ALL_DEPENDENCIES` plus source calls, PostgreSQL `pg_depend` plus body calls, and triggers on touched tables. It refuses dynamic SQL by default and scans PostgreSQL bodies for `pg_file_write`, `pg_read_file`, `COPY ... PROGRAM`, `dblink`, `lo_export`, and procedure `COMMIT` / `ROLLBACK`.
- PostgreSQL connections honour `sslmode=disable|prefer|require|verify-ca|verify-full` and an optional root CA from URI, `--pg-sslrootcert`, or `PGSSLROOTCERT`. Default `prefer` still falls back to plaintext for local Docker.
- Routine arguments are bound, never inlined: PostgreSQL `$n::text[::type]` with `ToSql` text binds, Oracle `:n` typed binds. Quoted strings, backslashes, empty strings, NULLs, dates, timestamps, and exact decimals stay intact.
- After some Oracle PL/SQL errors such as `ORA-01438`, rust-oracledb 26.0.0-beta.7 can leave the thin connection waiting for client data. The adapter reconnects after an Oracle exception so later cases still run.

## What this run does not claim

A Phase 2 catch or block means the engine either compared the observable result and found a difference, or refused the routine before execution. Case 4 is an equivalent conversion once the full snapshot is visible. Coverage of conditions that read locals, cursor columns, or session state can stay incomplete; those routines are `not_proven` when every compared input otherwise passed. Server and dashboard hardening remain out of scope.
