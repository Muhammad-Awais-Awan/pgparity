use crate::types::{CallArgs, Value};

/// Delta-debug a failing argument map down to a minimal reproducer.
/// Each candidate is tested with `still_fails`.
pub fn shrink_inputs<F>(original: &CallArgs, mut still_fails: F) -> CallArgs
where
    F: FnMut(&CallArgs) -> bool,
{
    let mut current = original.clone();

    // 1. Drop trap tags (they are metadata).
    current.trap_tags.clear();

    // 2. Try simplifying each value.
    let keys: Vec<String> = current.values.keys().cloned().collect();
    for key in keys {
        let original_val = current.values.get(&key).cloned().unwrap_or(Value::Null);
        for candidate in simplifications(&original_val) {
            let mut trial = current.clone();
            trial.values.insert(key.clone(), candidate);
            if still_fails(&trial) {
                current = trial;
                break;
            }
        }
    }

    // 3. Try removing optional-looking arguments one at a time.
    let keys: Vec<String> = current.values.keys().cloned().collect();
    for key in keys {
        if current.values.len() <= 1 {
            break;
        }
        let mut trial = current.clone();
        trial.values.remove(&key);
        if still_fails(&trial) {
            current = trial;
        }
    }

    current.trap_tags = original.trap_tags.clone();
    current
}

fn simplifications(value: &Value) -> Vec<Value> {
    match value {
        Value::Text(s) => {
            let mut v = Vec::new();
            if !s.is_empty() {
                v.push(Value::Text(String::new()));
            }
            if s.len() > 1 {
                v.push(Value::Text(s.chars().take(1).collect()));
            }
            let trimmed = s.trim().to_string();
            if trimmed != *s {
                v.push(Value::Text(trimmed));
            }
            v.push(Value::Null);
            v
        }
        Value::Integer(i) => {
            let mut v = vec![Value::Integer(0), Value::Integer(1)];
            if *i != 0 {
                v.push(Value::Integer(i.signum()));
            }
            v
        }
        Value::Number(n) => {
            vec![
                Value::Number("0".into()),
                Value::Number("1".into()),
                Value::Number(n.clone()),
            ]
        }
        Value::Float(f) => vec![Value::Float(0.0), Value::Float(1.0), Value::Float(*f)],
        Value::Null => vec![],
        other => vec![other.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_email_trap_to_empty_string() {
        let mut original = CallArgs::new();
        original
            .values
            .insert("P_EMAIL".into(), Value::Text("User@Example.COM".into()));
        original
            .values
            .insert("P_UNUSED".into(), Value::Integer(42));
        original.trap_tags.push("mixed_case".into());

        let shrunk = shrink_inputs(&original, |args| {
            matches!(
                args.values.get("P_EMAIL"),
                Some(Value::Text(s)) if s.is_empty()
            ) || matches!(args.values.get("P_EMAIL"), Some(Value::Text(s)) if s.contains('@'))
        });
        // The mixed-case original still fails the predicate, and empty string
        // also fails it, so shrink prefers the simpler empty string.
        assert_eq!(
            shrunk.values.get("P_EMAIL"),
            Some(&Value::Text(String::new()))
        );
    }
}
