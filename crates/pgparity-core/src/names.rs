/// Canonical table identity used when pairing Oracle and PostgreSQL snapshots.
/// Schema prefixes are stripped so `HR.P0_SWAP` and `p0_swap` compare as the
/// same watched table.
pub fn normalize_table_name(name: &str) -> String {
    let trimmed = name.trim().trim_matches('"');
    let bare = trimmed
        .rsplit('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .trim_matches('"');
    bare.to_ascii_uppercase()
}

pub fn normalize_table_list(tables: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = tables
        .into_iter()
        .map(|t| normalize_table_name(&t))
        .filter(|t| !t.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_schema_and_uppercases() {
        assert_eq!(normalize_table_name("HR.P0_SWAP"), "P0_SWAP");
        assert_eq!(normalize_table_name("hr.p0_swap"), "P0_SWAP");
        assert_eq!(normalize_table_name("\"HR\".\"P0_SWAP\""), "P0_SWAP");
        assert_eq!(normalize_table_name("P0_SWAP"), "P0_SWAP");
    }
}
