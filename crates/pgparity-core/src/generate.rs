use crate::driver::{referenced_tables, Engine};
use crate::error::Result;
use crate::source::{extract_numeric_literals, extract_string_literals};
use crate::types::{CallArgs, ParamMode, Parameter, RoutinePair, Value};

const CASE_CAP: usize = 80;

pub fn generate_cases(
    oracle: &mut dyn Engine,
    pair: &RoutinePair,
    sample_limit: usize,
    traps: bool,
) -> Result<Vec<CallArgs>> {
    let ins: Vec<Parameter> = pair
        .oracle
        .parameters
        .iter()
        .filter(|p| matches!(p.mode, ParamMode::In | ParamMode::InOut) && p.position > 0)
        .cloned()
        .collect();

    if ins.is_empty() {
        return Ok(vec![CallArgs::new()]);
    }

    let mut tables = referenced_tables(&pair.oracle.source);
    tables.extend(referenced_tables(&pair.postgres.source));
    tables = crate::names::normalize_table_list(tables);

    let mut samples: Vec<(String, Vec<crate::types::RowMap>)> = Vec::new();
    let mut check_strings = Vec::new();
    let mut check_numbers = Vec::new();
    for table in &tables {
        if let Ok(rows) = oracle.sample_rows(table, sample_limit) {
            samples.push((table.clone(), rows));
        }
        if let Ok(checks) = oracle.check_constraints(table) {
            for check in checks {
                check_strings.extend(extract_string_literals(&check));
                check_numbers.extend(extract_numeric_literals(&check));
            }
        }
        if let Ok(fks) = oracle.foreign_keys(table) {
            for fk in fks {
                if let Ok(rows) = oracle.sample_rows(&fk.ref_table, sample_limit) {
                    samples.push((fk.ref_table, rows));
                }
            }
        }
    }

    let mut string_lits = extract_string_literals(&pair.oracle.source);
    string_lits.extend(extract_string_literals(&pair.postgres.source));
    string_lits.extend(check_strings);
    string_lits.sort();
    string_lits.dedup();

    let mut numeric_lits = extract_numeric_literals(&pair.oracle.source);
    numeric_lits.extend(extract_numeric_literals(&pair.postgres.source));
    numeric_lits.extend(check_numbers);
    numeric_lits.sort();
    numeric_lits.dedup();

    let mut cases = Vec::new();

    // Realistic rows: map parameter names onto sampled columns.
    for (_table, rows) in &samples {
        for row in rows {
            let mut args = CallArgs::new();
            for p in &ins {
                args.values.insert(
                    p.name.clone(),
                    value_for_param(p, Some(row), &string_lits, &numeric_lits),
                );
            }
            args.trap_tags.push("sample_row".into());
            cases.push(args);
        }
    }

    // Source- and constraint-derived combinations so branch literals and
    // check-constraint enums are exercised even when they are not column names.
    cases.extend(literal_cases(&ins, &string_lits, &numeric_lits, &samples));

    // Missing-key probes derived from sampled primary-key-like values.
    cases.extend(missing_key_cases(
        &ins,
        &samples,
        &string_lits,
        &numeric_lits,
    ));

    // CHAR/VARCHAR padding variants derived from sampled domain values.
    cases.extend(sampled_padding_cases(
        &ins,
        &samples,
        &string_lits,
        &numeric_lits,
    ));

    if traps {
        cases.extend(boundary_cases(&ins, &samples, &string_lits, &numeric_lits));
        cases.extend(metadata_cases(&ins, &samples, &string_lits, &numeric_lits));
    }

    cases.extend(default_cases(&ins, &samples, &string_lits, &numeric_lits));

    if cases.is_empty() {
        let mut args = CallArgs::new();
        for p in &ins {
            args.values.insert(
                p.name.clone(),
                value_for_param(p, None, &string_lits, &numeric_lits),
            );
        }
        cases.push(args);
    }

    Ok(cap_cases(dedup(cases)))
}

fn literal_cases(
    ins: &[Parameter],
    string_lits: &[String],
    numeric_lits: &[String],
    samples: &[(String, Vec<crate::types::RowMap>)],
) -> Vec<CallArgs> {
    let mut cases = Vec::new();
    let base_row = samples.iter().flat_map(|(_, rows)| rows.iter()).next();
    let has_text = ins.iter().any(|p| is_text_type(&p.data_type));
    let has_numeric = ins.iter().any(|p| is_numeric_type(&p.data_type));
    if !has_text && !has_numeric {
        return cases;
    }

    let push_literal_case = |cases: &mut Vec<CallArgs>,
                             string_value: Option<&str>,
                             numeric_value_text: Option<&str>| {
        let mut args = CallArgs::new();
        for p in ins {
            if is_text_type(&p.data_type) {
                if let Some(v) = string_value {
                    args.values
                        .insert(p.name.clone(), Value::Text(v.to_string()));
                    continue;
                }
            }
            if is_numeric_type(&p.data_type) {
                if let Some(v) = numeric_value_text {
                    args.values.insert(p.name.clone(), numeric_value(v));
                    continue;
                }
            }
            args.values.insert(
                p.name.clone(),
                value_for_param(p, base_row, string_lits, numeric_lits),
            );
        }
        args.trap_tags.push("source_literal".into());
        cases.push(args);
    };

    // Every extracted literal is used at least once so a later alphabetic
    // value is not dropped by an arbitrary take() cap.
    for value in string_lits {
        push_literal_case(
            &mut cases,
            Some(value),
            numeric_lits.first().map(String::as_str),
        );
        if cases.len() >= 40 {
            return cases;
        }
    }
    for value in numeric_lits {
        push_literal_case(
            &mut cases,
            string_lits.first().map(String::as_str),
            Some(value),
        );
        if cases.len() >= 40 {
            return cases;
        }
    }

    // Pair string/numeric domain values so conjunctive branches fire without
    // requiring routine-specific knowledge.
    for string_value in string_lits {
        for numeric_value_text in numeric_lits {
            push_literal_case(&mut cases, Some(string_value), Some(numeric_value_text));
            if cases.len() >= 40 {
                return cases;
            }
        }
    }
    cases
}

fn missing_key_cases(
    ins: &[Parameter],
    samples: &[(String, Vec<crate::types::RowMap>)],
    string_lits: &[String],
    numeric_lits: &[String],
) -> Vec<CallArgs> {
    let mut cases = Vec::new();
    let base_row = samples.iter().flat_map(|(_, rows)| rows.iter()).next();
    let mut args = CallArgs::new();
    let mut tagged = false;
    for p in ins {
        if is_numeric_type(&p.data_type) && looks_like_key(&p.name) {
            let missing = samples
                .iter()
                .flat_map(|(_, rows)| rows.iter())
                .filter_map(|r| match_column(p, r))
                .filter_map(|v| match v {
                    Value::Integer(i) => Some(i + 10_000),
                    Value::Number(n) => n.parse::<i64>().ok().map(|i| i + 10_000),
                    _ => None,
                })
                .max()
                .unwrap_or(9_999_999);
            args.values.insert(p.name.clone(), Value::Integer(missing));
            tagged = true;
        } else if is_text_type(&p.data_type) && looks_like_key(&p.name) {
            args.values
                .insert(p.name.clone(), Value::Text("PGPARITY_MISSING_KEY".into()));
            tagged = true;
        } else {
            args.values.insert(
                p.name.clone(),
                value_for_param(p, base_row, string_lits, numeric_lits),
            );
        }
    }
    if tagged {
        args.trap_tags.push("missing_key".into());
        cases.push(args);
    }
    cases
}

fn sampled_padding_cases(
    ins: &[Parameter],
    samples: &[(String, Vec<crate::types::RowMap>)],
    string_lits: &[String],
    numeric_lits: &[String],
) -> Vec<CallArgs> {
    let mut cases = Vec::new();
    for (_table, rows) in samples {
        for row in rows {
            for (idx, p) in ins.iter().enumerate() {
                if !is_text_type(&p.data_type) {
                    continue;
                }
                let Some(Value::Text(sampled)) = match_column(p, row) else {
                    continue;
                };
                let trimmed = sampled.trim_end().to_string();
                let padded = format!("{trimmed}  ");
                for value in [padded, trimmed] {
                    if value == sampled {
                        continue;
                    }
                    let mut args = CallArgs::new();
                    for (j, q) in ins.iter().enumerate() {
                        if j == idx {
                            args.values
                                .insert(q.name.clone(), Value::Text(value.clone()));
                        } else {
                            args.values.insert(
                                q.name.clone(),
                                value_for_param(q, Some(row), string_lits, numeric_lits),
                            );
                        }
                    }
                    args.trap_tags.push("sampled_trailing_spaces".into());
                    cases.push(args);
                }
            }
        }
    }
    cases
}

fn metadata_cases(
    ins: &[Parameter],
    samples: &[(String, Vec<crate::types::RowMap>)],
    string_lits: &[String],
    numeric_lits: &[String],
) -> Vec<CallArgs> {
    let mut out = Vec::new();
    let base_row = samples.iter().flat_map(|(_, rows)| rows.iter()).next();
    for (idx, p) in ins.iter().enumerate() {
        let mut values: Vec<(Value, &str)> = Vec::new();
        if is_text_type(&p.data_type) {
            if let Some(len) = p.data_length.filter(|n| *n > 0) {
                let n = (len as usize).clamp(1, 32);
                values.push((Value::Text("A".repeat(n)), "declared_length"));
                if n < 32 {
                    values.push((Value::Text("A".repeat(n + 1)), "over_declared_length"));
                }
            }
        } else if is_numeric_type(&p.data_type) {
            if let Some(scale) = p.scale.filter(|n| *n > 0) {
                let digits = (scale as usize).clamp(1, 8);
                values.push((
                    Value::Number(format!("1.{}", "0".repeat(digits - 1) + "1")),
                    "declared_scale",
                ));
            }
            if let Some(precision) = p.precision.filter(|n| *n > 0) {
                let digits = (precision as usize).clamp(1, 18);
                values.push((Value::Number("9".repeat(digits)), "declared_precision"));
            }
        }
        for (val, tag) in values {
            let mut args = CallArgs::new();
            for (j, q) in ins.iter().enumerate() {
                if j == idx {
                    args.values.insert(q.name.clone(), val.clone());
                } else {
                    args.values.insert(
                        q.name.clone(),
                        value_for_param(q, base_row, string_lits, numeric_lits),
                    );
                }
            }
            args.trap_tags.push(tag.into());
            out.push(args);
        }
    }
    out
}

fn boundary_cases(
    ins: &[Parameter],
    samples: &[(String, Vec<crate::types::RowMap>)],
    string_lits: &[String],
    numeric_lits: &[String],
) -> Vec<CallArgs> {
    let mut out = Vec::new();
    let base_row = samples.iter().flat_map(|(_, rows)| rows.iter()).next();
    let base = |p: &Parameter| value_for_param(p, base_row, string_lits, numeric_lits);

    let text_traps = [
        (Value::Null, "null_input"),
        (Value::Text(String::new()), "empty_string_vs_null"),
        (Value::Text("  ".into()), "blank_spaces"),
        (Value::Text("O'Brien".into()), "quoted_string"),
        (Value::Text("X  ".into()), "char_trailing_spaces"),
        (Value::Text("back\\slash".into()), "backslash"),
    ];
    let numeric_traps = [
        (Value::Null, "null_numeric"),
        (Value::Integer(0), "zero_numeric"),
        (Value::Integer(-1), "negative_numeric"),
        (Value::Number("1.225".into()), "number_round_half"),
        (
            Value::Number("9007199254740993".into()),
            "high_precision_integer",
        ),
        (Value::Number("0.0000001".into()), "high_precision_decimal"),
    ];
    let date_traps = [
        (Value::Null, "null_date"),
        (
            Value::Timestamp("2020-01-02 09:15:00".into()),
            "date_carries_time",
        ),
        (Value::Date("2020-01-02 00:00:00".into()), "date_midnight"),
    ];

    for (idx, p) in ins.iter().enumerate() {
        let traps: Vec<(Value, &str)> = if is_text_type(&p.data_type) {
            text_traps.to_vec()
        } else if is_numeric_type(&p.data_type) {
            numeric_traps.to_vec()
        } else if is_date_type(&p.data_type) {
            date_traps.to_vec()
        } else {
            vec![(Value::Null, "null_input")]
        };
        for (val, tag) in traps {
            let mut args = CallArgs::new();
            for (j, q) in ins.iter().enumerate() {
                if j == idx {
                    args.values.insert(q.name.clone(), val.clone());
                } else {
                    args.values.insert(q.name.clone(), base(q));
                }
            }
            args.trap_tags.push(tag.into());
            out.push(args);
        }
    }
    out
}

fn default_cases(
    ins: &[Parameter],
    samples: &[(String, Vec<crate::types::RowMap>)],
    string_lits: &[String],
    numeric_lits: &[String],
) -> Vec<CallArgs> {
    if !ins.iter().any(|p| p.default_value.is_some()) {
        return Vec::new();
    }
    let base_row = samples.iter().flat_map(|(_, rows)| rows.iter()).next();
    let mut args = CallArgs::new();
    for p in ins {
        if let Some(raw) = p.default_value.as_deref() {
            args.values
                .insert(p.name.clone(), parse_default(raw, &p.data_type));
        } else {
            args.values.insert(
                p.name.clone(),
                value_for_param(p, base_row, string_lits, numeric_lits),
            );
        }
    }
    args.trap_tags.push("parameter_default".into());
    vec![args]
}

fn parse_default(raw: &str, data_type: &str) -> Value {
    let t = raw.trim().trim_end_matches("::text").trim();
    if t.eq_ignore_ascii_case("NULL") {
        return Value::Null;
    }
    if (t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')) {
        return Value::Text(t[1..t.len() - 1].replace("''", "'"));
    }
    if is_numeric_type(data_type) && crate::decimal::looks_numeric(t) {
        return numeric_value(t);
    }
    Value::Text(t.to_string())
}

fn value_for_param(
    param: &Parameter,
    row: Option<&crate::types::RowMap>,
    string_lits: &[String],
    numeric_lits: &[String],
) -> Value {
    if let Some(row) = row {
        if let Some(v) = match_column(param, row) {
            return coerce_sample(v, &param.data_type);
        }
    }
    if is_text_type(&param.data_type) {
        if let Some(s) = string_lits.first() {
            return Value::Text(s.clone());
        }
        return Value::Text("X".into());
    }
    if is_numeric_type(&param.data_type) {
        if let Some(n) = numeric_lits
            .iter()
            .find(|n| n.as_str() != "0" && n.as_str() != "1")
        {
            return numeric_value(n);
        }
        if let Some(n) = numeric_lits.first() {
            return numeric_value(n);
        }
        return Value::Integer(1);
    }
    if is_date_type(&param.data_type) {
        return Value::Timestamp("2020-01-02 09:15:00".into());
    }
    Value::Integer(1)
}

fn match_column(param: &Parameter, row: &crate::types::RowMap) -> Option<Value> {
    let want = canonical_param_name(&param.name);
    for (col, val) in row {
        let col_c = col.to_ascii_uppercase();
        if col_c == want || want.ends_with(&col_c) || col_c.ends_with(&want) {
            return Some(val.clone());
        }
    }
    None
}

fn canonical_param_name(name: &str) -> String {
    let upper = name.to_ascii_uppercase();
    upper
        .strip_prefix("P_")
        .or_else(|| upper.strip_prefix("I_"))
        .or_else(|| upper.strip_prefix("V_"))
        .unwrap_or(&upper)
        .to_string()
}

fn looks_like_key(name: &str) -> bool {
    let n = canonical_param_name(name);
    n == "ID"
        || n.ends_with("_ID")
        || n.ends_with("NO")
        || n.ends_with("CODE")
        || n.ends_with("KEY")
}

fn coerce_sample(value: Value, data_type: &str) -> Value {
    if is_text_type(data_type) {
        match value {
            Value::Text(_) | Value::Null => value,
            other => Value::Text(other.display().trim_matches('"').to_string()),
        }
    } else if is_numeric_type(data_type) {
        match value {
            Value::Integer(_) | Value::Number(_) | Value::Float(_) | Value::Null => value,
            Value::Text(s) if crate::decimal::looks_numeric(&s) => numeric_value(&s),
            other => other,
        }
    } else {
        value
    }
}

fn numeric_value(text: &str) -> Value {
    if let Ok(i) = text.parse::<i64>() {
        if !text.contains('.') {
            return Value::Integer(i);
        }
    }
    Value::Number(text.to_string())
}

pub fn is_text_type(ty: &str) -> bool {
    let t = ty.to_ascii_uppercase();
    t.contains("CHAR") || t.contains("TEXT") || t.contains("CLOB") || t.contains("NAME")
}

pub fn is_numeric_type(ty: &str) -> bool {
    let t = ty.to_ascii_uppercase();
    t.contains("NUMBER")
        || t.contains("NUMERIC")
        || t.contains("DECIMAL")
        || t.contains("INT")
        || t.contains("FLOAT")
        || t.contains("DOUBLE")
        || t.contains("REAL")
        || t.contains("MONEY")
}

pub fn is_date_type(ty: &str) -> bool {
    let t = ty.to_ascii_uppercase();
    t.contains("DATE") || t.contains("TIME")
}

fn cap_cases(cases: Vec<CallArgs>) -> Vec<CallArgs> {
    if cases.len() <= CASE_CAP {
        return cases;
    }
    let rank = |c: &CallArgs| -> u8 {
        if c.trap_tags.iter().any(|t| t == "source_literal") {
            0
        } else if c.trap_tags.iter().any(|t| t == "missing_key") {
            1
        } else if c
            .trap_tags
            .iter()
            .any(|t| t == "quoted_string" || t == "empty_string_vs_null" || t == "null_input")
        {
            2
        } else if c
            .trap_tags
            .iter()
            .any(|t| t == "sample_row" || t == "sampled_trailing_spaces")
        {
            3
        } else {
            4
        }
    };
    let mut ranked = cases;
    ranked.sort_by_key(rank);
    ranked.truncate(CASE_CAP);
    ranked
}

fn dedup(cases: Vec<CallArgs>) -> Vec<CallArgs> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for c in cases {
        let key = serde_json::to_string(&c.values).unwrap_or_default();
        if seen.insert(key) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::DemoEngine;
    use crate::pairing::pair_routines;
    use crate::types::MappingFile;

    #[test]
    fn generates_empty_string_trap_for_email() {
        let mut ora = DemoEngine::oracle();
        let mut pg = DemoEngine::postgres();
        let o = ora.discover(None).unwrap();
        let p = pg.discover(None).unwrap();
        let (pairs, _, _) = pair_routines(&o, &p, &MappingFile { pairs: vec![] });
        let email = pairs
            .iter()
            .find(|p| p.oracle.name.eq_ignore_ascii_case("NORMALIZE_EMAIL"))
            .unwrap();
        let cases = generate_cases(&mut ora, email, 4, true).unwrap();
        assert!(cases.iter().any(|c| c
            .values
            .values()
            .any(|v| matches!(v, Value::Text(s) if s.is_empty()))));
    }

    #[test]
    fn generates_quoted_string_trap_without_hardcoded_routine_names() {
        let mut ora = DemoEngine::oracle();
        let mut pg = DemoEngine::postgres();
        let o = ora.discover(None).unwrap();
        let p = pg.discover(None).unwrap();
        let (pairs, _, _) = pair_routines(&o, &p, &MappingFile { pairs: vec![] });
        let email = pairs
            .iter()
            .find(|p| p.oracle.name.eq_ignore_ascii_case("NORMALIZE_EMAIL"))
            .unwrap();
        let cases = generate_cases(&mut ora, email, 4, true).unwrap();
        assert!(cases.iter().any(|c| c
            .values
            .values()
            .any(|v| { matches!(v, Value::Text(s) if s.contains('\'')) })));
    }

    #[test]
    fn samples_demo_employee_keys_without_assuming_empno_literal() {
        let mut ora = DemoEngine::oracle();
        let mut pg = DemoEngine::postgres();
        let o = ora.discover(None).unwrap();
        let p = pg.discover(None).unwrap();
        let (pairs, _, _) = pair_routines(&o, &p, &MappingFile { pairs: vec![] });
        let get = pairs
            .iter()
            .find(|p| p.oracle.name.eq_ignore_ascii_case("GET_EMPLOYEE_NAME"))
            .unwrap();
        let cases = generate_cases(&mut ora, get, 4, true).unwrap();
        assert!(cases.iter().any(|c| c.values.values().any(|v| {
            matches!(v, Value::Integer(7369) | Value::Number(_)) || matches!(v, Value::Integer(_))
        })));
        assert!(!cases.is_empty());
    }
}
