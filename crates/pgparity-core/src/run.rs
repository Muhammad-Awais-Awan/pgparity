use crate::config::RunOptions;
use crate::coverage::{extract_pair_branches, measure_coverage};
use crate::demo::{demo_tables, DemoEngine};
use crate::diff::{capture_delta, diff_after_snapshots, diff_outcomes, diff_table_deltas_with_cfg};
use crate::driver::{expand_watched_tables, referenced_tables, Engine};
use crate::error::{Error, Result};
use crate::generate::generate_cases;
use crate::names::normalize_table_list;
use crate::oracle::OracleEngine;
use crate::pairing::{load_mapping, pair_routines};
use crate::postgres::PostgresEngine;
use crate::shrink::shrink_inputs;
use crate::types::{
    CaseResult, CaseStatus, DiscoveryResult, GovernanceMeta, RoutineCoverage, RoutinePair,
    RoutinePairSummary, RunReport, RunSummary, TableSnapshot, UnsafeFinding,
};
use crate::unsafe_scan::analyze_routine;
use chrono::Utc;
use std::time::Instant;
use uuid::Uuid;

pub fn discover(opts: &RunOptions) -> Result<DiscoveryResult> {
    let mut oracle = open_oracle(opts)?;
    let mut postgres = open_postgres(opts)?;
    discover_with(&mut *oracle, &mut *postgres, opts)
}

pub fn discover_with(
    oracle: &mut dyn Engine,
    postgres: &mut dyn Engine,
    opts: &RunOptions,
) -> Result<DiscoveryResult> {
    let oracle_routines = oracle.discover(opts.connect.oracle_schema.as_deref())?;
    let postgres_routines = postgres.discover(opts.connect.postgres_schema.as_deref())?;
    let mapping = load_mapping(opts.mapping_path.as_deref())?;
    let (pairs, unmatched_oracle, unmatched_postgres) =
        pair_routines(&oracle_routines, &postgres_routines, &mapping);
    let mut unsafe_findings = Vec::new();
    for r in &oracle_routines {
        if let Some(f) = analyze_routine(
            oracle,
            r,
            opts.allow_dynamic_sql,
            &opts.dynamic_sql_allowlist,
        )? {
            unsafe_findings.push(f);
        }
    }
    for r in &postgres_routines {
        if let Some(f) = analyze_routine(
            postgres,
            r,
            opts.allow_dynamic_sql,
            &opts.dynamic_sql_allowlist,
        )? {
            unsafe_findings.push(f);
        }
    }
    Ok(DiscoveryResult {
        oracle_routines,
        postgres_routines,
        pairs,
        unmatched_oracle,
        unmatched_postgres,
        unsafe_findings,
    })
}

pub fn run_parity(opts: &RunOptions) -> Result<RunReport> {
    let mut oracle = open_oracle(opts)?;
    let mut postgres = open_postgres(opts)?;
    run_with(&mut *oracle, &mut *postgres, opts)
}

pub fn run_with(
    oracle: &mut dyn Engine,
    postgres: &mut dyn Engine,
    opts: &RunOptions,
) -> Result<RunReport> {
    let discovery = discover_with(oracle, postgres, opts)?;
    let mut cases = Vec::new();
    let mut coverage = Vec::new();
    for pair in &discovery.pairs {
        let (pair_cases, pair_coverage) = run_pair(oracle, postgres, pair, opts)?;
        cases.extend(pair_cases);
        if let Some(cov) = pair_coverage {
            coverage.push(cov);
        }
    }
    let summary = summarize(&cases);
    let report = RunReport {
        run_id: Uuid::new_v4().to_string(),
        project: opts.project.clone(),
        environment: opts.environment.clone(),
        summary,
        governance: GovernanceMeta {
            tool: "pgparity".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            generated_at: Utc::now().to_rfc3339(),
            mode: if opts.connect.demo {
                "demo".into()
            } else {
                "live".into()
            },
            oracle_target: opts
                .connect
                .oracle_url
                .clone()
                .unwrap_or_else(|| "demo://oracle".into()),
            postgres_target: opts
                .connect
                .postgres_url
                .clone()
                .unwrap_or_else(|| "demo://postgres".into()),
            postgres_flavour: opts.postgres_flavour.clone(),
            allow_unsafe: opts.allow_unsafe,
            disposable: opts.disposable,
            masking: opts.masking.clone(),
            notes: vec![
                "A pass means no difference was found on the generated inputs; it is not a formal proof of equivalence.".into(),
                "Run only against disposable test clones. COMMIT, autonomous transactions, and file/HTTP calls cannot be undone by rollback.".into(),
                "Masking is opt-in. Return and OUT comparison is strict by default.".into(),
                "Branch coverage is strict by default: unhit branches make the routine not_proven, not a clean pass.".into(),
                "Coverage uses static branch extraction plus generated-input evaluation. Oracle DBMS_PLSQL_CODE_COVERAGE needs extra EXECUTE privilege; stock PostgreSQL has no built-in PL/pgSQL coverage.".into(),
            ],
        },
        pairs: discovery
            .pairs
            .iter()
            .map(|p| RoutinePairSummary {
                id: p.id.clone(),
                oracle: p.oracle.qualified_name(),
                postgres: p.postgres.qualified_name(),
                mapping_source: p.mapping_source,
            })
            .collect(),
        cases,
        coverage,
    };
    Ok(report)
}

fn run_pair(
    oracle: &mut dyn Engine,
    postgres: &mut dyn Engine,
    pair: &RoutinePair,
    opts: &RunOptions,
) -> Result<(Vec<CaseResult>, Option<RoutineCoverage>)> {
    let started = Instant::now();
    let mut findings = Vec::new();
    if let Some(f) = analyze_routine(
        oracle,
        &pair.oracle,
        opts.allow_dynamic_sql,
        &opts.dynamic_sql_allowlist,
    )? {
        findings.extend(f.reasons);
    }
    if let Some(f) = analyze_routine(
        postgres,
        &pair.postgres,
        opts.allow_dynamic_sql,
        &opts.dynamic_sql_allowlist,
    )? {
        findings.extend(f.reasons);
    }
    findings.sort();
    findings.dedup();

    if !(findings.is_empty() || (opts.allow_unsafe && opts.disposable)) {
        return Ok((
            vec![CaseResult {
                pair_id: pair.id.clone(),
                oracle_routine: pair.oracle.qualified_name(),
                postgres_routine: pair.postgres.qualified_name(),
                status: CaseStatus::Unsafe,
                inputs: crate::types::CallArgs::new(),
                oracle: None,
                postgres: None,
                diffs: vec![],
                table_deltas_oracle: vec![],
                table_deltas_postgres: vec![],
                unsafe_findings: findings,
                shrunk_inputs: None,
                duration_ms: started.elapsed().as_millis() as u64,
                error: Some(
                    "refused: non-rollbackable side effects; pass --allow-unsafe --disposable"
                        .into(),
                ),
                coverage: None,
            }],
            None,
        ));
    }

    let inputs = generate_cases(oracle, pair, opts.sample_limit, opts.generate_traps)?;
    let mut tables = opts.tables.clone();
    if tables.is_empty() {
        tables.extend(referenced_tables(&pair.oracle.source));
        tables.extend(referenced_tables(&pair.postgres.source));
        if tables.is_empty() && opts.connect.demo {
            tables = demo_tables();
        }
    }
    tables = normalize_table_list(tables);
    let mut watched = expand_watched_tables(oracle, &tables)?;
    watched.extend(expand_watched_tables(postgres, &tables)?);
    tables = normalize_table_list(watched);

    let mut results = Vec::new();
    for args in &inputs {
        results.push(run_one(
            oracle, postgres, pair, args, &tables, opts, &findings,
        )?);
    }
    let branches = extract_pair_branches(&pair.oracle, &pair.postgres);
    let raised: Vec<bool> = results
        .iter()
        .map(|c| {
            c.oracle
                .as_ref()
                .and_then(|o| o.exception.as_ref())
                .is_some()
                || c.postgres
                    .as_ref()
                    .and_then(|o| o.exception.as_ref())
                    .is_some()
        })
        .collect();
    let cov = measure_coverage(
        &pair.oracle.qualified_name(),
        &branches,
        &inputs,
        &raised,
        opts.coverage_threshold,
    );
    if !cov.proven {
        for case in &mut results {
            if case.status == CaseStatus::Pass {
                case.status = CaseStatus::NotProven;
                case.error = Some(format!(
                    "not_proven: branch coverage {:.1}% is below threshold {:.1}%; uncovered: {}",
                    cov.coverage_pct,
                    cov.threshold_pct,
                    cov.uncovered
                        .iter()
                        .map(|b| b.condition.clone())
                        .collect::<Vec<_>>()
                        .join(" | ")
                ));
            }
            case.coverage = Some(cov.clone());
        }
    } else {
        for case in &mut results {
            case.coverage = Some(cov.clone());
        }
    }
    Ok((results, Some(cov)))
}

fn run_one(
    oracle: &mut dyn Engine,
    postgres: &mut dyn Engine,
    pair: &RoutinePair,
    args: &crate::types::CallArgs,
    tables: &[String],
    opts: &RunOptions,
    findings: &[String],
) -> Result<CaseResult> {
    let started = Instant::now();
    oracle.begin()?;
    postgres.begin()?;
    let before_o = match oracle.snapshot_limited(tables, opts.snapshot_limit) {
        Ok(s) => s,
        Err(e) => return snapshot_error(pair, args, findings, started, e),
    };
    let before_p = match postgres.snapshot_limited(tables, opts.snapshot_limit) {
        Ok(s) => s,
        Err(e) => {
            let _ = oracle.rollback();
            let _ = postgres.rollback();
            return snapshot_error(pair, args, findings, started, e);
        }
    };

    let ora_out = oracle.execute(&pair.oracle, args, opts.max_cursor_rows);
    let pg_out = postgres.execute(&pair.postgres, args, opts.max_cursor_rows);

    let after_o = oracle.snapshot_limited(tables, opts.snapshot_limit);
    let after_p = postgres.snapshot_limited(tables, opts.snapshot_limit);
    let _ = oracle.rollback();
    let _ = postgres.rollback();

    match (ora_out, pg_out, after_o, after_p) {
        (Ok(o), Ok(p), Ok(after_o), Ok(after_p)) => {
            let mut o_cmp = o.clone();
            let mut p_cmp = p.clone();
            apply_clock_mask(&pair.oracle.name, &mut o_cmp, &opts.masking);
            apply_clock_mask(&pair.postgres.name, &mut p_cmp, &opts.masking);
            let mut diffs = diff_outcomes(&o_cmp, &p_cmp, &opts.masking, &opts.error_map);
            let delta_o = capture_delta(&before_o, &after_o);
            let delta_p = capture_delta(&before_p, &after_p);
            diffs.extend(diff_table_deltas_with_cfg(
                &delta_o,
                &delta_p,
                &opts.masking,
            ));
            diffs.extend(diff_after_snapshots(&after_o, &after_p, &opts.masking));
            diffs = dedup_diffs(diffs);
            let status = if diffs.is_empty() {
                CaseStatus::Pass
            } else {
                CaseStatus::Fail
            };
            let mut shrunk = None;
            if status == CaseStatus::Fail && opts.shrink {
                shrunk = Some(shrink_failing(oracle, postgres, pair, args, tables, opts));
            }
            Ok(CaseResult {
                pair_id: pair.id.clone(),
                oracle_routine: pair.oracle.qualified_name(),
                postgres_routine: pair.postgres.qualified_name(),
                status,
                inputs: args.clone(),
                oracle: Some(o),
                postgres: Some(p),
                diffs,
                table_deltas_oracle: delta_o,
                table_deltas_postgres: delta_p,
                unsafe_findings: findings.to_vec(),
                shrunk_inputs: shrunk,
                duration_ms: started.elapsed().as_millis() as u64,
                error: None,
                coverage: None,
            })
        }
        (Err(e), _, _, _) | (_, Err(e), _, _) => Ok(error_case(pair, args, findings, started, e)),
        (_, _, Err(e), _) | (_, _, _, Err(e)) => Ok(error_case(pair, args, findings, started, e)),
    }
}

fn snapshot_error(
    pair: &RoutinePair,
    args: &crate::types::CallArgs,
    findings: &[String],
    started: Instant,
    error: Error,
) -> Result<CaseResult> {
    Ok(error_case(pair, args, findings, started, error))
}

fn error_case(
    pair: &RoutinePair,
    args: &crate::types::CallArgs,
    findings: &[String],
    started: Instant,
    error: Error,
) -> CaseResult {
    CaseResult {
        pair_id: pair.id.clone(),
        oracle_routine: pair.oracle.qualified_name(),
        postgres_routine: pair.postgres.qualified_name(),
        status: CaseStatus::Error,
        inputs: args.clone(),
        oracle: None,
        postgres: None,
        diffs: vec![],
        table_deltas_oracle: vec![],
        table_deltas_postgres: vec![],
        unsafe_findings: findings.to_vec(),
        shrunk_inputs: None,
        duration_ms: started.elapsed().as_millis() as u64,
        error: Some(error.to_string()),
        coverage: None,
    }
}

fn shrink_failing(
    oracle: &mut dyn Engine,
    postgres: &mut dyn Engine,
    pair: &RoutinePair,
    args: &crate::types::CallArgs,
    tables: &[String],
    opts: &RunOptions,
) -> crate::types::CallArgs {
    shrink_inputs(args, |trial| {
        let _ = oracle.begin();
        let _ = postgres.begin();
        let before_o = oracle
            .snapshot_limited(tables, opts.snapshot_limit)
            .unwrap_or_default();
        let before_p = postgres
            .snapshot_limited(tables, opts.snapshot_limit)
            .unwrap_or_default();
        let o = oracle.execute(&pair.oracle, trial, opts.max_cursor_rows);
        let p = postgres.execute(&pair.postgres, trial, opts.max_cursor_rows);
        let after_o = oracle
            .snapshot_limited(tables, opts.snapshot_limit)
            .unwrap_or_default();
        let after_p = postgres
            .snapshot_limited(tables, opts.snapshot_limit)
            .unwrap_or_default();
        let _ = oracle.rollback();
        let _ = postgres.rollback();
        match (o, p) {
            (Ok(o), Ok(p)) => {
                let mut o_masked = o.clone();
                let mut p_masked = p.clone();
                apply_clock_mask(&pair.oracle.name, &mut o_masked, &opts.masking);
                apply_clock_mask(&pair.postgres.name, &mut p_masked, &opts.masking);
                let mut diffs = diff_outcomes(&o_masked, &p_masked, &opts.masking, &opts.error_map);
                diffs.extend(diff_table_deltas_with_cfg(
                    &capture_delta(&before_o, &after_o),
                    &capture_delta(&before_p, &after_p),
                    &opts.masking,
                ));
                diffs.extend(diff_after_snapshots(&after_o, &after_p, &opts.masking));
                !diffs.is_empty()
            }
            _ => true,
        }
    })
}

fn apply_clock_mask(
    routine: &str,
    outcome: &mut crate::types::CallOutcome,
    cfg: &crate::types::MaskingConfig,
) {
    if !cfg.mask_clocks {
        return;
    }
    let hint = routine.to_ascii_lowercase();
    if !(hint.contains("clock") || hint.contains("now") || hint.contains("sysdate")) {
        return;
    }
    if let Some(v) = outcome.return_value.as_mut() {
        *v = crate::masking::mask_value(v, cfg, Some("clock"));
    }
}

fn summarize(cases: &[CaseResult]) -> RunSummary {
    let mut s = RunSummary {
        total: cases.len(),
        passed: 0,
        failed: 0,
        unsafe_blocked: 0,
        skipped: 0,
        errors: 0,
        not_proven: 0,
    };
    for c in cases {
        match c.status {
            CaseStatus::Pass => s.passed += 1,
            CaseStatus::Fail => s.failed += 1,
            CaseStatus::Unsafe => s.unsafe_blocked += 1,
            CaseStatus::Skipped => s.skipped += 1,
            CaseStatus::Error => s.errors += 1,
            CaseStatus::NotProven => s.not_proven += 1,
        }
    }
    s
}

fn dedup_diffs(diffs: Vec<crate::types::FieldDiff>) -> Vec<crate::types::FieldDiff> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in diffs {
        let key = format!("{}|{}|{}", d.path, d.oracle, d.postgres);
        if seen.insert(key) {
            out.push(d);
        }
    }
    out
}

/// CLI / CI exit policy. Failures and errors take precedence over incomplete runs.
pub fn run_exit_code(summary: &RunSummary, allow_incomplete: bool) -> i32 {
    if summary.failed > 0 || summary.errors > 0 {
        return 2;
    }
    if !allow_incomplete
        && (summary.unsafe_blocked > 0
            || summary.skipped > 0
            || summary.not_proven > 0
            || summary.total == 0)
    {
        return 3;
    }
    0
}

fn open_oracle(opts: &RunOptions) -> Result<Box<dyn Engine>> {
    if opts.connect.demo {
        return Ok(Box::new(DemoEngine::oracle()));
    }
    let url = opts
        .connect
        .oracle_url
        .as_deref()
        .ok_or_else(|| Error::Config("missing --oracle-url (or pass --demo)".into()))?;
    Ok(Box::new(OracleEngine::connect(url)?))
}

fn open_postgres(opts: &RunOptions) -> Result<Box<dyn Engine>> {
    if opts.connect.demo {
        return Ok(Box::new(DemoEngine::postgres()));
    }
    let url = opts
        .connect
        .postgres_url
        .as_deref()
        .ok_or_else(|| Error::Config("missing --postgres-url (or pass --demo)".into()))?;
    Ok(Box::new(PostgresEngine::connect_tls(
        url,
        opts.connect.postgres_schema.as_deref(),
        opts.connect.postgres_sslmode.as_deref(),
        opts.connect.postgres_sslrootcert.as_deref(),
    )?))
}

pub fn unsafe_summary(findings: &[UnsafeFinding]) -> String {
    findings
        .iter()
        .map(|f| format!("{}: {}", f.routine, f.reasons.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

#[allow(dead_code)]
fn _keep_snapshot(_: TableSnapshot) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_and_empty_runs_are_nonzero() {
        let incomplete = RunSummary {
            total: 1,
            passed: 0,
            failed: 0,
            unsafe_blocked: 1,
            skipped: 0,
            errors: 0,
            not_proven: 0,
        };
        assert_eq!(run_exit_code(&incomplete, false), 3);
        assert_eq!(run_exit_code(&incomplete, true), 0);

        let empty = RunSummary {
            total: 0,
            passed: 0,
            failed: 0,
            unsafe_blocked: 0,
            skipped: 0,
            errors: 0,
            not_proven: 0,
        };
        assert_eq!(run_exit_code(&empty, false), 3);
        assert_eq!(run_exit_code(&empty, true), 0);

        let failed = RunSummary {
            total: 2,
            passed: 1,
            failed: 1,
            unsafe_blocked: 0,
            skipped: 0,
            errors: 0,
            not_proven: 0,
        };
        assert_eq!(run_exit_code(&failed, false), 2);

        let unproven = RunSummary {
            total: 1,
            passed: 0,
            failed: 0,
            unsafe_blocked: 0,
            skipped: 0,
            errors: 0,
            not_proven: 1,
        };
        assert_eq!(run_exit_code(&unproven, false), 3);
    }
}
