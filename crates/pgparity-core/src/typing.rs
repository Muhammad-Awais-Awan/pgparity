use crate::decimal::looks_numeric;
use crate::types::Value;

/// Coerce a textual database value using the declared SQL type so return/OUT
/// comparison can see type and scale, not just display text.
pub fn coerce_typed_text(text: Option<&str>, data_type: Option<&str>) -> Value {
    let Some(raw) = text else {
        return Value::Null;
    };
    let ty = data_type.unwrap_or("").to_ascii_lowercase();
    if ty.is_empty() {
        return Value::Text(raw.to_string());
    }
    if ty.contains("bool") {
        return match raw.to_ascii_lowercase().as_str() {
            "t" | "true" | "1" | "y" => Value::Bool(true),
            "f" | "false" | "0" | "n" => Value::Bool(false),
            _ => Value::Text(raw.to_string()),
        };
    }
    if ty.contains("uuid") {
        return Value::Uuid(raw.to_string());
    }
    if ty == "date" || ty.ends_with(".date") {
        return Value::Date(normalize_datetime(raw));
    }
    if ty.contains("timestamp") || ty.contains("timestamptz") {
        return Value::Timestamp(normalize_datetime(raw));
    }
    if ty.contains("bytea") || ty.contains("raw") || ty.contains("blob") {
        return Value::Bytes(raw.trim_start_matches("\\x").to_string());
    }
    if is_integer_type(&ty) {
        if let Ok(v) = raw.parse::<i64>() {
            return Value::Integer(v);
        }
        if looks_numeric(raw) {
            return Value::Number(raw.to_string());
        }
        return Value::Text(raw.to_string());
    }
    if is_numeric_type(&ty) {
        return Value::Number(raw.to_string());
    }
    if ty.contains("float") || ty.contains("double") || ty.contains("real") {
        if let Ok(v) = raw.parse::<f64>() {
            return Value::Float(v);
        }
        return Value::Text(raw.to_string());
    }
    if ty.contains("char")
        || ty.contains("text")
        || ty.contains("clob")
        || ty.contains("name")
        || ty.contains("varchar")
    {
        return Value::Text(raw.to_string());
    }
    Value::Text(raw.to_string())
}

pub fn is_numeric_type(ty: &str) -> bool {
    let t = ty.to_ascii_lowercase();
    t.contains("numeric")
        || t.contains("decimal")
        || t == "number"
        || t.contains("number")
        || t == "money"
}

pub fn is_integer_type(ty: &str) -> bool {
    let t = ty.to_ascii_lowercase();
    matches!(
        t.as_str(),
        "int2" | "int4" | "int8" | "smallint" | "integer" | "bigint" | "serial" | "bigserial"
    ) || t.contains("int")
}

fn normalize_datetime(value: &str) -> String {
    value.trim().replace('T', " ")
}

pub fn oracle_type_to_value(
    db_type_name: &str,
    text: Option<String>,
    bytes: Option<Vec<u8>>,
) -> Value {
    if let Some(b) = bytes {
        return Value::Bytes(hex::encode(b));
    }
    coerce_typed_text(text.as_deref(), Some(db_type_name))
}
