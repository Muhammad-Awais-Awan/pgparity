use crate::decimal::{
    canonical_numeric_text, decimals_equal_repr, decimals_equal_value, looks_numeric,
};
use crate::types::{MaskingConfig, RowMap, Value};
use regex::Regex;
use std::sync::OnceLock;

fn uuid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
    })
}

fn clock_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}([ T]\d{2}:\d{2}:\d{2}(\.\d+)?)?").unwrap())
}

pub fn mask_value(value: &Value, cfg: &MaskingConfig, hint: Option<&str>) -> Value {
    match value {
        Value::Cursor(rows) => Value::Cursor(rows.iter().map(|r| mask_row(r, cfg)).collect()),
        Value::Uuid(u) if cfg.mask_uuids => {
            let _ = u;
            Value::Text("<MASKED_UUID>".into())
        }
        Value::Text(s) if cfg.mask_uuids && uuid_re().is_match(s) => {
            Value::Text("<MASKED_UUID>".into())
        }
        Value::Timestamp(_) | Value::Date(_) if cfg.mask_clocks && looks_like_clock_hint(hint) => {
            Value::Text("<MASKED_CLOCK>".into())
        }
        Value::Text(s)
            if cfg.mask_clocks && looks_like_clock_hint(hint) && clock_re().is_match(s) =>
        {
            Value::Text("<MASKED_CLOCK>".into())
        }
        Value::Integer(_) | Value::Number(_) if cfg.mask_sequences && looks_like_seq_hint(hint) => {
            Value::Text("<MASKED_ID>".into())
        }
        Value::Text(s) if cfg.mask_sequences && looks_like_seq_hint(hint) && looks_numeric(s) => {
            Value::Text("<MASKED_ID>".into())
        }
        other => other.clone(),
    }
}

fn looks_like_clock_hint(hint: Option<&str>) -> bool {
    hint.map(|h| {
        let h = h.to_ascii_lowercase();
        h.contains("date")
            || h.contains("time")
            || h.contains("clock")
            || h.contains("sysdate")
            || h.contains("now")
            || h.contains("stamp")
    })
    .unwrap_or(false)
}

fn looks_like_seq_hint(hint: Option<&str>) -> bool {
    hint.map(|h| {
        let h = h.to_ascii_lowercase();
        h.ends_with("id") || h.contains("seq") || h.contains("nextval") || h.contains("generated")
    })
    .unwrap_or(false)
}

pub fn mask_row(row: &RowMap, cfg: &MaskingConfig) -> RowMap {
    row.iter()
        .map(|(k, v)| (k.clone(), mask_value(v, cfg, Some(k))))
        .collect()
}

/// Return / OUT comparison. Defaults to strict type and representation checks.
pub fn values_equal(a: &Value, b: &Value, cfg: &MaskingConfig) -> bool {
    if cfg.strict_types {
        strict_values_equal(a, b, cfg)
    } else {
        table_values_equal(a, b, cfg)
    }
}

/// Table-row comparison. Numeric values may arrive as Integer, Number, or
/// numeric text depending on the driver, but the exact decimal value must match.
pub fn table_values_equal(a: &Value, b: &Value, cfg: &MaskingConfig) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Float(x), Value::Float(y)) => (x - y).abs() <= cfg.float_tolerance,
        _ if numeric_text(a).is_some() && numeric_text(b).is_some() => {
            decimals_equal_value(&numeric_text(a).unwrap(), &numeric_text(b).unwrap())
        }
        (Value::Text(x), Value::Text(y)) => text_equal(x, y, cfg),
        (Value::Date(x), Value::Date(y))
        | (Value::Timestamp(x), Value::Timestamp(y))
        | (Value::Date(x), Value::Timestamp(y))
        | (Value::Timestamp(x), Value::Date(y)) => normalize_datetime(x) == normalize_datetime(y),
        (Value::Cursor(a), Value::Cursor(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(ra, rb)| table_rows_equal(ra, rb, cfg))
        }
        _ => a == b,
    }
}

fn strict_values_equal(a: &Value, b: &Value, cfg: &MaskingConfig) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Integer(x), Value::Integer(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => decimals_equal_repr(x, y),
        (Value::Float(x), Value::Float(y)) => (x - y).abs() <= cfg.float_tolerance,
        (Value::Text(x), Value::Text(y)) => text_equal(x, y, cfg),
        (Value::Bytes(x), Value::Bytes(y)) => x == y,
        (Value::Date(x), Value::Date(y)) => normalize_datetime(x) == normalize_datetime(y),
        (Value::Timestamp(x), Value::Timestamp(y)) => {
            normalize_datetime(x) == normalize_datetime(y)
        }
        (Value::Uuid(x), Value::Uuid(y)) => x.eq_ignore_ascii_case(y),
        (Value::Json(x), Value::Json(y)) => x == y,
        (Value::Cursor(a), Value::Cursor(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(ra, rb)| rows_equal(ra, rb, cfg))
        }
        _ => false,
    }
}

fn numeric_text(value: &Value) -> Option<String> {
    match value {
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(n) => Some(n.clone()),
        Value::Text(s) if looks_numeric(s) => Some(s.clone()),
        _ => None,
    }
}

pub fn canonical_row_key(row: &RowMap, cfg: &MaskingConfig) -> String {
    let mut parts = Vec::new();
    for (k, v) in row {
        parts.push(format!("{k}={}", canonical_value(v, cfg)));
    }
    parts.join("|")
}

fn canonical_value(value: &Value, cfg: &MaskingConfig) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Integer(i) => format!(
            "N:{}",
            canonical_numeric_text(&i.to_string()).unwrap_or_else(|| i.to_string())
        ),
        Value::Number(n) => format!(
            "N:{}",
            canonical_numeric_text(n).unwrap_or_else(|| n.clone())
        ),
        Value::Text(s) if looks_numeric(s) => format!(
            "N:{}",
            canonical_numeric_text(s).unwrap_or_else(|| s.clone())
        ),
        Value::Text(s) if cfg.trim_char_padding => format!("T:{}", s.trim_end()),
        Value::Date(s) | Value::Timestamp(s) => format!("D:{}", normalize_datetime(s)),
        other => other.display(),
    }
}

fn normalize_datetime(value: &str) -> String {
    value
        .trim()
        .replace('T', " ")
        .trim_end_matches('Z')
        .to_string()
}

fn text_equal(a: &str, b: &str, cfg: &MaskingConfig) -> bool {
    if cfg.trim_char_padding {
        a.trim_end() == b.trim_end()
    } else {
        a == b
    }
}

pub fn rows_equal(a: &RowMap, b: &RowMap, cfg: &MaskingConfig) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(k, va)| {
        lookup_ci(b, k)
            .map(|vb| values_equal(va, vb, cfg))
            .unwrap_or(false)
    })
}

pub fn table_rows_equal(a: &RowMap, b: &RowMap, cfg: &MaskingConfig) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(k, va)| {
        lookup_ci(b, k)
            .map(|vb| table_values_equal(va, vb, cfg))
            .unwrap_or(false)
    })
}

fn lookup_ci<'a>(row: &'a RowMap, key: &str) -> Option<&'a Value> {
    row.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_tolerance() {
        let cfg = MaskingConfig {
            float_tolerance: 0.001,
            ..MaskingConfig::default()
        };
        assert!(values_equal(
            &Value::Float(1.0004),
            &Value::Float(1.0005),
            &cfg
        ));
        assert!(!values_equal(&Value::Float(1.0), &Value::Float(1.1), &cfg));
    }

    #[test]
    fn default_masking_is_off() {
        let cfg = MaskingConfig::default();
        assert!(!cfg.mask_clocks && !cfg.mask_sequences && !cfg.mask_uuids);
        let uuid = Value::Uuid("550e8400-e29b-41d4-a716-446655440000".into());
        assert_eq!(mask_value(&uuid, &cfg, None), uuid);
        let stamp = Value::Timestamp("2026-12-26T14:00:00".into());
        assert_eq!(mask_value(&stamp, &cfg, Some("hire_date")), stamp);
        let id = Value::Integer(100);
        assert_eq!(mask_value(&id, &cfg, Some("manager_id")), id);
    }

    #[test]
    fn opt_in_masks_uuid_clock_and_sequence() {
        let cfg = MaskingConfig {
            mask_clocks: true,
            mask_sequences: true,
            mask_uuids: true,
            ..MaskingConfig::default()
        };
        let masked = mask_value(
            &Value::Uuid("550e8400-e29b-41d4-a716-446655440000".into()),
            &cfg,
            None,
        );
        assert_eq!(masked, Value::Text("<MASKED_UUID>".into()));
        let masked = mask_value(
            &Value::Timestamp("2026-12-26T14:00:00".into()),
            &cfg,
            Some("hire_date"),
        );
        assert_eq!(masked, Value::Text("<MASKED_CLOCK>".into()));
        let masked = mask_value(&Value::Integer(100), &cfg, Some("p_manager_id"));
        assert_eq!(masked, Value::Text("<MASKED_ID>".into()));
    }

    #[test]
    fn strict_return_typing_rejects_scale_and_type_mismatches() {
        let cfg = MaskingConfig::default();
        assert!(!values_equal(
            &Value::Number("10".into()),
            &Value::Number("10.00".into()),
            &cfg
        ));
        assert!(!values_equal(
            &Value::Number("10".into()),
            &Value::Text("10.00".into()),
            &cfg
        ));
        assert!(!values_equal(
            &Value::Date("2020-01-02".into()),
            &Value::Timestamp("2020-01-02 00:00:00".into()),
            &cfg
        ));
        assert!(!values_equal(
            &Value::Number("9007199254740993".into()),
            &Value::Number("9007199254740992".into()),
            &cfg
        ));
    }

    #[test]
    fn table_numeric_compare_is_exact_but_cross_engine() {
        let cfg = MaskingConfig::default();
        assert!(table_values_equal(
            &Value::Integer(10),
            &Value::Number("10.00".into()),
            &cfg
        ));
        assert!(!table_values_equal(
            &Value::Number("9007199254740993".into()),
            &Value::Number("9007199254740992".into()),
            &cfg
        ));
    }
}
