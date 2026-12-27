<p align="center">
  <img src="docs/images/banner.svg" alt="pgparity: Oracle to PostgreSQL stored-routine behaviour checks" width="960" />
</p>

<p align="center">
  <a href="https://github.com/Muhammad-Awais-Awan/pgparity/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Muhammad-Awais-Awan/pgparity/actions/workflows/ci.yml/badge.svg" /></a>
  <img alt="License" src="https://img.shields.io/badge/license-Apache--2.0-blue" />
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.89%2B-orange" />
  <img alt="Release" src="https://img.shields.io/badge/release-single%20binary-2f81f7" />
</p>

<p align="center">
  Converters stop at “it compiles”.<br />
  <strong>pgparity runs the same procedure on Oracle and PostgreSQL and shows where the results differ.</strong>
</p>

<p align="center">
  <a href="#try-it-in-one-minute">Try it</a> ·
  <a href="#run-against-live-clones">Live clones</a> ·
  <a href="#cli">CLI</a> ·
  <a href="#what-a-pass-means">What a pass means</a> ·
  <a href="#docs">Docs</a>
</p>

---

## What you get

| | |
| --- | --- |
| **One binary** | No JVM, Python, or Oracle Instant Client |
| **Same routine, both databases** | Procedures and functions, including packages |
| **Real behaviour, then rollback** | Return values, `OUT` / `IN OUT` params, ref-cursors, exceptions, table rows |
| **Evidence you can sign off** | HTML, JSON, and JUnit reports |

<p align="center">
  <img src="docs/images/pipeline.svg" alt="pgparity pipeline: discover, pair, generate, run, diff, report" width="960" />
</p>

<p align="center">
  <img src="docs/images/report-diff.svg" alt="Sample report showing Oracle returning MISSING and PostgreSQL returning an empty string" width="960" />
</p>

A pass means **no difference was found on these inputs**. It is not a formal proof of equivalence.

## Try it in one minute

No databases required. The offline demo uses built-in Oracle and PostgreSQL engines with the same traps as the Docker sample schemas.

Rust 1.89+ is required to build from source.

```bash
cargo build -p pgparity-cli --release
```

Linux / macOS:

```bash
./target/release/pgparity demo --out ./pgparity-out
```

Windows:

```powershell
.\target\release\pgparity.exe demo --out .\pgparity-out
```

Open `./pgparity-out/pgparity-report.html` for the cutover sign-off report.

You can also install the CLI on your `PATH`:

```bash
cargo install --path crates/pgparity-cli
pgparity demo --out ./pgparity-out
pgparity discover --demo
pgparity generate --demo
pgparity report --input ./pgparity-out/pgparity-run.json --out ./pgparity-out
```

## Run against live clones

Use disposable test clones only. Do not point pgparity at production.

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

Oracle URL form: `oracle://user:pass@host:1521/SERVICE`  
PostgreSQL URL form: `postgres://user:pass@host:5432/db`

Unsafe routines are refused unless you pass both `--allow-unsafe` and `--disposable`. That includes `COMMIT`, `ROLLBACK`, `PRAGMA AUTONOMOUS_TRANSACTION`, `UTL_FILE`, `UTL_HTTP`, `DBMS_SCHEDULER`, PostgreSQL `pg_file_write` / `COPY ... PROGRAM` / `dblink`, and the same calls in helpers or table triggers.

Dynamic SQL is refused unless you pass `--allow-dynamic-sql` or `--dynamic-sql-allowlist`.

PostgreSQL TLS defaults to `sslmode=prefer`. You can also use `disable`, `require`, `verify-ca`, and `verify-full`, plus `--pg-sslrootcert`.

## What a pass means

| Result | Meaning |
| --- | --- |
| **Pass** | No difference found on the generated inputs |
| **Fail** | Oracle and PostgreSQL disagreed |
| **Unsafe blocked** | The routine was refused before execution |
| **Not proven** | No diff found, but branch coverage stayed below the threshold |

Return and `OUT` comparison is strict by default. Clock, sequence, and UUID masking is opt-in: `--mask-clocks`, `--mask-sequences`, `--mask-uuids`.

Unsafe, skipped, not-proven, and zero-case runs exit non-zero unless you pass `--allow-incomplete`.

## CLI

| Command | Purpose |
| --- | --- |
| `pgparity demo` | Offline end-to-end pipeline |
| `pgparity discover` | Read both dictionaries and pair routines |
| `pgparity generate` | Emit trap-aware inputs |
| `pgparity run` | Execute, diff, shrink, write reports |
| `pgparity report` | Rebuild HTML/JUnit from JSON |
| `pgparity upload` | POST a JSON run to the frozen experimental Team Server |

Common flags:

| Flag | Use |
| --- | --- |
| `--mapping pairs.yaml` | Override routine pairing |
| `--allow-unsafe --disposable` | Allow unsafe routines on throwaway clones |
| `--max-cursor-rows` | Cap ref-cursor fetch |
| `--float-tolerance` | Float comparison tolerance |
| `--mask-clocks` / `--mask-sequences` / `--mask-uuids` | Ignore volatile values |
| `--snapshot-limit` | Fail if a watched table is too large |
| `--error-map` | Map Oracle errors to PostgreSQL SQLSTATE |
| `--coverage-threshold` | Required branch coverage. Default `100` |
| `--allow-incomplete` | Permit exit 0 when a run is incomplete |
| `--allow-dynamic-sql` / `--dynamic-sql-allowlist` | Allow dynamic SQL |
| `--pg-sslmode` / `--pg-sslrootcert` | PostgreSQL TLS |
| `--postgres-flavour` | Label stored on the report. Not proof that a named distribution was tested |
| `--server-url` / `--token` | Upload to the experimental Team Server |

## What it catches

The Docker sample schemas include clean conversions and silent bugs:

- `''` vs `NULL`
- DATE time loss
- NUMBER rounding
- CHAR padding
- ref-cursor NULL ordering
- exception handler drift
- table side effects

```bash
docker compose -f docker/docker-compose.yml up -d
./bench/run-benchmark.sh
```

## How it is built

| Path | Role |
| --- | --- |
| `crates/pgparity-cli` | The `pgparity` binary. This is the release artifact. |
| `crates/pgparity-core` | Engine, drivers, reports |
| `docker/` | Disposable Oracle Free + PostgreSQL clones |
| `bench/` | Reproducible benchmarks |
| `crates/pgparity-server` | Frozen experimental prototype. Not released. |
| `web/` | Frozen experimental dashboard. Not released. |

Live Oracle connectivity uses Oracle’s pure-Rust driver [`oracledb`](https://crates.io/crates/oracledb) (`26.0.0-beta.7`). See [docs/ORACLE_DRIVER.md](docs/ORACLE_DRIVER.md) for beta gaps and adapter fallbacks. PostgreSQL connectivity uses the native `postgres` / `tokio-postgres` stack. This repository has exercised community PostgreSQL. Other PostgreSQL distributions have not been verified here.

## Docs

| Doc | Contents |
| --- | --- |
| [docs/ORACLE_DRIVER.md](docs/ORACLE_DRIVER.md) | rust-oracledb beta notes |
| [docs/PHASE0_BASELINE.md](docs/PHASE0_BASELINE.md) | Unfixed engine baseline |
| [docs/PHASE1_RESULTS.md](docs/PHASE1_RESULTS.md) | Phase 1 live scorecard |
| [docs/PHASE2_RESULTS.md](docs/PHASE2_RESULTS.md) | Phase 2 live scorecard: 0 false passes / 30 |
| [docs/EXTERNAL_BENCHMARK.md](docs/EXTERNAL_BENCHMARK.md) | 100+ external-routine audit |

The Phase 0 adversarial baseline lives in `bench/wrong-conversions/`. The external-routine benchmark lives in `bench/external-100/`. `scripts/run-external-benchmark.sh` installs the vendored open-source Oracle routines, converts them with Ora2Pg, runs `pgparity` live, and writes `bench/external-100/results.json`.

## CI and releases

- [`.github/workflows/ci.yml`](.github/workflows/ci.yml) runs `cargo fmt`, `cargo clippy`, `cargo test`, and the web typecheck/build.
- [`.github/workflows/live-parity.yml`](.github/workflows/live-parity.yml) starts Docker Oracle Free and PostgreSQL 16, seeds the 30 wrong-conversion cases, and asserts false-pass, safety-block, and CLI exit-code requirements.
- [`.github/workflows/release.yml`](.github/workflows/release.yml) attaches static Linux musl (`x86_64`, `aarch64`) and macOS `pgparity` CLI binaries to GitHub Releases.

Server and web bundles are not released.

## Frozen experimental Team Server and dashboard

`crates/pgparity-server` and `web/` are frozen experimental prototypes. They bind to localhost by default and are not production-hardened.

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

## Limits

Run only against test clones. Collection binds on rust-oracledb remain a documented beta gap with a JSON fallback. See the phase scorecards for live wrong-conversion results.

## License

Apache-2.0. See [LICENSE](LICENSE).
