use crate::types::DbException;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

fn ora_code_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)ORA-(\d{5})").unwrap())
}

/// Map well-known Oracle errors onto PostgreSQL SQLSTATE values used by Ora2Pg
/// and typical PL/pgSQL conversions. Application errors (`ORA-20000`–`ORA-20999`)
/// and the `ORA-06512` stack line are intentionally unmapped.
pub fn map_oracle_to_sqlstate(code: &str) -> Option<&'static str> {
    let n = oracle_code_number(code)?;
    if n == 6512 || (20000..=20999).contains(&n) {
        return None;
    }
    Some(match n {
        1 => "23505",                  // unique_violation
        54 => "55P03",                 // lock_not_available
        60 => "40P01",                 // deadlock_detected
        100 | 1403 => "P0002",         // no_data_found
        1422 => "P0003",               // too_many_rows (Ora2Pg convention)
        1476 => "22012",               // division_by_zero
        1722 => "22P02",               // invalid_text_representation
        1830 | 1861 | 1843 => "22007", // invalid_datetime_format
        6500 | 6502 => "22000",        // data_exception / value_error
        2290 => "23514",               // check_violation
        2291 | 2292 => "23503",        // foreign_key_violation
        1400 | 1407 => "23502",        // not_null_violation
        12899 => "22001",              // string_data_right_truncation
        4043 => "42P01",               // undefined_table
        942 => "42P01",
        904 => "42703",  // undefined_column
        6550 => "42601", // syntax_error
        _ => return None,
    })
}

pub fn map_postgres_sqlstate(sqlstate: &str) -> String {
    sqlstate.to_string()
}

pub fn oracle_code_number(code: &str) -> Option<i32> {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

pub fn is_application_error(code: &str) -> bool {
    oracle_code_number(code)
        .map(|n| (20000..=20999).contains(&n))
        .unwrap_or(false)
}

/// Prefer the first non-stack Oracle code in `message`. `ORA-06512` is a stack
/// trace line, not the application error.
pub fn root_oracle_code(code: &str, message: &str) -> String {
    let mut found = Vec::new();
    if let Some(n) = oracle_code_number(code) {
        found.push(n);
    }
    for cap in ora_code_re().captures_iter(message) {
        if let Ok(n) = cap[1].parse::<i32>() {
            found.push(n);
        }
    }
    if let Some(n) = found.iter().copied().find(|n| *n != 6512) {
        return format!("ORA-{n:05}");
    }
    if let Some(n) = oracle_code_number(code) {
        return format!("ORA-{n:05}");
    }
    code.to_string()
}

pub fn exceptions_equivalent(oracle: &DbException, postgres: &DbException) -> bool {
    exceptions_equivalent_with_map(oracle, postgres, &BTreeMap::new())
}

pub fn exceptions_equivalent_with_map(
    oracle: &DbException,
    postgres: &DbException,
    custom: &BTreeMap<String, String>,
) -> bool {
    let ora_code = root_oracle_code(&oracle.code, &oracle.message);
    let pg_state = postgres
        .sqlstate
        .clone()
        .or(postgres.mapped_sqlstate.clone())
        .unwrap_or_else(|| postgres.code.clone());

    if let Some(mapped) = custom_map_lookup(custom, &ora_code) {
        return mapped.eq_ignore_ascii_case(&pg_state);
    }

    if is_application_error(&ora_code) {
        let ora_app = oracle_code_number(&ora_code);
        let pg_app = postgres_application_code(postgres);
        return match (ora_app, pg_app) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
    }

    let ora_mapped = oracle
        .mapped_sqlstate
        .clone()
        .filter(|_| !is_application_error(&ora_code) && oracle_code_number(&ora_code) != Some(6512))
        .or_else(|| map_oracle_to_sqlstate(&ora_code).map(|s| s.to_string()));
    match ora_mapped {
        Some(a) => a == pg_state,
        None => false,
    }
}

fn custom_map_lookup(custom: &BTreeMap<String, String>, ora_code: &str) -> Option<String> {
    let n = oracle_code_number(ora_code)?;
    custom
        .get(ora_code)
        .or_else(|| custom.get(&format!("ORA-{n:05}")))
        .or_else(|| custom.get(&n.to_string()))
        .or_else(|| custom.get(&format!("{n:05}")))
        .cloned()
}

fn postgres_application_code(postgres: &DbException) -> Option<i32> {
    if let Some(n) = oracle_code_number(&postgres.code) {
        if (20000..=20999).contains(&n) {
            return Some(n);
        }
    }
    for cap in ora_code_re().captures_iter(&postgres.message) {
        if let Ok(n) = cap[1].parse::<i32>() {
            if (20000..=20999).contains(&n) {
                return Some(n);
            }
        }
    }
    let re = Regex::new(r"(?i)(?:ORA-|SQLSTATE\s+|error\s+|code\s+)?-?(20\d{3})\b").ok()?;
    re.captures(&postgres.message)
        .and_then(|c| c[1].parse().ok())
}

pub fn oracle_exception(code: impl Into<String>, message: impl Into<String>) -> DbException {
    let message = message.into();
    let code = root_oracle_code(&code.into(), &message);
    let mapped = map_oracle_to_sqlstate(&code).map(|s| s.to_string());
    DbException {
        code,
        sqlstate: None,
        message,
        mapped_sqlstate: mapped,
    }
}

pub fn postgres_exception(sqlstate: impl Into<String>, message: impl Into<String>) -> DbException {
    let sqlstate = sqlstate.into();
    DbException {
        code: sqlstate.clone(),
        sqlstate: Some(sqlstate.clone()),
        message: message.into(),
        mapped_sqlstate: Some(sqlstate),
    }
}

pub fn load_error_map(
    path: Option<&std::path::Path>,
) -> crate::error::Result<BTreeMap<String, String>> {
    let Some(path) = path else {
        return Ok(BTreeMap::new());
    };
    let text = std::fs::read_to_string(path)?;
    if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("toml"))
        .unwrap_or(false)
    {
        Ok(toml::from_str(&text)?)
    } else if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
    {
        Ok(serde_json::from_str(&text)?)
    } else {
        Ok(serde_yaml::from_str(&text)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_no_data_found_and_div_zero() {
        assert_eq!(map_oracle_to_sqlstate("ORA-01403"), Some("P0002"));
        assert_eq!(map_oracle_to_sqlstate("1476"), Some("22012"));
        let ora = oracle_exception("ORA-01476", "divisor is equal to zero");
        let pg = postgres_exception("22012", "division by zero");
        assert!(exceptions_equivalent(&ora, &pg));
    }

    #[test]
    fn mismatch_is_detected() {
        let ora = oracle_exception("ORA-01403", "no data found");
        let pg = postgres_exception("22012", "division by zero");
        assert!(!exceptions_equivalent(&ora, &pg));
    }

    #[test]
    fn stack_trace_06512_is_not_an_application_error() {
        assert_eq!(map_oracle_to_sqlstate("ORA-06512"), None);
        let ora = oracle_exception(
            "ORA-06512",
            "ORA-20001: insufficient funds\nORA-06512: at line 4",
        );
        assert_eq!(ora.code, "ORA-20001");
        let pg = postgres_exception("P0001", "insufficient funds");
        assert!(
            !exceptions_equivalent(&ora, &pg),
            "application errors must not silently match P0001"
        );
    }

    #[test]
    fn application_error_codes_must_match() {
        let ora_a = oracle_exception("ORA-20001", "ORA-20001: insufficient funds");
        let ora_b = oracle_exception("ORA-20002", "ORA-20002: account locked");
        let pg_a = postgres_exception("P0001", "ORA-20001: insufficient funds");
        let pg_b = postgres_exception("P0001", "ORA-20002: account locked");
        assert!(exceptions_equivalent(&ora_a, &pg_a));
        assert!(!exceptions_equivalent(&ora_a, &pg_b));
        assert!(!exceptions_equivalent(&ora_a, &ora_b_as_pg(&ora_b)));
    }

    fn ora_b_as_pg(ora: &DbException) -> DbException {
        postgres_exception("P0001", format!("{} {}", ora.code, ora.message))
    }

    #[test]
    fn custom_map_can_equate_application_error() {
        let ora = oracle_exception("ORA-20001", "ORA-20001: insufficient funds");
        let pg = postgres_exception("P0001", "insufficient funds");
        let mut custom = BTreeMap::new();
        custom.insert("ORA-20001".into(), "P0001".into());
        assert!(exceptions_equivalent_with_map(&ora, &pg, &custom));
        custom.insert("ORA-20001".into(), "P0002".into());
        assert!(!exceptions_equivalent_with_map(&ora, &pg, &custom));
    }
}
