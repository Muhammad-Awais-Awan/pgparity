use pgparity_core::config::RunOptions;
use pgparity_core::coverage::{extract_branches, measure_coverage};
use pgparity_core::demo::DemoEngine;
use pgparity_core::driver::Engine;
use pgparity_core::generate::generate_cases;
use pgparity_core::postgres::typed_placeholder;
use pgparity_core::run::{run_exit_code, run_parity};
use pgparity_core::source::{
    extract_calls, extract_string_literals, is_opaque_language, is_wrapped_source,
};
use pgparity_core::tls::{resolve_sslmode, PgSslMode};
use pgparity_core::types::{
    CallArgs, CaseStatus, Dialect, MappingSource, ParamMode, Parameter, Routine, RoutineKind,
    RoutinePair, Value,
};
use pgparity_core::unsafe_scan::{analyze_routine, scan_routine, scan_source};
use std::collections::BTreeMap;

fn args(pairs: &[(&str, Value)]) -> CallArgs {
    let mut a = CallArgs::new();
    a.values = pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect::<BTreeMap<_, _>>();
    a
}

#[test]
fn source_literals_include_branch_and_domain_values() {
    let src = "IF p_channel = 'MARKETPLACE' THEN RETURN 40; END IF; \
               IF p_account_code = 'ACME-2044' AND p_amount = 1250.75 THEN RETURN 99; END IF;";
    let strings = extract_string_literals(src);
    assert!(strings.iter().any(|s| s == "MARKETPLACE"));
    assert!(strings.iter().any(|s| s == "ACME-2044"));
}

#[test]
fn unhit_branch_is_not_proven_rather_than_pass() {
    let src = "BEGIN IF SYS_CONTEXT('USERENV','SID') = '1' THEN RETURN 1; END IF; RETURN 0; END;";
    let branches = extract_branches(src);
    let cov = measure_coverage(
        "SESSION_BRANCH",
        &branches,
        &[args(&[("p_token", Value::Text("only-this".into()))])],
        &[false],
        100.0,
    );
    assert!(!cov.proven, "{cov:?}");
    let status = if cov.proven {
        CaseStatus::Pass
    } else {
        CaseStatus::NotProven
    };
    assert_eq!(status, CaseStatus::NotProven);
}

#[test]
fn marketplace_branch_is_exercised_when_literal_input_is_generated() {
    let src = "BEGIN IF p_channel = 'MARKETPLACE' THEN RETURN 15; END IF; RETURN 5; END;";
    let branches = extract_branches(src);
    let cov = measure_coverage(
        "P0_CHANNEL_FEE",
        &branches,
        &[
            args(&[("p_channel", Value::Text("STORE".into()))]),
            args(&[("p_channel", Value::Text("MARKETPLACE".into()))]),
        ],
        &[false, false],
        100.0,
    );
    assert!(
        cov.exercised.iter().any(|id| id.contains("MARKETPLACE")),
        "{cov:?}"
    );
}

#[test]
fn postgres_file_write_and_transitive_commit_are_unsafe() {
    assert!(
        scan_source("PERFORM pg_file_write('/tmp/p0_export_note.txt', 'exported', false);")
            .iter()
            .any(|r| r == "pg_file_write")
    );
    let helper_calls = extract_calls("BEGIN p0_commit_helper; p_status := 'OK'; END;");
    assert!(helper_calls
        .iter()
        .any(|c| c.eq_ignore_ascii_case("p0_commit_helper")));
}

#[test]
fn demo_generate_is_schema_driven_and_emits_quoted_strings() {
    let mut ora = DemoEngine::oracle();
    let mut pg = DemoEngine::postgres();
    let o = ora.discover(None).unwrap();
    let p = pg.discover(None).unwrap();
    let (pairs, _, _) = pgparity_core::pairing::pair_routines(
        &o,
        &p,
        &pgparity_core::types::MappingFile { pairs: vec![] },
    );
    let email = pairs
        .iter()
        .find(|pair| pair.oracle.name.eq_ignore_ascii_case("NORMALIZE_EMAIL"))
        .unwrap();
    let cases = generate_cases(&mut ora, email, 4, true).unwrap();
    assert!(cases.iter().any(|c| c
        .values
        .values()
        .any(|v| matches!(v, Value::Text(s) if s.contains('\'')))));
}

#[test]
fn demo_commit_routine_is_blocked_by_safety_scan() {
    let mut ora = DemoEngine::oracle();
    let routines = ora.discover(None).unwrap();
    let unsafe_r = routines
        .iter()
        .find(|r| r.name.eq_ignore_ascii_case("UNSAFE_COMMIT_AUDIT"))
        .unwrap();
    let finding = analyze_routine(&mut ora, unsafe_r, false, &[]).unwrap();
    assert!(finding.is_some());
    assert!(finding
        .unwrap()
        .reasons
        .iter()
        .any(|r| r.contains("COMMIT")));
}

#[test]
fn default_sslmode_is_prefer_for_local_docker() {
    assert_eq!(
        resolve_sslmode("postgres://hr:hr@127.0.0.1:5432/hr", None).unwrap(),
        PgSslMode::Prefer
    );
    assert_eq!(
        resolve_sslmode(
            "postgres://hr:hr@127.0.0.1:5432/hr?sslmode=verify-full",
            None
        )
        .unwrap(),
        PgSslMode::VerifyFull
    );
}

#[test]
fn typed_bind_placeholder_is_not_an_inlined_literal() {
    assert_eq!(typed_placeholder(1, "varchar"), "$1::text");
    assert_eq!(typed_placeholder(2, "numeric"), "$2::text::numeric");
    assert_eq!(
        typed_placeholder(3, "timestamp without time zone"),
        "$3::text::timestamp"
    );
    let sql = format!(
        "SELECT * FROM hr.p0_quote_echo({})",
        typed_placeholder(1, "varchar")
    );
    assert!(sql.contains("$1"));
    assert!(!sql.contains("O'Brien"));
    assert!(!sql.contains('\''));
}

#[test]
fn wrapped_and_opaque_sources_fail_closed() {
    assert!(is_wrapped_source("FUNCTION foo WRAPPED\nabc123"));
    assert!(is_opaque_language("plpythonu"));
    assert!(is_opaque_language("c"));
    let wrapped = pgparity_core::types::Routine {
        schema: "HR".into(),
        package: None,
        name: "HIDDEN".into(),
        kind: pgparity_core::types::RoutineKind::Function,
        parameters: vec![],
        source: "FUNCTION hidden WRAPPED\nabc".into(),
        dialect: pgparity_core::types::Dialect::Oracle,
        return_type: None,
    };
    let finding = scan_routine(&wrapped).expect("wrapped source must be refused");
    assert!(finding.reasons.iter().any(|r| r.contains("WRAPPED")));
}

#[test]
fn demo_unhit_session_branch_is_not_proven_and_exits_nonzero() {
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    opts.shrink = false;
    let report = run_parity(&opts).unwrap();
    let session: Vec<_> = report
        .cases
        .iter()
        .filter(|c| {
            c.oracle_routine
                .to_ascii_uppercase()
                .contains("SESSION_FLAG")
        })
        .collect();
    assert!(!session.is_empty(), "SESSION_FLAG should be paired");
    assert!(
        session.iter().all(|c| c.status == CaseStatus::NotProven),
        "unhit SYS_CONTEXT branch must be not_proven, got {:?}",
        session.iter().map(|c| c.status).collect::<Vec<_>>()
    );
    assert!(session.iter().all(|c| c.status != CaseStatus::Pass));
    assert!(report.summary.not_proven > 0);
    assert_ne!(run_exit_code(&report.summary, false), 0);
    let cov = report
        .coverage
        .iter()
        .find(|c| c.routine.to_ascii_uppercase().contains("SESSION_FLAG"))
        .expect("coverage row");
    assert!(!cov.proven);
    assert!(cov
        .uncovered
        .iter()
        .any(|b| b.condition.contains("SYS_CONTEXT")));
}

fn synthetic_pair(name: &str, params: Vec<Parameter>, source: &str) -> RoutinePair {
    let routine = |dialect: Dialect| Routine {
        schema: "APP".into(),
        package: None,
        name: name.into(),
        kind: RoutineKind::Function,
        parameters: params.clone(),
        source: source.into(),
        dialect,
        return_type: Some("NUMBER".into()),
    };
    RoutinePair {
        id: name.into(),
        oracle: routine(Dialect::Oracle),
        postgres: routine(Dialect::Postgres),
        mapping_source: MappingSource::Exact,
    }
}

fn param(name: &str, ty: &str) -> Parameter {
    Parameter {
        name: name.into(),
        position: 1,
        mode: ParamMode::In,
        data_type: ty.into(),
        data_length: None,
        precision: None,
        scale: None,
        default_value: None,
    }
}

#[test]
fn generate_emits_source_literals_without_benchmark_names() {
    let mut ora = DemoEngine::oracle();
    let channel = synthetic_pair(
        "CHANNEL_FEE",
        vec![param("P_CHANNEL", "VARCHAR2")],
        "FUNCTION channel_fee(p_channel VARCHAR2) RETURN NUMBER IS BEGIN IF p_channel = 'WHOLESALE' THEN RETURN 15; END IF; RETURN 5; END;",
    );
    let cases = generate_cases(&mut ora, &channel, 4, true).unwrap();
    assert!(
        cases.iter().any(|c| c
            .values
            .values()
            .any(|v| matches!(v, Value::Text(s) if s == "WHOLESALE"))),
        "{cases:?}"
    );

    let mut amount = param("P_AMOUNT", "NUMBER");
    amount.position = 2;
    let fee = synthetic_pair(
        "ACCOUNT_FEE",
        vec![param("P_ACCOUNT_CODE", "VARCHAR2"), amount],
        "FUNCTION account_fee(p_account_code VARCHAR2, p_amount NUMBER) RETURN NUMBER IS BEGIN IF p_account_code = 'NORTH-9' AND p_amount = 42.25 THEN RETURN 1; END IF; RETURN 0; END;",
    );
    let cases = generate_cases(&mut ora, &fee, 4, true).unwrap();
    assert!(cases.iter().any(|c| {
        matches!(c.values.get("P_ACCOUNT_CODE"), Some(Value::Text(s)) if s == "NORTH-9")
            && matches!(
                c.values.get("P_AMOUNT"),
                Some(Value::Number(n)) if n == "42.25"
            )
    }));
}

#[test]
fn generate_uses_declared_length_and_precision() {
    let mut ora = DemoEngine::oracle();
    let mut text = param("P_LABEL", "VARCHAR2");
    text.data_length = Some(4);
    let mut amount = param("P_AMOUNT", "NUMBER");
    amount.position = 2;
    amount.precision = Some(6);
    amount.scale = Some(2);
    let pair = synthetic_pair(
        "META_PROBE",
        vec![text, amount],
        "FUNCTION meta_probe(p_label VARCHAR2, p_amount NUMBER) RETURN NUMBER IS BEGIN RETURN p_amount; END;",
    );
    let cases = generate_cases(&mut ora, &pair, 4, true).unwrap();
    assert!(cases
        .iter()
        .any(|c| { matches!(c.values.get("P_LABEL"), Some(Value::Text(s)) if s.len() == 4) }));
    assert!(cases.iter().any(|c| {
        matches!(c.values.get("P_AMOUNT"), Some(Value::Number(n)) if n == "1.01" || n == "999999")
    }));
}

#[test]
fn generate_uses_source_literals_without_benchmark_hardcoding() {
    let mut ora = DemoEngine::oracle();
    let mut pg = DemoEngine::postgres();
    let o = ora.discover(None).unwrap();
    let p = pg.discover(None).unwrap();
    let (pairs, _, _) = pgparity_core::pairing::pair_routines(
        &o,
        &p,
        &pgparity_core::types::MappingFile { pairs: vec![] },
    );
    let email = pairs
        .iter()
        .find(|pair| pair.oracle.name.eq_ignore_ascii_case("NORMALIZE_EMAIL"))
        .unwrap();
    let cases = generate_cases(&mut ora, email, 4, true).unwrap();
    assert!(cases.iter().any(|c| c
        .values
        .values()
        .any(|v| matches!(v, Value::Text(s) if s == "MISSING"))));
}
