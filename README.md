# pgparity

Vendor-neutral, single-binary behaviour-parity tester for Oracle → PostgreSQL stored-routine migrations.

Converters stop at “it compiles”. pgparity executes the same procedure or function on disposable Oracle and PostgreSQL clones, compares return values, `OUT` / `IN OUT` parameters, ref-cursors, exceptions, and table-row side effects, then rolls back.

Apache-2.0. No JVM, Python, or Oracle Instant Client.

A pass means “no difference found on these inputs”, not a formal proof of equivalence.

## Architecture

```
                 ┌──────────────┐     ┌─────────────────┐
  discover  ───► │ data dicts   │────►│ routine pairing │
                 └──────────────┘     └────────┬────────┘
                                               │
                 ┌──────────────┐     ┌────────▼────────┐
  generate  ───► │ trap inputs  │────►│ dual execution  │
                 └──────────────┘     │ + rollback      │
                                      └────────┬────────┘
                                               │
                                      ┌────────▼────────┐
                                      │ diff + shrink   │
                                      └────────┬────────┘
                         JUnit / JSON / HTML ◄─┘
```

- `crates/pgparity-core` — engine, drivers, reports
- `crates/pgparity-cli` — `pgparity` binary. This is the release artifact.
- `crates/pgparity-server` — **frozen experimental prototype**. Not part of the release. Not production-hardened.
- `web/` — **frozen experimental prototype** dashboard and site. Not part of the release. Not production-hardened.
- `docker/` — disposable Oracle Free + PostgreSQL clones
- `bench/` — reproducible benchmark, including the Phase 0 wrong-conversion baseline in `bench/wrong-conversions/`

Live Oracle connectivity uses Oracle’s pure-Rust driver [`oracledb`](https://crates.io/crates/oracledb) (`26.0.0-beta.7`). See [docs/ORACLE_DRIVER.md](docs/ORACLE_DRIVER.md) for beta gaps and adapter fallbacks. PostgreSQL connectivity uses the native `postgres` / `tokio-postgres` stack. This repository has exercised community PostgreSQL. Other PostgreSQL distributions have not been verified here.

## Install

Rust 1.89+ is required to build from source.

```bash
cargo build -p pgparity-cli --release
./target/release/pgparity --help
```

## Quickstart (offline demo)

The demo engines encode the same Oracle vs PostgreSQL traps as the Docker sample schemas, so the full pipeline runs air-gapped:

```bash
pgparity demo --out ./pgparity-out
pgparity discover --demo
pgparity generate --demo
pgparity report --input ./pgparity-out/pgparity-run.json --out ./pgparity-out
```

Open `./pgparity-out/pgparity-report.html` for the cutover sign-off report.

## Live clones

```bash
docker compose -f docker/docker-compose.yml up -d
pgparity run \
  --oracle-url oracle://hr:hr@127.0.0.1:1521/FREEPDB1 \
  --postgres-url postgres://hr:hr@127.0.0.1:5432/hr \
  --oracle-schema HR \
  --postgres-schema hr \
  --postgres-flavour community \
  --out ./pgparity-out
```

Unsafe routines (`COMMIT`, `ROLLBACK`, `PRAGMA AUTONOMOUS_TRANSACTION`, `UTL_FILE`, `UTL_HTTP`, `DBMS_SCHEDULER`, PostgreSQL `pg_file_write` / `COPY ... PROGRAM` / `dblink`, and the same calls in transitive helpers or table triggers) are refused unless you pass both `--allow-unsafe` and `--disposable`. Dynamic SQL is refused unless `--allow-dynamic-sql` or `--dynamic-sql-allowlist` is passed. PostgreSQL TLS defaults to `sslmode=prefer` and also accepts `disable`, `require`, `verify-ca`, and `verify-full`, plus `--pg-sslrootcert`.

## CLI

| Command | Purpose |
| --- | --- |
| `pgparity discover` | Read both dictionaries and pair routines |
| `pgparity generate` | Emit trap-aware inputs |
| `pgparity run` | Execute, diff, shrink, write reports |
| `pgparity report` | Rebuild HTML/JUnit from JSON |
| `pgparity upload` | POST a JSON run to the frozen experimental Team Server |
| `pgparity demo` | Offline end-to-end pipeline |

Useful flags: `--mapping pairs.yaml`, `--allow-unsafe --disposable`, `--max-cursor-rows`, `--float-tolerance`, `--mask-clocks`, `--mask-sequences`, `--mask-uuids`, `--snapshot-limit`, `--error-map`, `--allow-incomplete`, `--coverage-threshold`, `--allow-dynamic-sql`, `--dynamic-sql-allowlist`, `--pg-sslmode`, `--pg-sslrootcert`, `--server-url`, `--token`, `--postgres-flavour`. `--postgres-flavour` stores a label on the report. It is not evidence that a named PostgreSQL distribution was tested. Branch coverage is strict by default: unhit branches are reported as `not_proven`.

Oracle URL form: `oracle://user:pass@host:1521/SERVICE`.  
PostgreSQL URL form: `postgres://user:pass@host:5432/db`.

## Docker benchmark

```bash
docker compose -f docker/docker-compose.yml up -d
./bench/run-benchmark.sh
```

The sample schemas include clean conversions and silent bugs: `''` vs `NULL`, DATE time loss, NUMBER rounding, CHAR padding, ref-cursor NULL ordering, exception handler drift, and table side effects.

The Phase 0 adversarial baseline lives in `bench/wrong-conversions/`. It records the unfixed engine’s live verdicts in `docs/PHASE0_BASELINE.md`. Phase 1 re-runs the same 30 conversions and records the truthful comparison results in `docs/PHASE1_RESULTS.md`. Phase 2 re-runs those conversions after schema-independent input generation, branch-coverage reporting, the recursive safety scan, PostgreSQL TLS, and typed binds; the live scorecard is `docs/PHASE2_RESULTS.md`. Phase 3 adds a live Docker CI job for that 30-case suite and a 100+ external-routine benchmark in `docs/EXTERNAL_BENCHMARK.md`.

## Frozen experimental Team Server and dashboard

`crates/pgparity-server` and `web/` are frozen experimental prototypes. They are excluded from GitHub Releases, bind to localhost by default, and are not production-hardened.

```bash
cargo build -p pgparity-server
cd web && npm install && npm run build && cd ..
./target/debug/pgparity-server --web-dir web/dist --seed crates/pgparity-server/seed/demo-run.json
```

- API: http://127.0.0.1:8787/api/health
- Dashboard: http://127.0.0.1:8787/dashboard
- Dev UI: `cd web && npm run dev` (proxies `/api` to port 8787)
- CLI upload token default: `pgparity-dev-token`

```bash
pgparity upload --input ./pgparity-out/pgparity-run.json --server-url http://127.0.0.1:8787
```

The prototype dashboard can list run history, inspect diffs, and record approve/reject decisions against a local SQLite file. The seed file is one offline demo fixture for local development.

## CI

`.github/workflows/ci.yml` runs `cargo fmt`, `cargo clippy`, `cargo test`, and the web typecheck/build. `.github/workflows/live-parity.yml` is a separate live-database job: it starts Docker Oracle Free and PostgreSQL 16, seeds the 30 wrong-conversion cases, runs `scripts/run-live-ci.sh`, and asserts false-pass, safety-block, and CLI exit-code requirements. That workflow runs on pushes and pull requests to `main`, and on `workflow_dispatch`. `.github/workflows/release.yml` attaches static Linux musl (`x86_64`, `aarch64`) and macOS `pgparity` CLI binaries to GitHub Releases. Server and web bundles are not released.

The external-routine benchmark lives in `bench/external-100/`. `scripts/run-external-benchmark.sh` installs the vendored open-source Oracle routines, converts them with Ora2Pg, runs `pgparity` live, and writes `bench/external-100/results.json`.

## Limits

Run only against test clones. Clock, sequence, and UUID masking is opt-in (`--mask-clocks`, `--mask-sequences`, `--mask-uuids`). Return and OUT comparison is strict by default. Unsafe, skipped, not-proven, and zero-case runs exit non-zero unless `--allow-incomplete` is passed. Collection binds on rust-oracledb remain a documented beta gap with a JSON fallback. See `docs/PHASE0_BASELINE.md`, `docs/PHASE1_RESULTS.md`, and `docs/PHASE2_RESULTS.md` for the live wrong-conversion scorecards.
