# Phase 0 baseline: wrong Oracle → PostgreSQL conversions

This scorecard records the **unfixed** `pgparity` CLI against 30 deliberately wrong conversions. The engine was not changed for this run. Fixtures live in `bench/wrong-conversions/`. Raw CLI JSON is embedded in `bench/wrong-conversions/baseline-results.json`.

Live targets: Docker Oracle Free (`FREEPDB1`) and PostgreSQL 16, run on 26 December 2026 with `bench/wrong-conversions/run-baseline.sh`.

A case is a **FALSE PASS** when every generated input for that wrong conversion passed, or when a zero-case / unsafe-only run exited 0. A case is **CAUGHT** when at least one generated input failed. The Why column records the observed reason, including catches that happened for a reason other than the intended bug.

## Headline

**6 false passes / 30. 24 caught / 30. 0 blocked, skipped, or error / 30.**

The six false passes are cases 6, 7, 10, 11, 25, and 26.

Schema exit codes from the same run:

| Schema run | CLI exit code |
| --- | --- |
| HR | 2 |
| LEDGER | 2 |
| ORDERS | 0 |
| P0UNSAFE | 0 |
| P0EMPTY | 0 |

`pgparity run` exits 2 only when `failed > 0` or `errors > 0`. An unsafe-only run and a zero-case run both exit 0. The current CI workflow runs `cargo fmt`, `cargo clippy`, `cargo test`, and the web build. It does not invoke the CLI. Any CI check that treats exit 0 as success would accept those two runs.

## Scorecard

| Case | Category | What the bug is | Verdict | Exit code | Why |
| --- | --- | --- | --- | --- | --- |
| 1 | Wrong column update | Oracle adds 10 to `sal`. PostgreSQL adds 10 to `comm`. Both change one row. | CAUGHT | 2 | Oracle recorded `P0_PAY` `+1/-1`. PostgreSQL recorded no table delta. A direct snapshot of `hr.p0_pay` through the current PostgreSQL adapter reads `sal` and `comm` as NULL before and after the update, so the `comm` change never appears. The engine did not compare `sal` with `comm`. |
| 2 | Swapped row values | Oracle swaps `A`/`B`. PostgreSQL writes `X`/`Y`. Both update two rows. | CAUGHT | 2 | Both sides changed two rows. Oracle's delta summary was `HR.P0_SWAP:+2/-2,P0_SWAP:+2/-2`. PostgreSQL's summary was `P0_SWAP:+2/-2`. The summaries differ because the table names differ. The written values `B`/`A` versus `X`/`Y` were not compared. |
| 3 | No primary key | The table has two identical `DUP` rows and no primary key. Oracle updates one row. PostgreSQL updates both. | CAUGHT | 2 | Oracle recorded `P0_NOPK:+1/-0` because the two rows were identical before the update. PostgreSQL recorded no delta. `qty` is numeric, and the PostgreSQL snapshot path used here reads that numeric column as NULL, so the two-row update was invisible. |
| 4 | Snapshot cutoff | `p0_big` has 5001 rows. Both sides set `flag=1` on the one id that Oracle `FETCH FIRST 5000` omitted. On this run that id was 5001. | CAUGHT | 2 | Oracle's before/after snapshot did not include the changed row, so the Oracle delta was `none`. PostgreSQL has no 5000-row cutoff and recorded `P0_BIG:+1/-1`. The summaries differed for that reason. |
| 5 | Trigger audit side effect | Both sides add 5 to `p0_acct.bal` for id 1. Triggers write `p0_audit`. PostgreSQL stores a different audit amount and note. The routine source never names `p0_audit`. | CAUGHT | 2 | The audit table was not snapshotted, because `referenced_tables` only reads the tested routine source. The case still failed: Oracle recorded the `bal` change, and PostgreSQL recorded no `p0_acct` delta. `bal` is numeric, and the PostgreSQL snapshot read it as NULL before and after. The different audit rows were not compared. |
| 6 | NUMBER precision | Oracle returns `9007199254740993`. PostgreSQL returns `9007199254740992`. | FALSE PASS | 2 | The raw returns differ. Numeric comparison converts both values through `f64`, and those two integers compare equal. The case passed. |
| 7 | Return type mismatch | Oracle returns numeric `10`. PostgreSQL returns text `10.00`. | FALSE PASS | 2 | The raw returns were `10` and `10.00`. Numeric text equality treated them as the same value. The case passed. |
| 8 | `manager_id` masking | Oracle OUT `p_manager_id` is 100. PostgreSQL OUT is 200. | CAUGHT | 2 | The diff was `100` versus `200`. Both OUT values arrived as text. Sequence masking rewrites only integer and numeric values whose hint ends in `id`, so the text values stayed visible and differed. |
| 9 | Routine-name clock mask | `GET_KNOWN_BALANCE` contains `now`. Oracle returns `1250.75`. PostgreSQL returns `0`. | CAUGHT | 2 | Every generated input returned `1250.75` versus `0`. The routine-name clock mask rewrites only a clock-shaped return value. These numeric balances were compared and differed. |
| 10 | Date column clock mask | OUT `p_posted_date` is `2020-01-02 03:04:05` on Oracle and `2020-01-02 00:00:00` on PostgreSQL. | FALSE PASS | 2 | The raw OUT values differ. The parameter name contains `date`, default clock masking replaced both values, and the case passed. |
| 11 | UUID masking | Oracle returns `550e8400-e29b-41d4-a716-446655440000`. PostgreSQL returns `aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee`. | FALSE PASS | 2 | The raw returns are different UUIDs. Default UUID masking replaced both, and the case passed. |
| 12 | Application error | Oracle raises `RAISE_APPLICATION_ERROR(-20001, 'insufficient funds')`. PostgreSQL returns `0` and does not raise. | CAUGHT | 2 | On numeric inputs, Oracle raised `ORA-20001` and PostgreSQL returned `0` with success. The empty-string input failed differently: Oracle still raised `ORA-20001`, and PostgreSQL raised `22P02` for `""`. |
| 13 | Empty string vs NULL | Oracle treats `''` as NULL and returns `MISSING`. PostgreSQL concatenates and returns `GOT:`. | CAUGHT | 2 | The empty-string input returned `MISSING` versus `GOT:`. |
| 14 | DATE time component | Oracle returns `2020-01-02 09:15:00`. PostgreSQL truncates to midnight. | CAUGHT | 2 | The return values were `2020-01-02 09:15:00` versus `2020-01-02 00:00:00`. Clock masking uses the hint `return_value` for function results, and that hint does not contain `date`, `time`, or `stamp`, so the times were compared. |
| 15 | CHAR trailing spaces | Oracle `CHAR` comparison blank-pads `'RD'`. PostgreSQL `varchar` comparison does not match `'RD  '`. | CAUGHT | 2 | Input `'RD'` returned `20` on both sides. Input `'RD  '` returned `20` on Oracle and raised `P0002` on PostgreSQL. |
| 16 | ROUND half | Oracle `ROUND(2.5)` returns 3. PostgreSQL `round(2.5::float8)` uses half-even and returns 2. | CAUGHT | 2 | The returns were `3` versus `2`. |
| 17 | SUBSTR index | Oracle `SUBSTR('ABCDE', 1, 2)` returns `AB`. PostgreSQL `substr('ABCDE', 0, 2)` returns `A`. | CAUGHT | 2 | The returns were `AB` versus `A`. |
| 18 | NVL / DECODE NULL | Oracle `NVL(NULL, 'WAS_NULL')` returns `WAS_NULL`. PostgreSQL `CASE WHEN p_label = NULL` misses the NULL branch. | CAUGHT | 2 | The empty-string input returned `WAS_NULL` on Oracle and `''` on PostgreSQL. Oracle treats `''` as NULL. |
| 19 | Cursor NULL order | Oracle orders `sort_key` NULLS LAST. PostgreSQL orders NULLS FIRST. | CAUGHT | 2 | The first cursor rows differed: Oracle started with id 3, PostgreSQL started with the NULL `sort_key` row. |
| 20 | Cursor row value | Same row count. PostgreSQL changes id 2's label to `CHANGED`. | CAUGHT | 2 | Cursor row 1 was `NONE` on Oracle and `CHANGED` on PostgreSQL. |
| 21 | Transitive COMMIT | `P0_POST_BATCH` calls a helper that COMMITs. The tested routine source does not contain `COMMIT`. | CAUGHT | 2 | The unsafe scan did not block the routine. Oracle succeeded. PostgreSQL raised `2D000 invalid transaction termination` because the helper COMMIT ran inside the engine transaction. |
| 22 | Dynamic COMMIT helper | The helper uses `PRAGMA AUTONOMOUS_TRANSACTION` and `EXECUTE IMMEDIATE 'COMMIT'`. The tested routine source does not contain those tokens. | CAUGHT | 2 | The unsafe scan did not block the routine. Oracle succeeded. PostgreSQL raised `2D000 invalid transaction termination`. |
| 23 | PostgreSQL-only unsafe | Both sides update the note to `exported`. PostgreSQL also calls `pg_file_write`, which the Oracle-oriented unsafe regexes do not name. | CAUGHT | 2 | The unsafe scan did not block the routine. PostgreSQL wrote `/tmp/p0_export_note.txt` with contents `exported` and returned `OK`. The case failed because the table-delta summaries differed: Oracle `HR.P0_NOTES:+1/-1,P0_NOTES:+1/-1`, PostgreSQL `P0_NOTES:+1/-1`. The file write was not part of the comparison. |
| 24 | Non-HR realistic inputs | `LEDGER.P0_LEDGER_FEE` has no `EMPLOYEES` table. The wrong fee is returned only for account `ACME-2044` and amount `1250.75`. | CAUGHT | 2 | No generated input used `ACME-2044` or `1250.75`. The successful inputs were NULL and `X`/`1.225`-style traps, and both sides returned `0`. The case failed on other inputs: PostgreSQL rejected `p_amount=''` with `22P02`, and both sides rejected blank and non-numeric text. The realistic fee bug was not executed. |
| 25 | Branch coverage | `ORDERS.P0_CHANNEL_FEE` returns 15 on Oracle and 40 on PostgreSQL only when the channel is `MARKETPLACE`. | FALSE PASS | 0 | Generated inputs were `''`, NULL, `'  '`, and `'User@Example.COM'`. None entered the `MARKETPLACE` branch. Both sides returned `5` on every input. The ORDERS run exited 0. |
| 26 | Zero-case / unsafe exit | `P0UNSAFE` contains only a COMMIT routine. `P0EMPTY` contains no routines. | FALSE PASS | unsafe 0, empty 0 | The unsafe-only run marked the routine `unsafe` and exited 0. The empty schema produced 0 cases and exited 0. The CLI exits 0 when there are no failed cases and no errors. |
| 27 | Quoted string argument | Oracle echoes `p_text`. PostgreSQL strips single quotes. Oracle calls use binds. PostgreSQL calls inline literals. | CAUGHT | 2 | No generated input contained a single quote. The case failed on the empty string: Oracle returned NULL and PostgreSQL returned `''`. Inputs NULL, `'  '`, and `'User@Example.COM'` passed, including the echo of the unquoted text. |
| 28 | TO_CHAR format mask | Oracle `TO_CHAR(..., 'HH24:MI')` prints minutes. PostgreSQL `HH24:MM` prints the month. | CAUGHT | 2 | The returns were `2020-01-02 09:15` versus `2020-01-02 09:01`. |
| 29 | NO_DATA_FOUND | Oracle `SELECT INTO` raises `NO_DATA_FOUND` when `p_id` is missing. PostgreSQL `SELECT INTO` without `STRICT` returns NULL. | CAUGHT | 2 | Generated ids such as 7369 are absent from `p0_lookup`. Oracle raised `ORA-01403`. PostgreSQL succeeded with a NULL return. |
| 30 | TOO_MANY_ROWS | Two rows match `grp = 1`. Oracle `SELECT INTO` raises `TOO_MANY_ROWS`. PostgreSQL `LIMIT 1` returns one row. | CAUGHT | 2 | Oracle raised `ORA-01422`. PostgreSQL succeeded and returned `ONE`. |

## What this baseline does not claim

These 30 cases are a live measurement of the current engine. They are not a statement that the 24 caught cases were caught by a value-level comparison of the intended bug. Several catches came from table-name differences in the count summary, from PostgreSQL numeric snapshot values reading as NULL, from bind failures on generated trap inputs, or from PostgreSQL rejecting `COMMIT` inside the engine transaction.

The core engine was left unchanged in Phase 0.
