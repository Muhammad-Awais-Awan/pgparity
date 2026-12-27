use crate::exceptions::exceptions_equivalent_with_map;
use crate::masking::{
    canonical_row_key, mask_row, mask_value, table_rows_equal, table_values_equal, values_equal,
};
use crate::names::normalize_table_name;
use crate::types::{
    CallOutcome, FieldDiff, MaskingConfig, RowChange, RowMap, TableDelta, TableSnapshot, Value,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn diff_outcomes(
    oracle: &CallOutcome,
    postgres: &CallOutcome,
    cfg: &MaskingConfig,
    error_map: &BTreeMap<String, String>,
) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();

    match (&oracle.exception, &postgres.exception) {
        (None, None) => {}
        (Some(o), Some(p)) => {
            if !exceptions_equivalent_with_map(o, p, error_map) {
                diffs.push(FieldDiff {
                    path: "exception".into(),
                    oracle: format!("{} {}", o.code, o.message),
                    postgres: format!(
                        "{} {}",
                        p.sqlstate.clone().unwrap_or_else(|| p.code.clone()),
                        p.message
                    ),
                    note: Some(format!(
                        "Oracle root {} mapped {:?} vs PostgreSQL {:?}",
                        o.code, o.mapped_sqlstate, p.sqlstate
                    )),
                });
            }
        }
        (Some(o), None) => diffs.push(FieldDiff {
            path: "exception".into(),
            oracle: format!("{} {}", o.code, o.message),
            postgres: "success".into(),
            note: Some("Oracle raised, PostgreSQL succeeded".into()),
        }),
        (None, Some(p)) => diffs.push(FieldDiff {
            path: "exception".into(),
            oracle: "success".into(),
            postgres: format!(
                "{} {}",
                p.sqlstate.clone().unwrap_or_else(|| p.code.clone()),
                p.message
            ),
            note: Some("PostgreSQL raised, Oracle succeeded".into()),
        }),
    }

    if oracle.exception.is_some() || postgres.exception.is_some() {
        return diffs;
    }

    match (&oracle.return_value, &postgres.return_value) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            let ma = mask_value(a, cfg, Some("return_value"));
            let mb = mask_value(b, cfg, Some("return_value"));
            if !values_equal(&ma, &mb, cfg) {
                diffs.push(FieldDiff {
                    path: "return_value".into(),
                    oracle: typed_display(&ma),
                    postgres: typed_display(&mb),
                    note: type_note(&ma, &mb, cfg),
                });
            }
        }
        (a, b) => diffs.push(FieldDiff {
            path: "return_value".into(),
            oracle: a
                .as_ref()
                .map(typed_display)
                .unwrap_or_else(|| "<none>".into()),
            postgres: b
                .as_ref()
                .map(typed_display)
                .unwrap_or_else(|| "<none>".into()),
            note: None,
        }),
    }

    let mut keys: Vec<String> = oracle
        .out_params
        .keys()
        .chain(postgres.out_params.keys())
        .map(|k| k.to_ascii_uppercase())
        .collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        if oracle.cursors.contains_key(&k) || postgres.cursors.contains_key(&k) {
            continue;
        }
        let a = lookup_ci(&oracle.out_params, &k)
            .cloned()
            .unwrap_or(Value::Null);
        let b = lookup_ci(&postgres.out_params, &k)
            .cloned()
            .unwrap_or(Value::Null);
        let ma = mask_value(&a, cfg, Some(&k));
        let mb = mask_value(&b, cfg, Some(&k));
        if !values_equal(&ma, &mb, cfg) {
            diffs.push(FieldDiff {
                path: format!("out.{k}"),
                oracle: typed_display(&ma),
                postgres: typed_display(&mb),
                note: type_note(&ma, &mb, cfg),
            });
        }
    }

    let cursor_pairs = paired_cursors(oracle, postgres);
    for (k, a, b) in cursor_pairs {
        if a.len() != b.len() {
            diffs.push(FieldDiff {
                path: format!("cursor.{k}.rowcount"),
                oracle: a.len().to_string(),
                postgres: b.len().to_string(),
                note: Some("streaming ref-cursor row counts differ".into()),
            });
        }
        let n = a.len().min(b.len());
        for i in 0..n {
            let ra = mask_row(&a[i], cfg);
            let rb = mask_row(&b[i], cfg);
            if !table_rows_equal(&ra, &rb, cfg) {
                diffs.push(FieldDiff {
                    path: format!("cursor.{k}[{i}]"),
                    oracle: format_row(&ra),
                    postgres: format_row(&rb),
                    note: Some("ref-cursor row mismatch (order-sensitive)".into()),
                });
            }
        }
    }

    diffs
}

fn lookup_ci<'a>(
    map: &'a std::collections::BTreeMap<String, Value>,
    key: &str,
) -> Option<&'a Value> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn paired_cursors(
    oracle: &CallOutcome,
    postgres: &CallOutcome,
) -> Vec<(String, Vec<crate::types::RowMap>, Vec<crate::types::RowMap>)> {
    if oracle.cursors.len() == 1 && postgres.cursors.len() == 1 {
        let (ok, ov) = oracle.cursors.iter().next().unwrap();
        let (_pk, pv) = postgres.cursors.iter().next().unwrap();
        return vec![(ok.clone(), ov.clone(), pv.clone())];
    }
    let mut ckeys: Vec<String> = oracle
        .cursors
        .keys()
        .chain(postgres.cursors.keys())
        .cloned()
        .collect();
    ckeys.sort();
    ckeys.dedup();
    ckeys
        .into_iter()
        .map(|k| {
            (
                k.clone(),
                oracle.cursors.get(&k).cloned().unwrap_or_default(),
                postgres.cursors.get(&k).cloned().unwrap_or_default(),
            )
        })
        .collect()
}

pub fn capture_delta(before: &TableSnapshot, after: &TableSnapshot) -> Vec<TableDelta> {
    let mut out = Vec::new();
    let mut tables: Vec<String> = before
        .tables
        .keys()
        .chain(after.tables.keys())
        .map(|t| normalize_table_name(t))
        .collect();
    tables.sort();
    tables.dedup();
    for table in tables {
        let b = snapshot_rows(before, &table);
        let a = snapshot_rows(after, &table);
        let pk = snapshot_pk(before, &table)
            .or_else(|| snapshot_pk(after, &table))
            .unwrap_or_default();
        let (inserted, deleted, updated) = if pk.is_empty() {
            let (inserted, deleted) = multiset_delta(&b, &a);
            (inserted, deleted, Vec::new())
        } else {
            pk_delta(&b, &a, &pk)
        };
        if !inserted.is_empty() || !deleted.is_empty() || !updated.is_empty() {
            out.push(TableDelta {
                table,
                inserted,
                deleted,
                updated,
            });
        }
    }
    out
}

pub fn diff_table_deltas(oracle: &[TableDelta], postgres: &[TableDelta]) -> Vec<FieldDiff> {
    diff_table_deltas_with_cfg(oracle, postgres, &MaskingConfig::default())
}

pub fn diff_table_deltas_with_cfg(
    oracle: &[TableDelta],
    postgres: &[TableDelta],
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    let mut tables: BTreeSet<String> = BTreeSet::new();
    for d in oracle.iter().chain(postgres.iter()) {
        tables.insert(normalize_table_name(&d.table));
    }
    for table in tables {
        let o = find_delta(oracle, &table);
        let p = find_delta(postgres, &table);
        diffs.extend(diff_one_delta(&table, o, p, cfg));
    }
    diffs
}

pub fn diff_after_snapshots(
    oracle: &TableSnapshot,
    postgres: &TableSnapshot,
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    let mut tables: BTreeSet<String> = BTreeSet::new();
    for t in oracle.tables.keys().chain(postgres.tables.keys()) {
        tables.insert(normalize_table_name(t));
    }
    for table in tables {
        let o_rows = snapshot_rows(oracle, &table);
        let p_rows = snapshot_rows(postgres, &table);
        let pk = snapshot_pk(oracle, &table)
            .or_else(|| snapshot_pk(postgres, &table))
            .unwrap_or_default();
        if pk.is_empty() {
            diffs.extend(diff_pkless_rows(&table, &o_rows, &p_rows, cfg));
        } else {
            diffs.extend(diff_pk_rows(&table, &o_rows, &p_rows, &pk, cfg));
        }
    }
    diffs
}

fn diff_one_delta(
    table: &str,
    oracle: Option<&TableDelta>,
    postgres: Option<&TableDelta>,
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    let empty = TableDelta {
        table: table.to_string(),
        inserted: vec![],
        deleted: vec![],
        updated: vec![],
    };
    let o = oracle.unwrap_or(&empty);
    let p = postgres.unwrap_or(&empty);
    let mut diffs = Vec::new();

    if o.updated.len() != p.updated.len()
        || o.inserted.len() != p.inserted.len()
        || o.deleted.len() != p.deleted.len()
    {
        diffs.push(FieldDiff {
            path: format!("table.{table}.delta_counts"),
            oracle: format!(
                "inserted={} deleted={} updated={}",
                o.inserted.len(),
                o.deleted.len(),
                o.updated.len()
            ),
            postgres: format!(
                "inserted={} deleted={} updated={}",
                p.inserted.len(),
                p.deleted.len(),
                p.updated.len()
            ),
            note: Some("row-change counts differ".into()),
        });
    }

    for (i, (ou, pu)) in o.updated.iter().zip(p.updated.iter()).enumerate() {
        diffs.extend(diff_updated_row(table, i, ou, pu, cfg));
    }
    if o.updated.len() != p.updated.len() {
        for (i, ou) in o.updated.iter().enumerate().skip(p.updated.len()) {
            diffs.push(FieldDiff {
                path: format!("table.{table}.updated[{i}]"),
                oracle: format!("{} -> {}", format_row(&ou.before), format_row(&ou.after)),
                postgres: "<missing>".into(),
                note: Some("Oracle updated a row PostgreSQL did not".into()),
            });
        }
        for (i, pu) in p.updated.iter().enumerate().skip(o.updated.len()) {
            diffs.push(FieldDiff {
                path: format!("table.{table}.updated[{i}]"),
                oracle: "<missing>".into(),
                postgres: format!("{} -> {}", format_row(&pu.before), format_row(&pu.after)),
                note: Some("PostgreSQL updated a row Oracle did not".into()),
            });
        }
    }

    diffs.extend(diff_row_multiset(
        &format!("table.{table}.inserted"),
        &o.inserted,
        &p.inserted,
        cfg,
        "inserted row values differ",
    ));
    diffs.extend(diff_row_multiset(
        &format!("table.{table}.deleted"),
        &o.deleted,
        &p.deleted,
        cfg,
        "deleted row values differ",
    ));
    diffs
}

fn diff_updated_row(
    table: &str,
    idx: usize,
    oracle: &RowChange,
    postgres: &RowChange,
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    let mut cols: BTreeSet<String> = BTreeSet::new();
    for row in [
        &oracle.before,
        &oracle.after,
        &postgres.before,
        &postgres.after,
    ] {
        for k in row.keys() {
            cols.insert(k.to_ascii_uppercase());
        }
    }
    for col in cols {
        let oa = lookup_row(&oracle.after, &col)
            .cloned()
            .unwrap_or(Value::Null);
        let pa = lookup_row(&postgres.after, &col)
            .cloned()
            .unwrap_or(Value::Null);
        if !table_values_equal(&oa, &pa, cfg) {
            diffs.push(FieldDiff {
                path: format!("table.{table}.updated[{idx}].{col}"),
                oracle: format!(
                    "{} -> {}",
                    lookup_row(&oracle.before, &col)
                        .map(Value::display)
                        .unwrap_or_else(|| "NULL".into()),
                    oa.display()
                ),
                postgres: format!(
                    "{} -> {}",
                    lookup_row(&postgres.before, &col)
                        .map(Value::display)
                        .unwrap_or_else(|| "NULL".into()),
                    pa.display()
                ),
                note: Some(format!("column {col} after-image differs")),
            });
        }
    }
    diffs
}

fn diff_pk_rows(
    table: &str,
    oracle: &[RowMap],
    postgres: &[RowMap],
    pk: &[String],
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    let o_map = index_by_pk(oracle, pk, cfg);
    let p_map = index_by_pk(postgres, pk, cfg);
    if o_map.is_none() || p_map.is_none() {
        return diff_pkless_rows(table, oracle, postgres, cfg);
    }
    let o_map = o_map.unwrap();
    let p_map = p_map.unwrap();
    let mut keys: BTreeSet<String> = o_map.keys().cloned().collect();
    keys.extend(p_map.keys().cloned());
    for key in keys {
        match (o_map.get(&key), p_map.get(&key)) {
            (Some(o), Some(p)) => {
                let mut cols: BTreeSet<String> = o.keys().map(|k| k.to_ascii_uppercase()).collect();
                cols.extend(p.keys().map(|k| k.to_ascii_uppercase()));
                for col in cols {
                    let ov = lookup_row(o, &col).cloned().unwrap_or(Value::Null);
                    let pv = lookup_row(p, &col).cloned().unwrap_or(Value::Null);
                    if !table_values_equal(&ov, &pv, cfg) {
                        diffs.push(FieldDiff {
                            path: format!("table.{table}[{key}].{col}"),
                            oracle: ov.display(),
                            postgres: pv.display(),
                            note: Some(format!("column {col} differs for primary key {key}")),
                        });
                    }
                }
            }
            (Some(o), None) => diffs.push(FieldDiff {
                path: format!("table.{table}[{key}]"),
                oracle: format_row(o),
                postgres: "<missing>".into(),
                note: Some("row present on Oracle, absent on PostgreSQL".into()),
            }),
            (None, Some(p)) => diffs.push(FieldDiff {
                path: format!("table.{table}[{key}]"),
                oracle: "<missing>".into(),
                postgres: format_row(p),
                note: Some("row present on PostgreSQL, absent on Oracle".into()),
            }),
            (None, None) => {}
        }
    }
    diffs
}

fn diff_pkless_rows(
    table: &str,
    oracle: &[RowMap],
    postgres: &[RowMap],
    cfg: &MaskingConfig,
) -> Vec<FieldDiff> {
    diff_row_multiset(
        &format!("table.{table}.rows"),
        oracle,
        postgres,
        cfg,
        "PK-less table row multiset differs",
    )
}

fn diff_row_multiset(
    path: &str,
    oracle: &[RowMap],
    postgres: &[RowMap],
    cfg: &MaskingConfig,
    note: &str,
) -> Vec<FieldDiff> {
    let o = multiset(oracle, cfg);
    let p = multiset(postgres, cfg);
    if o == p {
        return Vec::new();
    }
    vec![FieldDiff {
        path: path.into(),
        oracle: format_multiset(&o, oracle, cfg),
        postgres: format_multiset(&p, postgres, cfg),
        note: Some(note.into()),
    }]
}

fn pk_delta(
    before: &[RowMap],
    after: &[RowMap],
    pk: &[String],
) -> (Vec<RowMap>, Vec<RowMap>, Vec<RowChange>) {
    let cfg = MaskingConfig::default();
    let Some(bmap) = index_by_pk(before, pk, &cfg) else {
        let (inserted, deleted) = multiset_delta(before, after);
        return (inserted, deleted, Vec::new());
    };
    let Some(amap) = index_by_pk(after, pk, &cfg) else {
        let (inserted, deleted) = multiset_delta(before, after);
        return (inserted, deleted, Vec::new());
    };
    let mut inserted = Vec::new();
    let mut deleted = Vec::new();
    let mut updated = Vec::new();
    let mut keys: BTreeSet<String> = bmap.keys().cloned().collect();
    keys.extend(amap.keys().cloned());
    for key in keys {
        match (bmap.get(&key), amap.get(&key)) {
            (None, Some(row)) => inserted.push((*row).clone()),
            (Some(row), None) => deleted.push((*row).clone()),
            (Some(before_row), Some(after_row)) => {
                if !table_rows_equal(before_row, after_row, &cfg) {
                    updated.push(RowChange {
                        before: (*before_row).clone(),
                        after: (*after_row).clone(),
                    });
                }
            }
            (None, None) => {}
        }
    }
    (inserted, deleted, updated)
}

fn multiset_delta(before: &[RowMap], after: &[RowMap]) -> (Vec<RowMap>, Vec<RowMap>) {
    let cfg = MaskingConfig::default();
    let mut before_counts = multiset(before, &cfg);
    let mut after_counts = multiset(after, &cfg);
    let mut inserted = Vec::new();
    let mut deleted = Vec::new();
    let keys: BTreeSet<String> = before_counts
        .keys()
        .chain(after_counts.keys())
        .cloned()
        .collect();
    for key in keys {
        let b = *before_counts.get(&key).unwrap_or(&0);
        let a = *after_counts.get(&key).unwrap_or(&0);
        if a > b {
            if let Some(row) = after.iter().find(|r| canonical_row_key(r, &cfg) == key) {
                for _ in 0..(a - b) {
                    inserted.push(row.clone());
                }
            }
        } else if b > a {
            if let Some(row) = before.iter().find(|r| canonical_row_key(r, &cfg) == key) {
                for _ in 0..(b - a) {
                    deleted.push(row.clone());
                }
            }
        }
        before_counts.remove(&key);
        after_counts.remove(&key);
    }
    (inserted, deleted)
}

fn index_by_pk<'a>(
    rows: &'a [RowMap],
    pk: &[String],
    cfg: &MaskingConfig,
) -> Option<BTreeMap<String, &'a RowMap>> {
    let mut map = BTreeMap::new();
    for row in rows {
        let key = pk_key(row, pk, cfg)?;
        if map.insert(key, row).is_some() {
            return None;
        }
    }
    Some(map)
}

fn pk_key(row: &RowMap, pk: &[String], cfg: &MaskingConfig) -> Option<String> {
    let mut parts = Vec::new();
    for col in pk {
        let value = lookup_row(row, col)?;
        parts.push(format!(
            "{}={}",
            col.to_ascii_uppercase(),
            crate::masking::canonical_row_key(
                &{
                    let mut m = RowMap::new();
                    m.insert("V".into(), value.clone());
                    m
                },
                cfg
            )
            .trim_start_matches("V=")
        ));
    }
    Some(parts.join(","))
}

fn snapshot_rows(snap: &TableSnapshot, table: &str) -> Vec<RowMap> {
    snap.tables
        .iter()
        .find(|(k, _)| normalize_table_name(k) == table)
        .map(|(_, rows)| rows.clone())
        .unwrap_or_default()
}

fn snapshot_pk(snap: &TableSnapshot, table: &str) -> Option<Vec<String>> {
    snap.primary_keys
        .iter()
        .find(|(k, cols)| normalize_table_name(k) == table && !cols.is_empty())
        .map(|(_, cols)| cols.iter().map(|c| c.to_ascii_uppercase()).collect())
}

fn find_delta<'a>(deltas: &'a [TableDelta], table: &str) -> Option<&'a TableDelta> {
    deltas
        .iter()
        .find(|d| normalize_table_name(&d.table) == table)
}

fn lookup_row<'a>(row: &'a RowMap, key: &str) -> Option<&'a Value> {
    row.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn multiset(rows: &[RowMap], cfg: &MaskingConfig) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts.entry(canonical_row_key(row, cfg)).or_insert(0) += 1;
    }
    counts
}

fn format_multiset(
    counts: &BTreeMap<String, usize>,
    rows: &[RowMap],
    cfg: &MaskingConfig,
) -> String {
    if counts.is_empty() {
        return "none".into();
    }
    counts
        .iter()
        .map(|(key, n)| {
            let rendered = rows
                .iter()
                .find(|r| canonical_row_key(r, cfg) == *key)
                .map(format_row)
                .unwrap_or_else(|| key.clone());
            format!("{rendered} x{n}")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn format_row(row: &BTreeMap<String, Value>) -> String {
    row.iter()
        .map(|(k, v)| format!("{k}={}", v.display()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn typed_display(value: &Value) -> String {
    format!("{}:{}", value_kind(value), value.display())
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Integer(_) => "integer",
        Value::Number(_) => "number",
        Value::Float(_) => "float",
        Value::Text(_) => "text",
        Value::Bytes(_) => "bytes",
        Value::Date(_) => "date",
        Value::Timestamp(_) => "timestamp",
        Value::Uuid(_) => "uuid",
        Value::Json(_) => "json",
        Value::Cursor(_) => "cursor",
    }
}

fn type_note(a: &Value, b: &Value, cfg: &MaskingConfig) -> Option<String> {
    if cfg.strict_types && value_kind(a) != value_kind(b) {
        Some(format!(
            "strict typing: {} vs {}",
            value_kind(a),
            value_kind(b)
        ))
    } else if cfg.strict_types {
        Some("strict typing: exact representation differs".into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exceptions::{oracle_exception, postgres_exception};
    use crate::types::CallOutcome;

    fn row(pairs: &[(&str, Value)]) -> RowMap {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn mapped_exceptions_pass() {
        let mut o = CallOutcome::ok();
        o.exception = Some(oracle_exception("ORA-01476", "divisor is equal to zero"));
        let mut p = CallOutcome::ok();
        p.exception = Some(postgres_exception("22012", "division by zero"));
        let diffs = diff_outcomes(&o, &p, &MaskingConfig::default(), &BTreeMap::new());
        assert!(diffs.is_empty());
    }

    #[test]
    fn empty_string_vs_null_fails() {
        let mut o = CallOutcome::ok();
        o.return_value = Some(Value::Text("MISSING".into()));
        let mut p = CallOutcome::ok();
        p.return_value = Some(Value::Text("".into()));
        let diffs = diff_outcomes(&o, &p, &MaskingConfig::default(), &BTreeMap::new());
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].path, "return_value");
    }

    #[test]
    fn wrong_column_update_reports_exact_columns() {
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

        let mut ora_after = before.clone();
        ora_after.tables.insert(
            "P0_PAY".into(),
            vec![row(&[
                ("ID", Value::Integer(1)),
                ("SAL", Value::Number("110".into())),
                ("COMM", Value::Number("10".into())),
            ])],
        );
        let mut pg_after = before.clone();
        pg_after.tables.insert(
            "HR.P0_PAY".into(),
            vec![row(&[
                ("ID", Value::Integer(1)),
                ("SAL", Value::Number("100".into())),
                ("COMM", Value::Number("20".into())),
            ])],
        );
        pg_after
            .primary_keys
            .insert("HR.P0_PAY".into(), vec!["ID".into()]);

        let delta_o = capture_delta(&before, &ora_after);
        let delta_p = capture_delta(&before, &pg_after);
        assert_eq!(delta_o[0].updated.len(), 1);
        assert_eq!(delta_p[0].updated.len(), 1);
        assert_eq!(delta_o[0].inserted.len(), delta_p[0].inserted.len());
        assert_eq!(delta_o[0].deleted.len(), delta_p[0].deleted.len());

        let diffs = diff_after_snapshots(&ora_after, &pg_after, &MaskingConfig::default());
        let text = diffs
            .iter()
            .map(|d| format!("{} {} {}", d.path, d.oracle, d.postgres))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            diffs.iter().any(|d| d.path.contains("SAL")),
            "expected SAL column diff, got {text}"
        );
        assert!(
            diffs.iter().any(|d| d.path.contains("COMM")),
            "expected COMM column diff, got {text}"
        );
    }

    #[test]
    fn pkless_wrong_value_update_fails() {
        let mut ora = TableSnapshot::default();
        ora.tables.insert(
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
        let mut pg = TableSnapshot::default();
        pg.tables.insert(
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
        let diffs = diff_after_snapshots(&ora, &pg, &MaskingConfig::default());
        assert!(!diffs.is_empty(), "PK-less multiset diff must fail");
        assert!(diffs[0].oracle.contains("x1") || diffs[0].postgres.contains("x2"));
    }

    #[test]
    fn table_name_normalization_pairs_schema_qualified_names() {
        let mut ora = TableSnapshot::default();
        ora.tables.insert(
            "HR.P0_SWAP".into(),
            vec![row(&[
                ("ID", Value::Integer(1)),
                ("VAL", Value::Text("B".into())),
            ])],
        );
        ora.primary_keys
            .insert("HR.P0_SWAP".into(), vec!["ID".into()]);
        let mut pg = TableSnapshot::default();
        pg.tables.insert(
            "P0_SWAP".into(),
            vec![row(&[
                ("ID", Value::Integer(1)),
                ("VAL", Value::Text("X".into())),
            ])],
        );
        pg.primary_keys.insert("P0_SWAP".into(), vec!["ID".into()]);
        let diffs = diff_after_snapshots(&ora, &pg, &MaskingConfig::default());
        assert!(diffs.iter().any(|d| d.path.contains("VAL")));
        assert!(!diffs.iter().any(|d| d.oracle.contains("HR.P0_SWAP")));
    }
}
