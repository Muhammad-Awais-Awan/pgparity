use pgparity_core::config::RunOptions;
use pgparity_core::report::{to_html, to_junit, write_all};
use pgparity_core::run::{discover, run_parity};
use pgparity_core::types::CaseStatus;

#[test]
fn demo_discover_pairs_package_and_flags_unsafe() {
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    let d = discover(&opts).unwrap();
    assert!(d.pairs.len() >= 8);
    assert!(d
        .pairs
        .iter()
        .any(|p| p.oracle.name.eq_ignore_ascii_case("GET_COUNT")));
    assert!(d
        .unsafe_findings
        .iter()
        .any(|f| f.reasons.iter().any(|r| r == "COMMIT")));
}

#[test]
fn demo_run_detects_semantic_bugs_and_maps_exceptions() {
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    opts.shrink = true;
    let report = run_parity(&opts).unwrap();
    assert!(report.summary.failed > 0, "expected silent semantic bugs");
    assert!(report.summary.passed > 0, "expected some clean conversions");
    assert!(report.summary.unsafe_blocked > 0);

    let email_fail = report.cases.iter().find(|c| {
        c.oracle_routine
            .to_ascii_uppercase()
            .contains("NORMALIZE_EMAIL")
            && c.status == CaseStatus::Fail
    });
    assert!(email_fail.is_some(), "'' vs NULL trap should fail");
    let email_fail = email_fail.unwrap();
    assert!(email_fail.shrunk_inputs.is_some());

    let safe_div = report.cases.iter().filter(|c| {
        c.oracle_routine
            .to_ascii_uppercase()
            .contains("SAFE_DIVIDE")
            && c.inputs.trap_tags.iter().any(|t| t == "divide_by_zero")
    });
    for c in safe_div {
        assert_eq!(
            c.status,
            CaseStatus::Pass,
            "ORA-01476 should map to SQLSTATE 22012: {:?}",
            c.diffs
        );
    }

    assert!(
        report.cases.iter().any(|c| {
            c.oracle_routine.to_ascii_uppercase().contains("HIRE_STAMP")
                && c.status == CaseStatus::Fail
        }),
        "DATE time-of-day loss should fail"
    );
    assert!(
        report.cases.iter().any(|c| {
            c.oracle_routine
                .to_ascii_uppercase()
                .contains("LIST_EMPLOYEES")
                && c.status == CaseStatus::Fail
        }),
        "ref-cursor NULL ordering should fail"
    );

    let xml = to_junit(&report);
    assert!(xml.contains("testsuites"));
    let html = to_html(&report);
    assert!(html.contains("Oracle") || html.contains("oracle") || html.contains("↔"));
}

#[test]
fn write_all_emits_three_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    let report = run_parity(&opts).unwrap();
    let paths = write_all(&report, dir.path()).unwrap();
    assert!(paths.json.exists());
    assert!(paths.junit.exists());
    assert!(paths.html.exists());
}
