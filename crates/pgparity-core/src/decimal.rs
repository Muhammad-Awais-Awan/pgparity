//! Exact decimal comparison. Oracle NUMBER and PostgreSQL NUMERIC never pass
//! through `f64`, so integers above 2^53 stay distinct.

#[derive(Clone, Debug, PartialEq, Eq)]
struct Decimal {
    negative: bool,
    digits: String,
    scale: usize,
}

pub fn looks_numeric(text: &str) -> bool {
    parse_decimal(text).is_some()
}

pub fn canonical_numeric_text(text: &str) -> Option<String> {
    parse_decimal(text).map(|d| d.canonical_value())
}

/// Same numeric value, ignoring trailing fractional zeros (`10` == `10.00`).
pub fn decimals_equal_value(a: &str, b: &str) -> bool {
    match (parse_decimal(a), parse_decimal(b)) {
        (Some(left), Some(right)) => left.canonical_value() == right.canonical_value(),
        _ => a == b,
    }
}

/// Same numeric representation, including scale (`10` != `10.00`).
pub fn decimals_equal_repr(a: &str, b: &str) -> bool {
    match (parse_decimal(a), parse_decimal(b)) {
        (Some(left), Some(right)) => left.canonical_repr() == right.canonical_repr(),
        _ => a == b,
    }
}

fn parse_decimal(text: &str) -> Option<Decimal> {
    let raw = text.trim();
    if raw.is_empty() {
        return None;
    }
    let (negative, rest) = if let Some(stripped) = raw.strip_prefix('-') {
        (true, stripped)
    } else if let Some(stripped) = raw.strip_prefix('+') {
        (false, stripped)
    } else {
        (false, raw)
    };
    if rest.is_empty() {
        return None;
    }

    let (mantissa, exp) = split_exponent(rest)?;
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((i, f)) => (i, f),
        None => (mantissa, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }

    let mut digits = format!("{int_part}{frac_part}");
    if digits.is_empty() {
        return None;
    }
    let mut scale = frac_part.len() as i32 - exp;
    if scale < 0 {
        digits.push_str(&"0".repeat((-scale) as usize));
        scale = 0;
    }
    let digits = digits.trim_start_matches('0');
    let digits = if digits.is_empty() {
        "0".to_string()
    } else {
        digits.to_string()
    };
    let negative = negative && digits != "0";
    Some(Decimal {
        negative,
        digits,
        scale: scale as usize,
    })
}

fn split_exponent(text: &str) -> Option<(&str, i32)> {
    if let Some(idx) = text.find(['e', 'E']) {
        let (mantissa, exp) = text.split_at(idx);
        let exp = exp[1..].parse::<i32>().ok()?;
        if mantissa.is_empty() {
            return None;
        }
        Some((mantissa, exp))
    } else {
        Some((text, 0))
    }
}

impl Decimal {
    fn canonical_value(&self) -> String {
        let mut digits = self.digits.clone();
        let mut scale = self.scale;
        while scale > 0 && digits.ends_with('0') {
            digits.pop();
            scale -= 1;
        }
        if digits.is_empty() {
            digits.push('0');
            scale = 0;
        }
        self.render(&digits, scale)
    }

    fn canonical_repr(&self) -> String {
        let mut digits = self.digits.clone();
        while digits.len() <= self.scale {
            digits.insert(0, '0');
        }
        self.render(&digits, self.scale)
    }

    fn render(&self, digits: &str, scale: usize) -> String {
        let sign = if self.negative { "-" } else { "" };
        if scale == 0 {
            return format!("{sign}{digits}");
        }
        let pad = if digits.len() <= scale {
            format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
        } else {
            digits.to_string()
        };
        let split = pad.len() - scale;
        format!("{sign}{}.{}", &pad[..split], &pad[split..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_integers_beyond_f64_mantissa() {
        assert!(!decimals_equal_value(
            "9007199254740993",
            "9007199254740992"
        ));
        assert!(decimals_equal_value(
            "9007199254740993",
            "9007199254740993.0"
        ));
    }

    #[test]
    fn representation_keeps_scale() {
        assert!(decimals_equal_value("10", "10.00"));
        assert!(!decimals_equal_repr("10", "10.00"));
        assert!(decimals_equal_repr("10.00", "10.00"));
    }
}
