use pgparity_core::config::RunOptions;
use pgparity_core::diff::{capture_delta, diff_after_snapshots, diff_outcomes};
use pgparity_core::exceptions::{
    exceptions_equivalent, oracle_exception, postgres_exception, root_oracle_code,
};
use pgparity_core::masking::{mask_value, values_equal};
use pgparity_core::run::{run_exit_code, run_parity};
use pgparity_core::types::{CallOutcome, MaskingConfig, RowMap, RunSummary, TableSnapshot, Value};
use std::collections::BTreeMap;

fn row(pairs: &[(&str, Value)]) -> RowMap {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

#[test]
fn wrong_column_update_same_counts_fails_with_column_diff() {
    let mut before = TableSnapshot::default();
    before.tables.insert(
        "P0_PAY".into(),
        vec![row(&[
            ("ID", Value::Integer(1)),
            ("SAL", Value::Number("100".into())),
            ("COMM", Value::Number("10".into())),
        ])],
    );
    before
        .primary_keys
        .insert("P0_PAY".into(), vec!["ID".into()]);

    let mut oracle_after = before.clone();
    oracle_after.tables.insert(
        "P0_PAY".into(),
        vec![row(&[
            ("ID", Value::Integer(1)),
            ("SAL", Value::Number("110".into())),
            ("COMM", Value::Number("10".into())),
        ])],
    );
    let mut postgres_after = before.clone();
    postgres_after.tables.insert(
        "P0_PAY".into(),
        vec![row(&[
            ("ID", Value::Integer(1)),
            ("SAL", Value::Number("100".into())),
            ("COMM", Value::Number("20".into())),
        ])],
    );

    let delta_o = capture_delta(&before, &oracle_after);
    let delta_p = capture_delta(&before, &postgres_after);
    assert_eq!(delta_o[0].updated.len(), 1);
    assert_eq!(delta_p[0].updated.len(), 1);

    let diffs = diff_after_snapshots(&oracle_after, &postgres_after, &MaskingConfig::default());
    assert!(
        diffs
            .iter()
            .any(|d| d.path.contains("SAL") && d.oracle.contains("110")),
        "{diffs:?}"
    );
    assert!(
        diffs
            .iter()
            .any(|d| d.path.contains("COMM") && d.postgres.contains("20")),
        "{diffs:?}"
    );
}

#[test]
fn pkless_wrong_value_update_fails() {
    let mut oracle = TableSnapshot::default();
    oracle.tables.insert(
        "P0_NOPK".into(),
        vec![
            row(&[
                ("CODE", Value::Text("DUP".into())),
                ("QTY", Value::Number("9".into())),
            ]),
            row(&[
                ("CODE", Value::Text("DUP".into())),
                ("QTY", Value::Number("1".into())),
            ]),
        ],
    );
    let mut postgres = TableSnapshot::default();
    postgres.tables.insert(
        "P0_NOPK".into(),
        vec![
            row(&[
                ("CODE", Value::Text("DUP".into())),
                ("QTY", Value::Number("9".into())),
            ]),
            row(&[
                ("CODE", Value::Text("DUP".into())),
                ("QTY", Value::Number("9".into())),
            ]),
        ],
    );
    let diffs = diff_after_snapshots(&oracle, &postgres, &MaskingConfig::default());
    assert!(!diffs.is_empty());
}

#[test]
fn exact_number_precision_fails() {
    let mut oracle = CallOutcome::ok();
    oracle.return_value = Some(Value::Number("9007199254740993".into()));
    let mut postgres = CallOutcome::ok();
    postgres.return_value = Some(Value::Number("9007199254740992".into()));
    let diffs = diff_outcomes(
        &oracle,
        &postgres,
        &MaskingConfig::default(),
        &BTreeMap::new(),
    );
    assert_eq!(diffs.len(), 1);
    assert!(diffs[0].oracle.contains("9007199254740993"));
    assert!(diffs[0].postgres.contains("9007199254740992"));
}

#[test]
fn default_masking_off_catches_manager_balance_dates_and_uuids() {
    let cfg = MaskingConfig::default();
    assert!(!cfg.mask_clocks && !cfg.mask_sequences && !cfg.mask_uuids);

    let manager_o = mask_value(&Value::Number("100".into()), &cfg, Some("p_manager_id"));
    let manager_p = mask_value(&Value::Number("200".into()), &cfg, Some("p_manager_id"));
    assert!(!values_equal(&manager_o, &manager_p, &cfg));

    let mut balance_o = CallOutcome::ok();
    balance_o.return_value = Some(Value::Number("1250.75".into()));
    let mut balance_p = CallOutcome::ok();
    balance_p.return_value = Some(Value::Number("0".into()));
    assert!(!diff_outcomes(&balance_o, &balance_p, &cfg, &BTreeMap::new()).is_empty());

    let date_o = mask_value(
        &Value::Text("2020-01-02 03:04:05".into()),
        &cfg,
        Some("p_posted_date"),
    );
    let date_p = mask_value(
        &Value::Text("2020-01-02 00:00:00".into()),
        &cfg,
        Some("p_posted_date"),
    );
    assert!(!values_equal(&date_o, &date_p, &cfg));

    let uuid_o = mask_value(
        &Value::Text("550e8400-e29b-41d4-a716-446655440000".into()),
        &cfg,
        Some("return_value"),
    );
    let uuid_p = mask_value(
        &Value::Text("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into()),
        &cfg,
        Some("return_value"),
    );
    assert!(!values_equal(&uuid_o, &uuid_p, &cfg));
}

#[test]
fn opt_in_masking_hides_manager_dates_and_uuids() {
    let cfg = MaskingConfig {
        mask_clocks: true,
        mask_sequences: true,
        mask_uuids: true,
        ..MaskingConfig::default()
    };
    let manager_o = mask_value(&Value::Number("100".into()), &cfg, Some("p_manager_id"));
    let manager_p = mask_value(&Value::Number("200".into()), &cfg, Some("p_manager_id"));
    assert!(values_equal(&manager_o, &manager_p, &cfg));

    let date_o = mask_value(
        &Value::Text("2020-01-02 03:04:05".into()),
        &cfg,
        Some("p_posted_date"),
    );
    let date_p = mask_value(
        &Value::Text("2020-01-02 00:00:00".into()),
        &cfg,
        Some("p_posted_date"),
    );
    assert!(values_equal(&date_o, &date_p, &cfg));

    let uuid_o = mask_value(
        &Value::Uuid("550e8400-e29b-41d4-a716-446655440000".into()),
        &cfg,
        None,
    );
    let uuid_p = mask_value(
        &Value::Uuid("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into()),
        &cfg,
        None,
    );
    assert!(values_equal(&uuid_o, &uuid_p, &cfg));
}

#[test]
fn application_errors_and_stack_traces_do_not_silently_match() {
    assert_eq!(
        root_oracle_code(
            "ORA-06512",
            "ORA-20001: insufficient funds\nORA-06512: at \"LEDGER.P0_WITHDRAW\", line 4"
        ),
        "ORA-20001"
    );
    let ora_20001 = oracle_exception(
        "ORA-06512",
        "ORA-20001: insufficient funds\nORA-06512: at line 4",
    );
    let ora_20002 = oracle_exception("ORA-20002", "ORA-20002: account locked");
    let pg_20001 = postgres_exception("P0001", "ORA-20001: insufficient funds");
    let pg_20002 = postgres_exception("P0001", "ORA-20002: account locked");
    assert!(exceptions_equivalent(&ora_20001, &pg_20001));
    assert!(!exceptions_equivalent(&ora_20001, &pg_20002));
    assert!(!exceptions_equivalent(&ora_20002, &pg_20001));
}

#[test]
fn unsafe_and_zero_case_summaries_exit_nonzero() {
    let unsafe_only = RunSummary {
        total: 1,
        passed: 0,
        failed: 0,
        unsafe_blocked: 1,
        skipped: 0,
        errors: 0,
        not_proven: 0,
    };
    assert_ne!(run_exit_code(&unsafe_only, false), 0);
    let empty = RunSummary {
        total: 0,
        passed: 0,
        failed: 0,
        unsafe_blocked: 0,
        skipped: 0,
        errors: 0,
        not_proven: 0,
    };
    assert_ne!(run_exit_code(&empty, false), 0);
}

#[test]
fn demo_clock_now_fails_when_masking_is_off() {
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    opts.shrink = false;
    let report = run_parity(&opts).unwrap();
    assert!(report.cases.iter().any(|c| {
        c.oracle_routine.to_ascii_uppercase().contains("CLOCK_NOW")
            && c.status == pgparity_core::types::CaseStatus::Fail
    }));
}
