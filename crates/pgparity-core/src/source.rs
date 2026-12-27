//! Source analysis helpers shared by input generation, coverage, and the
//! safety scanner. Extraction is deliberately schema-agnostic: literals,
//! comparisons, calls, and table references come from the routine text.

use regex::Regex;
use std::sync::OnceLock;

fn string_lit_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"'((?:[^']|'')*)'").unwrap())
}

fn numeric_lit_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:^|[^A-Z0-9_])(-?\d+(?:\.\d+)?)(?:[^A-Z0-9_]|$)").unwrap())
}

fn call_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:CALL\s+|PERFORM\s+)?([A-Z][A-Z0-9_$#]*(?:\.[A-Z][A-Z0-9_$#]*){0,2})\s*\(",
        )
        .unwrap()
    })
}

fn comment_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)/\*.*?\*/").unwrap())
}

fn comment_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"--[^\n]*").unwrap())
}

const CALL_DENY: &[&str] = &[
    "IF",
    "ELSIF",
    "ELSEIF",
    "WHILE",
    "FOR",
    "LOOP",
    "CASE",
    "WHEN",
    "AND",
    "OR",
    "NOT",
    "IN",
    "EXISTS",
    "NVL",
    "NVL2",
    "COALESCE",
    "NULLIF",
    "DECODE",
    "ROUND",
    "TRUNC",
    "SUBSTR",
    "SUBSTRB",
    "INSTR",
    "LENGTH",
    "UPPER",
    "LOWER",
    "TRIM",
    "LTRIM",
    "RTRIM",
    "REPLACE",
    "TO_CHAR",
    "TO_DATE",
    "TO_NUMBER",
    "TO_TIMESTAMP",
    "CAST",
    "COUNT",
    "SUM",
    "MIN",
    "MAX",
    "AVG",
    "GREATEST",
    "LEAST",
    "ABS",
    "MOD",
    "SIGN",
    "SYSDATE",
    "SYSTIMESTAMP",
    "CURRENT_DATE",
    "CURRENT_TIMESTAMP",
    "NOW",
    "RAISE_APPLICATION_ERROR",
    "RAISE",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "VALUES",
    "RETURNING",
    "OPEN",
    "FETCH",
    "CLOSE",
    "EXECUTE",
    "BEGIN",
    "END",
    "RETURN",
    "DECLARE",
    "EXCEPTION",
    "THEN",
    "INTO",
    "FROM",
    "WHERE",
    "SET",
    "TABLE",
    "ROW",
    "ROWS",
    "LIMIT",
    "NEXTVAL",
    "CURRVAL",
    "CHR",
    "ASCII",
    "CONCAT",
    "LPAD",
    "RPAD",
    "USERENV",
    "SYS_CONTEXT",
    "SQLCODE",
    "SQLERRM",
    "FOUND",
    "STRICT",
    "PERFORM",
    "CALL",
    "FORMAT",
    "DATE_TRUNC",
    "DATE_PART",
    "EXTRACT",
    "OVERLAY",
    "POSITION",
    "CHAR_LENGTH",
    "CHARACTER_LENGTH",
    "OCTET_LENGTH",
    "PG_FILE_WRITE",
    "PG_READ_FILE",
    "PG_FILE_UNLINK",
    "LO_EXPORT",
    "LO_IMPORT",
    "DBLINK",
    "DBLINK_EXEC",
];

pub fn strip_comments(source: &str) -> String {
    let no_block = comment_block_re().replace_all(source, " ");
    comment_line_re().replace_all(&no_block, " ").into_owned()
}

pub fn extract_string_literals(source: &str) -> Vec<String> {
    let cleaned = strip_comments(source);
    let mut out = Vec::new();
    for cap in string_lit_re().captures_iter(&cleaned) {
        let value = cap[1].replace("''", "'");
        if !out.iter().any(|v| v == &value) {
            out.push(value);
        }
    }
    out
}

pub fn extract_numeric_literals(source: &str) -> Vec<String> {
    let cleaned = strip_comments(source);
    // Drop string literals so digits inside quotes are ignored.
    let without_strings = string_lit_re().replace_all(&cleaned, " ");
    let mut out = Vec::new();
    for cap in numeric_lit_re().captures_iter(&without_strings) {
        let value = cap[1].to_string();
        if !out.iter().any(|v| v == &value) {
            out.push(value);
        }
    }
    out
}

fn bare_call_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[;\n]|BEGIN|THEN|ELSE|LOOP)\s*([A-Z][A-Z0-9_$#]*(?:\.[A-Z][A-Z0-9_$#]*){0,2})\s*;")
            .unwrap()
    })
}

pub fn extract_calls(source: &str) -> Vec<String> {
    let cleaned = strip_comments(source);
    let mut out = Vec::new();
    for cap in call_re().captures_iter(&cleaned) {
        push_call(&mut out, &cap[1]);
    }
    // Oracle helpers are often invoked as `helper;` with no argument list.
    for cap in bare_call_re().captures_iter(&cleaned) {
        push_call(&mut out, &cap[1]);
    }
    out
}

fn push_call(out: &mut Vec<String>, raw: &str) {
    let bare = raw
        .rsplit('.')
        .next()
        .unwrap_or(raw)
        .trim_matches('"')
        .to_ascii_uppercase();
    if CALL_DENY.iter().any(|d| *d == bare)
        || bare == "NULL"
        || bare == "COMMIT"
        || bare == "ROLLBACK"
    {
        return;
    }
    if !out.iter().any(|v| v.eq_ignore_ascii_case(raw)) {
        out.push(raw.to_string());
    }
}

pub fn is_wrapped_source(source: &str) -> bool {
    let head: String = source
        .chars()
        .take(400)
        .collect::<String>()
        .to_ascii_uppercase();
    head.contains(" WRAPPED") || head.contains("\nWRAPPED") || head.starts_with("WRAPPED")
}

pub fn is_opaque_language(language: &str) -> bool {
    let lang = language.trim().to_ascii_lowercase();
    matches!(
        lang.as_str(),
        "c" | "internal"
            | "plpythonu"
            | "plpython2u"
            | "plpython3u"
            | "plperlu"
            | "pltclu"
            | "plsh"
            | "java"
            | "javavm"
    ) || lang.ends_with('u') && lang.starts_with("pl")
}

pub fn has_dynamic_sql(source: &str, dialect_family: &str) -> Vec<String> {
    let cleaned = strip_comments(source).to_ascii_uppercase();
    let mut hits = Vec::new();
    if dialect_family == "oracle" {
        if cleaned.contains("EXECUTE IMMEDIATE") {
            hits.push("EXECUTE IMMEDIATE".into());
        }
        if cleaned.contains("DBMS_SQL") {
            hits.push("DBMS_SQL".into());
        }
        if Regex::new(r"(?i)OPEN\s+\w+\s+FOR\s+[^;]*\|\|")
            .unwrap()
            .is_match(source)
            || Regex::new(r"(?i)OPEN\s+\w+\s+FOR\s+EXECUTE")
                .unwrap()
                .is_match(source)
        {
            hits.push("dynamic OPEN FOR".into());
        }
    } else if Regex::new(r"(?i)\bEXECUTE\b").unwrap().is_match(&cleaned)
        && !cleaned.contains("EXECUTE FUNCTION")
        && !cleaned.contains("EXECUTE PROCEDURE")
    {
        hits.push("EXECUTE".into());
    }
    hits
}

pub fn looks_like_missing_source(source: &str) -> bool {
    source.trim().is_empty()
}

/// Source with comments and string literals removed for the safety scanner.
///
/// PL/pgSQL bodies introduced by `AS`/`IS` and written as dollar quotes or
/// ordinary strings are scanned as code. Nested dollar quotes and ordinary
/// literals inside those bodies are still removed, so a keyword that appears
/// only in a comment or literal cannot trip a rule. An unterminated comment or
/// literal is left in place and scanned, which fails closed.
pub fn code_for_safety_scan(source: &str) -> String {
    rewrite_for_scan(source, true)
}

fn rewrite_for_scan(source: &str, allow_routine_bodies: bool) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut prev_word = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            let mut j = i + 2;
            let mut closed = false;
            while j + 1 < chars.len() {
                if chars[j] == '*' && chars[j + 1] == '/' {
                    j += 2;
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                out.extend(chars[i..].iter());
                break;
            }
            i = j;
            out.push(' ');
            continue;
        }
        if let Some((literal, next, body)) =
            read_literal(&chars, i, allow_routine_bodies, &prev_word)
        {
            if body {
                out.push(' ');
                out.push_str(&rewrite_for_scan(&literal, false));
                out.push(' ');
            } else {
                out.push(' ');
            }
            i = next;
            prev_word.clear();
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '$'
                    || chars[i] == '#')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            prev_word = word.to_ascii_uppercase();
            out.push_str(&word);
            continue;
        }
        if !c.is_whitespace() {
            prev_word.clear();
        }
        out.push(c);
        i += 1;
    }
    out
}

fn read_literal(
    chars: &[char],
    i: usize,
    allow_routine_bodies: bool,
    prev_word: &str,
) -> Option<(String, usize, bool)> {
    let body = allow_routine_bodies && (prev_word == "AS" || prev_word == "IS");
    if let Some((tag, after_open)) = dollar_open(chars, i) {
        let end = dollar_close(chars, after_open, &tag)?;
        let literal: String = chars[after_open..end].iter().collect();
        let close_len = tag.chars().count() + 2;
        return Some((literal, end + close_len, body));
    }
    if let Some((content_start, content_end, next, _)) = q_quote(chars, i) {
        let literal: String = chars[content_start..content_end].iter().collect();
        return Some((literal, next, false));
    }
    let (quote_at, escape) = plain_string_open(chars, i)?;
    let end = plain_string_close(chars, quote_at + 1, escape)?;
    let literal: String = chars[quote_at + 1..end].iter().collect();
    Some((literal, end + 1, body))
}

fn plain_string_open(chars: &[char], i: usize) -> Option<(usize, bool)> {
    if chars[i] == '\'' {
        return Some((i, false));
    }
    if i > 0 && is_ident_char(chars[i - 1]) {
        return None;
    }
    let c = chars[i];
    if matches!(c, 'n' | 'N' | 'e' | 'E' | 'u' | 'U') && i + 1 < chars.len() && chars[i + 1] == '\''
    {
        return Some((i + 1, matches!(c, 'e' | 'E')));
    }
    None
}

fn plain_string_close(chars: &[char], mut i: usize, escape: bool) -> Option<usize> {
    while i < chars.len() {
        if escape && chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '\'' {
            if i + 1 < chars.len() && chars[i + 1] == '\'' {
                i += 2;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Oracle alternative quoting: `q'[...]'`, `nq'{...}'`, `q'!...!'`.
fn q_quote(chars: &[char], i: usize) -> Option<(usize, usize, usize, char)> {
    if i > 0 && is_ident_char(chars[i - 1]) {
        return None;
    }
    let q_at = if matches!(chars[i], 'q' | 'Q') {
        i
    } else if matches!(chars[i], 'n' | 'N')
        && i + 1 < chars.len()
        && matches!(chars[i + 1], 'q' | 'Q')
    {
        i + 1
    } else {
        return None;
    };
    if q_at + 2 >= chars.len() || chars[q_at + 1] != '\'' {
        return None;
    }
    let open = chars[q_at + 2];
    let close = match open {
        '[' => ']',
        '{' => '}',
        '(' => ')',
        '<' => '>',
        other => other,
    };
    let content_start = q_at + 3;
    let mut j = content_start;
    while j + 1 < chars.len() {
        if chars[j] == close && chars[j + 1] == '\'' {
            return Some((content_start, j, j + 2, close));
        }
        j += 1;
    }
    None
}

fn dollar_open(chars: &[char], i: usize) -> Option<(String, usize)> {
    if chars[i] != '$' {
        return None;
    }
    let mut j = i + 1;
    if j < chars.len() && chars[j] == '$' {
        // Oracle inquiry directives are `$$name`, not dollar quotes.
        if j + 1 < chars.len() && (chars[j + 1].is_ascii_alphabetic() || chars[j + 1] == '_') {
            return None;
        }
        return Some((String::new(), j + 1));
    }
    if j < chars.len() && (chars[j].is_ascii_alphabetic() || chars[j] == '_') {
        j += 1;
        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        if j < chars.len() && chars[j] == '$' {
            let tag: String = chars[i + 1..j].iter().collect();
            return Some((tag, j + 1));
        }
    }
    None
}

fn dollar_close(chars: &[char], mut i: usize, tag: &str) -> Option<usize> {
    let needle: Vec<char> = format!("${tag}$").chars().collect();
    while i + needle.len() <= chars.len() {
        if chars[i..i + needle.len()] == needle[..] {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '#'
}

/// Identifiers that remain after comments and literals are removed.
pub fn code_identifiers(source: &str) -> Vec<String> {
    let code = code_for_safety_scan(source);
    let mut out = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            out.push(
                chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase(),
            );
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_marketplace_and_account_literals() {
        let src = "IF p_channel = 'MARKETPLACE' THEN RETURN 15; END IF; \
                   IF p_account_code = 'ACME-2044' AND p_amount = 1250.75 THEN RETURN 12.50; END IF;";
        let strings = extract_string_literals(src);
        assert!(strings.iter().any(|s| s == "MARKETPLACE"));
        assert!(strings.iter().any(|s| s == "ACME-2044"));
        let nums = extract_numeric_literals(src);
        assert!(nums.iter().any(|n| n == "1250.75"));
        assert!(nums.iter().any(|n| n == "12.50"));
    }

    #[test]
    fn extracts_helper_calls_and_skips_builtins() {
        let src = "BEGIN p0_commit_helper; CALL hr.p0_auto_helper(); v := NVL(p_note, 'X'); END;";
        let calls = extract_calls(src);
        assert!(calls
            .iter()
            .any(|c| c.eq_ignore_ascii_case("p0_commit_helper")));
        assert!(calls
            .iter()
            .any(|c| c.eq_ignore_ascii_case("p0_auto_helper")
                || c.eq_ignore_ascii_case("hr.p0_auto_helper")));
        assert!(!calls.iter().any(|c| c.eq_ignore_ascii_case("NVL")));
    }

    #[test]
    fn detects_wrapped_and_dynamic_sql() {
        assert!(is_wrapped_source("FUNCTION foo WRAPPED\nabc"));
        assert!(has_dynamic_sql("EXECUTE IMMEDIATE 'COMMIT';", "oracle")
            .iter()
            .any(|h| h == "EXECUTE IMMEDIATE"));
        assert!(has_dynamic_sql("EXECUTE 'COMMIT';", "postgres")
            .iter()
            .any(|h| h == "EXECUTE"));
        assert!(is_opaque_language("plpythonu"));
        assert!(is_opaque_language("c"));
    }
}
