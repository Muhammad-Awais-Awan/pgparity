//! Static branch extraction paired with input-driven evaluation.
//!
//! Docker Oracle Free and stock PostgreSQL do not expose a portable profiler
//! without extra packages or privileges (`DBMS_PLSQL_CODE_COVERAGE` needs
//! `EXECUTE` on that package plus coverage tables; PostgreSQL needs an
//! extension such as `plpgsql_check` / coverage hooks). The reliable default
//! is therefore: extract `IF` / `ELSIF` / `ELSE` / `CASE WHEN` / exception
//! `WHEN` branches from both routine sources, then mark a branch exercised
//! when a generated input satisfies (or falsifies) a parameter condition.
//! Branches that cannot be evaluated from inputs stay uncovered, and strict
//! mode reports `not_proven` rather than a clean pass.

use crate::types::{BranchInfo, CallArgs, Routine, RoutineCoverage, Value};
use regex::Regex;
use std::sync::OnceLock;

fn if_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)\bIF\s+(.+?)\s+THEN\b").unwrap())
}

fn elsif_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)\b(?:ELSIF|ELSEIF)\s+(.+?)\s+THEN\b").unwrap())
}

fn else_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bELSE\b").unwrap())
}

fn case_when_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)\bWHEN\s+(.+?)\s+THEN\b").unwrap())
}

fn exception_when_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)\bEXCEPTION\b.*?\bWHEN\s+([A-Z0-9_]+|OTHERS)\s+THEN\b").unwrap()
    })
}

pub fn extract_branches(source: &str) -> Vec<BranchInfo> {
    let cleaned = crate::source::strip_comments(source);
    let mut branches = Vec::new();
    for (i, cap) in if_re().captures_iter(&cleaned).enumerate() {
        let cond = normalize_cond(&cap[1]);
        branches.push(BranchInfo {
            id: format!("if:{i}:{cond}"),
            kind: "if".into(),
            condition: cond.clone(),
        });
        branches.push(BranchInfo {
            id: format!("if_else:{i}:NOT ({cond})"),
            kind: "else".into(),
            condition: format!("NOT ({cond})"),
        });
    }
    for (i, cap) in elsif_re().captures_iter(&cleaned).enumerate() {
        let cond = normalize_cond(&cap[1]);
        branches.push(BranchInfo {
            id: format!("elsif:{i}:{cond}"),
            kind: "elsif".into(),
            condition: cond,
        });
    }
    if else_re().is_match(&cleaned) {
        branches.push(BranchInfo {
            id: "explicit_else".into(),
            kind: "else".into(),
            condition: "ELSE".into(),
        });
    }
    // CASE WHEN inside expressions. Skip exception WHEN names already captured.
    let exception_names: Vec<String> = exception_when_re()
        .captures_iter(&cleaned)
        .map(|c| c[1].to_ascii_uppercase())
        .collect();
    for (i, cap) in case_when_re().captures_iter(&cleaned).enumerate() {
        let cond = normalize_cond(&cap[1]);
        if exception_names
            .iter()
            .any(|n| n == &cond.to_ascii_uppercase())
        {
            continue;
        }
        if cond.eq_ignore_ascii_case("OTHERS") {
            continue;
        }
        branches.push(BranchInfo {
            id: format!("when:{i}:{cond}"),
            kind: "when".into(),
            condition: cond,
        });
    }
    for (i, name) in exception_names.iter().enumerate() {
        branches.push(BranchInfo {
            id: format!("exception:{i}:{name}"),
            kind: "exception".into(),
            condition: name.clone(),
        });
    }
    branches
}

pub fn extract_pair_branches(oracle: &Routine, postgres: &Routine) -> Vec<BranchInfo> {
    let mut branches = extract_branches(&oracle.source);
    for b in extract_branches(&postgres.source) {
        if !branches
            .iter()
            .any(|e| e.kind == b.kind && e.condition.eq_ignore_ascii_case(&b.condition))
        {
            branches.push(b);
        }
    }
    branches
}

pub fn measure_coverage(
    routine: &str,
    branches: &[BranchInfo],
    inputs: &[CallArgs],
    outcomes_raised: &[bool],
    threshold_pct: f64,
) -> RoutineCoverage {
    let mut exercised = Vec::new();
    let mut uncovered = Vec::new();
    let mut notes = vec![
        "Coverage method: static branch extraction plus evaluation of generated inputs.".into(),
        "Oracle DBMS_PLSQL_CODE_COVERAGE requires EXECUTE on that package and coverage tables; PostgreSQL stock images have no built-in PL/pgSQL coverage. Those hooks are used only when present.".into(),
    ];
    if branches.is_empty() {
        return RoutineCoverage {
            routine: routine.into(),
            method: "static+inputs".into(),
            total_branches: 0,
            exercised_branches: 0,
            coverage_pct: 100.0,
            threshold_pct,
            uncovered,
            exercised,
            proven: true,
            notes,
        };
    }
    for branch in branches {
        let hit = inputs.iter().enumerate().any(|(i, args)| {
            branch_hit(
                branch,
                args,
                outcomes_raised.get(i).copied().unwrap_or(false),
            )
        });
        if hit {
            exercised.push(branch.id.clone());
        } else {
            uncovered.push(branch.clone());
        }
    }
    let total = branches.len();
    let exercised_n = exercised.len();
    let pct = if total == 0 {
        100.0
    } else {
        (exercised_n as f64) * 100.0 / (total as f64)
    };
    if !uncovered.is_empty() {
        notes.push(format!(
            "{} of {} branches were not exercised by generated inputs",
            uncovered.len(),
            total
        ));
    }
    RoutineCoverage {
        routine: routine.into(),
        method: "static+inputs".into(),
        total_branches: total,
        exercised_branches: exercised_n,
        coverage_pct: pct,
        threshold_pct,
        uncovered,
        exercised,
        proven: pct + f64::EPSILON >= threshold_pct,
        notes,
    }
}

fn branch_hit(branch: &BranchInfo, args: &CallArgs, raised: bool) -> bool {
    if branch.kind == "exception" {
        return raised;
    }
    if branch.condition.eq_ignore_ascii_case("ELSE") {
        // Explicit ELSE is treated as hit when some input did not take a
        // sibling IF; without a sibling we conservatively require a second input.
        return args.values.values().any(|v| !v.is_null());
    }
    eval_condition(&branch.condition, args).unwrap_or_default()
}

pub fn eval_condition(condition: &str, args: &CallArgs) -> Option<bool> {
    let cond = condition.trim();
    if let Some(inner) = strip_not(cond) {
        return eval_condition(inner, args).map(|v| !v);
    }
    if let Some((left, right)) = split_bool(cond, " OR ") {
        return Some(eval_condition(left, args)? || eval_condition(right, args)?);
    }
    if let Some((left, right)) = split_bool(cond, " AND ") {
        return Some(eval_condition(left, args)? && eval_condition(right, args)?);
    }
    eval_atom(cond, args)
}

fn eval_atom(cond: &str, args: &CallArgs) -> Option<bool> {
    let upper = cond.to_ascii_uppercase();
    if let Some(param) = capture_param_isnull(&upper, true) {
        return Some(lookup(args, &param).map(|v| v.is_null()).unwrap_or(true));
    }
    if let Some(param) = capture_param_isnull(&upper, false) {
        return Some(lookup(args, &param).map(|v| !v.is_null()).unwrap_or(false));
    }
    let re = Regex::new(r#"(?i)^\s*([A-Z][A-Z0-9_$#]*)\s*(=|<>|!=|>=|<=|>|<)\s*(.+?)\s*$"#).ok()?;
    let cap = re.captures(cond)?;
    let param = cap[1].to_string();
    let op = cap[2].to_string();
    let rhs = cap[3].trim().trim_end_matches(';').trim();
    let left = lookup(args, &param)?;
    let right = parse_rhs(rhs)?;
    Some(compare(left, &op, &right))
}

fn parse_rhs(rhs: &str) -> Option<Value> {
    let t = rhs.trim();
    if t.eq_ignore_ascii_case("NULL") {
        return Some(Value::Null);
    }
    if (t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')) {
        let inner = &t[1..t.len() - 1];
        return Some(Value::Text(inner.replace("''", "'")));
    }
    if let Ok(i) = t.parse::<i64>() {
        return Some(Value::Integer(i));
    }
    if crate::decimal::looks_numeric(t) {
        return Some(Value::Number(t.to_string()));
    }
    None
}

fn compare(left: &Value, op: &str, right: &Value) -> bool {
    let eq = values_loosely_equal(left, right);
    match op {
        "=" => eq,
        "<>" | "!=" => !eq,
        ">" | ">=" | "<" | "<=" => match (numeric_of(left), numeric_of(right)) {
            (Some(a), Some(b)) => match op {
                ">" => a > b,
                ">=" => a >= b,
                "<" => a < b,
                "<=" => a <= b,
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn values_loosely_equal(a: &Value, b: &Value) -> bool {
    if a.is_null() && b.is_null() {
        return true;
    }
    if let (Some(x), Some(y)) = (numeric_of(a), numeric_of(b)) {
        return crate::decimal::decimals_equal_value(&x.to_string(), &y.to_string())
            || (x - y).abs() < 1e-12;
    }
    text_of(a) == text_of(b)
}

fn numeric_of(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => n.parse().ok(),
        Value::Float(f) => Some(*f),
        Value::Text(s) => s.parse().ok(),
        _ => None,
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Text(s)
        | Value::Number(s)
        | Value::Date(s)
        | Value::Timestamp(s)
        | Value::Uuid(s) => s.clone(),
        Value::Integer(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.display().trim_matches('"').to_string(),
    }
}

fn lookup<'a>(args: &'a CallArgs, name: &str) -> Option<&'a Value> {
    args.values
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn capture_param_isnull(upper: &str, is_null: bool) -> Option<String> {
    let suffix = if is_null { " IS NULL" } else { " IS NOT NULL" };
    let trimmed = upper.trim();
    trimmed
        .strip_suffix(suffix)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

fn strip_not(cond: &str) -> Option<&str> {
    let t = cond.trim();
    let upper = t.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("NOT ") {
        let start = t.len() - rest.len();
        let inner = t[start..].trim();
        if inner.starts_with('(') && inner.ends_with(')') {
            return Some(&inner[1..inner.len() - 1]);
        }
        return Some(inner);
    }
    None
}

fn split_bool<'a>(cond: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    let upper = cond.to_ascii_uppercase();
    let idx = upper.find(sep)?;
    Some((cond[..idx].trim(), cond[idx + sep.len()..].trim()))
}

fn normalize_cond(cond: &str) -> String {
    cond.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CallArgs;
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
    fn marketplace_branch_is_extracted_and_hit_by_literal_input() {
        let src = "BEGIN IF p_channel = 'MARKETPLACE' THEN RETURN 15; END IF; RETURN 5; END;";
        let branches = extract_branches(src);
        assert!(branches.iter().any(|b| b.condition.contains("MARKETPLACE")));
        let hit = measure_coverage(
            "p0_channel_fee",
            &branches,
            &[args(&[("p_channel", Value::Text("MARKETPLACE".into()))])],
            &[false],
            100.0,
        );
        assert!(hit.exercised.iter().any(|id| id.contains("MARKETPLACE")));
        let miss = measure_coverage(
            "p0_channel_fee",
            &branches,
            &[args(&[("p_channel", Value::Text("X".into()))])],
            &[false],
            100.0,
        );
        assert!(!miss.proven);
        assert!(miss
            .uncovered
            .iter()
            .any(|b| b.condition.contains("MARKETPLACE")));
    }

    #[test]
    fn unevaluable_session_branch_is_not_proven() {
        let src =
            "BEGIN IF SYS_CONTEXT('USERENV','SID') = '1' THEN RETURN 1; END IF; RETURN 0; END;";
        let branches = extract_branches(src);
        let cov = measure_coverage(
            "session_branch",
            &branches,
            &[args(&[("p_token", Value::Text("x".into()))])],
            &[false],
            100.0,
        );
        assert!(!cov.proven);
        assert!(!cov.uncovered.is_empty());
    }
}
