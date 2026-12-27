//! Scope an Oracle package body to one member before the safety scan.
//!
//! Discovery loads the whole package. Scanning that text would attribute an
//! unsafe call in one member to every other member. This module extracts the
//! requested member, the package initialisation block, and helper routines the
//! member can reach. If the body is wrapped or cannot be parsed cleanly, the
//! caller must fail closed.

use crate::source::{code_for_safety_scan, code_identifiers, is_wrapped_source};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

pub fn contains_package_body(source: &str) -> bool {
    let tokens = tokenize(source);
    tokens
        .windows(2)
        .any(|pair| pair[0].text == "PACKAGE" && pair[1].text == "BODY")
}

/// Return the member body, reachable helpers, and package initialisation.
///
/// `Ok(None)` means the source is not a package body and should be scanned as
/// written. `Err` means the package could not be scoped and execution must be
/// refused.
pub fn scope_package_member(source: &str, member: &str) -> Result<Option<String>, String> {
    if is_wrapped_source(source) {
        return Err("unanalysable: WRAPPED routine source".into());
    }
    if !contains_package_body(source) {
        return Ok(None);
    }
    let tokens = tokenize(source);
    let parsed = parse_package_body(&tokens).map_err(|e| format!("unanalysable: {e}"))?;
    let member_key = member.to_ascii_uppercase();
    if !parsed.routines.iter().any(|r| r.name == member_key) {
        return Err(format!(
            "unanalysable: package member `{member}` could not be scoped"
        ));
    }

    let mut included = vec![member_key.clone()];
    let mut changed = true;
    while changed {
        changed = false;
        let mut text = String::new();
        for routine in &parsed.routines {
            if included.iter().any(|name| name == &routine.name) {
                text.push_str(&source[routine.start..routine.end]);
                text.push('\n');
            }
        }
        if let Some((start, end)) = parsed.init {
            text.push_str(&source[start..end]);
        }
        for ident in code_identifiers(&text) {
            if parsed.routines.iter().any(|r| r.name == ident)
                && !included.iter().any(|name| name == &ident)
            {
                included.push(ident);
                changed = true;
            }
        }
    }

    let mut scoped = String::new();
    for routine in &parsed.routines {
        if included.iter().any(|name| name == &routine.name) {
            scoped.push_str(&source[routine.start..routine.end]);
            scoped.push('\n');
        }
    }
    if let Some((start, end)) = parsed.init {
        scoped.push_str(&source[start..end]);
        scoped.push('\n');
    }
    if scoped.trim().is_empty() {
        return Err(format!(
            "unanalysable: package member `{member}` could not be scoped"
        ));
    }
    // Keep the scoped text, but refuse a result that still contains a second
    // package body. That would mean the parser lost track of the boundary.
    if contains_package_body(&scoped) {
        return Err("unanalysable: package body could not be scoped cleanly".into());
    }
    let _ = code_for_safety_scan(&scoped);
    Ok(Some(scoped))
}

struct ParsedPackage {
    routines: Vec<RoutineSpan>,
    init: Option<(usize, usize)>,
}

struct RoutineSpan {
    name: String,
    start: usize,
    end: usize,
}

fn parse_package_body(tokens: &[Token]) -> Result<ParsedPackage, String> {
    let body_at = tokens
        .windows(2)
        .position(|pair| pair[0].text == "PACKAGE" && pair[1].text == "BODY")
        .ok_or_else(|| "package body keyword missing".to_string())?;
    let mut i = body_at + 2;
    // PACKAGE BODY [schema.]name, including installer leftovers such as
    // `&&compile_schema..pkg`.
    while i < tokens.len()
        && tokens[i].text != "IS"
        && tokens[i].text != "AS"
        && !is_name(&tokens[i].text)
    {
        i += 1;
    }
    if i >= tokens.len() || !is_name(&tokens[i].text) {
        return Err("package body name missing".into());
    }
    i += 1;
    if i + 1 < tokens.len() && tokens[i].text == "." && is_name(&tokens[i + 1].text) {
        i += 2;
    }
    while i < tokens.len() && tokens[i].text != "IS" && tokens[i].text != "AS" {
        // AUTHID and similar clauses can appear before IS/AS.
        i += 1;
        if i > body_at + 12 {
            return Err("package body IS/AS missing".into());
        }
    }
    if i >= tokens.len() {
        return Err("package body IS/AS missing".into());
    }
    i += 1;

    let mut routines = Vec::new();
    let mut init = None;
    while i < tokens.len() {
        let text = tokens[i].text.as_str();
        if text == "PROCEDURE" || text == "FUNCTION" {
            let (span, next) = parse_routine(tokens, i)?;
            if let Some(span) = span {
                routines.push(span);
            }
            i = next;
            continue;
        }
        if text == "BEGIN" {
            let start = tokens[i].start;
            let end_idx = skip_block(tokens, i)?;
            let end = tokens[end_idx].end;
            init = Some((start, end));
            break;
        }
        if text == "END" {
            break;
        }
        i += 1;
    }
    if routines.is_empty() && init.is_none() {
        return Err("package body contained no routines".into());
    }
    Ok(ParsedPackage { routines, init })
}

fn parse_routine(
    tokens: &[Token],
    start_idx: usize,
) -> Result<(Option<RoutineSpan>, usize), String> {
    let mut i = start_idx + 1;
    if i >= tokens.len() || !is_name(&tokens[i].text) {
        return Err("routine name missing in package body".into());
    }
    let name = tokens[i].text.clone();
    i += 1;
    let mut paren = 0i32;
    let mut saw_body = false;
    while i < tokens.len() {
        let text = tokens[i].text.as_str();
        if text == "(" {
            paren += 1;
        } else if text == ")" {
            paren -= 1;
        } else if paren == 0 && text == ";" {
            // Forward declaration. The later definition carries the body.
            return Ok((None, i + 1));
        } else if paren == 0 && (text == "IS" || text == "AS") {
            saw_body = true;
            i += 1;
            break;
        }
        i += 1;
    }
    if !saw_body {
        return Err(format!("routine `{name}` has no body"));
    }
    let end_idx = skip_routine_body(tokens, i)?;
    let end = tokens[end_idx].end;
    // Include a trailing semicolon when present.
    let mut next = end_idx + 1;
    let mut end_pos = end;
    // `END;` may be followed by the next declaration. Only a label plus `;`
    // belongs to this routine; otherwise `FUNCTION` would be swallowed.
    if next + 1 < tokens.len()
        && is_name(&tokens[next].text)
        && tokens[next + 1].text == ";"
        && !matches!(
            tokens[next].text.as_str(),
            "PROCEDURE" | "FUNCTION" | "BEGIN" | "END" | "PACKAGE"
        )
    {
        end_pos = tokens[next].end;
        next += 1;
    }
    if next < tokens.len() && tokens[next].text == ";" {
        end_pos = tokens[next].end;
        next += 1;
    }
    Ok((
        Some(RoutineSpan {
            name,
            start: tokens[start_idx].start,
            end: end_pos,
        }),
        next,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Begin,
    If,
    Loop,
    Case,
}

fn skip_routine_body(tokens: &[Token], mut i: usize) -> Result<usize, String> {
    // Declarations may contain nested routines before the routine BEGIN.
    let mut case_depth = 0i32;
    while i < tokens.len() && tokens[i].text != "BEGIN" {
        if tokens[i].text == "PROCEDURE" || tokens[i].text == "FUNCTION" {
            let (_, next) = parse_routine(tokens, i)?;
            i = next;
            continue;
        }
        if tokens[i].text == "CASE" {
            case_depth += 1;
        } else if tokens[i].text == "END" {
            if case_depth == 0 {
                return Err("routine END appeared before BEGIN".into());
            }
            case_depth -= 1;
            if tokens.get(i + 1).map(|t| t.text.as_str()) == Some("CASE") {
                i += 1;
            }
        }
        i += 1;
    }
    if i >= tokens.len() {
        return Err("routine body is missing BEGIN".into());
    }
    skip_block(tokens, i)
}

fn skip_block(tokens: &[Token], begin_idx: usize) -> Result<usize, String> {
    let mut stack = Vec::new();
    let mut i = begin_idx;
    while i < tokens.len() {
        match tokens[i].text.as_str() {
            "BEGIN" => stack.push(Frame::Begin),
            "IF" => stack.push(Frame::If),
            "LOOP" => stack.push(Frame::Loop),
            "CASE" => stack.push(Frame::Case),
            "END" => {
                let closer = tokens.get(i + 1).map(|t| t.text.as_str());
                match closer {
                    // `case ... end loop` ends a CASE expression and then starts
                    // the loop. Only treat END LOOP/IF/CASE as a compound closer
                    // when that frame is the one currently open.
                    Some("IF") if stack.last() == Some(&Frame::If) => {
                        pop_frame(&mut stack, Frame::If)?;
                        i += 1;
                    }
                    Some("LOOP") if stack.last() == Some(&Frame::Loop) => {
                        pop_frame(&mut stack, Frame::Loop)?;
                        i += 1;
                    }
                    Some("CASE") if stack.last() == Some(&Frame::Case) => {
                        pop_frame(&mut stack, Frame::Case)?;
                        i += 1;
                    }
                    _ => {
                        // A bare END closes a CASE expression when one is open,
                        // otherwise it closes the current BEGIN block.
                        if stack.last() == Some(&Frame::Case) {
                            stack.pop();
                        } else {
                            pop_frame(&mut stack, Frame::Begin)?;
                            if stack.is_empty() {
                                return Ok(i);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err("block is missing END".into())
}

fn pop_frame(stack: &mut Vec<Frame>, expected: Frame) -> Result<(), String> {
    match stack.pop() {
        Some(frame) if frame == expected => Ok(()),
        _ => Err("package body block structure is ambiguous".into()),
    }
}

fn is_name(text: &str) -> bool {
    text.chars()
        .next()
        .map(|c| c.is_ascii_alphabetic() || c == '_')
        .unwrap_or(false)
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '#')
}

pub fn tokenize(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let mut byte_at = Vec::with_capacity(chars.len() + 1);
    let mut byte = 0usize;
    for c in &chars {
        byte_at.push(byte);
        byte += c.len_utf8();
    }
    byte_at.push(byte);

    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        if let Some(next) = skip_literal(&chars, i) {
            i = next;
            continue;
        }
        if c == '$'
            && i + 1 < chars.len()
            && (chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '_')
        {
            // Conditional compilation: $IF, $THEN, $ELSE, $END, $ERROR.
            let start = i;
            i += 2;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            tokens.push(Token {
                text: chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase(),
                start: byte_at[start],
                end: byte_at[i],
            });
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            tokens.push(Token {
                text: chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase(),
                start: byte_at[start],
                end: byte_at[i],
            });
            continue;
        }
        tokens.push(Token {
            text: c.to_string(),
            start: byte_at[i],
            end: byte_at[i + 1],
        });
        i += 1;
    }
    tokens
}

fn skip_literal(chars: &[char], i: usize) -> Option<usize> {
    if chars[i] == '$' {
        // `$$name` is an Oracle inquiry directive, not a PostgreSQL dollar quote.
        if i + 2 < chars.len()
            && chars[i + 1] == '$'
            && (chars[i + 2].is_ascii_alphabetic() || chars[i + 2] == '_')
        {
            return None;
        }
        let mut j = i + 1;
        let tag_start = j;
        if j < chars.len() && chars[j] != '$' {
            if !(chars[j].is_ascii_alphabetic() || chars[j] == '_') {
                return None;
            }
            j += 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
        }
        if j >= chars.len() || chars[j] != '$' {
            return None;
        }
        let tag: String = chars[tag_start..j].iter().collect();
        let open_end = j + 1;
        let needle: Vec<char> = format!("${tag}$").chars().collect();
        let mut k = open_end;
        while k + needle.len() <= chars.len() {
            if chars[k..k + needle.len()] == needle[..] {
                return Some(k + needle.len());
            }
            k += 1;
        }
        return Some(chars.len());
    }
    if i > 0 && is_ident_char(chars[i - 1]) {
        // fall through only for a raw quote
    } else if matches!(chars[i], 'q' | 'Q' | 'n' | 'N') {
        let q_at = if matches!(chars[i], 'q' | 'Q') {
            Some(i)
        } else if i + 1 < chars.len() && matches!(chars[i + 1], 'q' | 'Q') {
            Some(i + 1)
        } else {
            None
        };
        if let Some(q_at) = q_at {
            if q_at + 2 < chars.len() && chars[q_at + 1] == '\'' {
                let open = chars[q_at + 2];
                let close = match open {
                    '[' => ']',
                    '{' => '}',
                    '(' => ')',
                    '<' => '>',
                    other => other,
                };
                let mut j = q_at + 3;
                while j + 1 < chars.len() {
                    if chars[j] == close && chars[j + 1] == '\'' {
                        return Some(j + 2);
                    }
                    j += 1;
                }
                return Some(chars.len());
            }
        }
    }
    let mut quote = None;
    let mut escape = false;
    if chars[i] == '\'' {
        quote = Some(i);
    } else if (i == 0 || !is_ident_char(chars[i - 1]))
        && matches!(chars[i], 'n' | 'N' | 'e' | 'E')
        && i + 1 < chars.len()
        && chars[i + 1] == '\''
    {
        quote = Some(i + 1);
        escape = matches!(chars[i], 'e' | 'E');
    }
    let quote = quote?;
    let mut j = quote + 1;
    while j < chars.len() {
        if escape && chars[j] == '\\' {
            j += 2;
            continue;
        }
        if chars[j] == '\'' {
            if j + 1 < chars.len() && chars[j + 1] == '\'' {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(chars.len())
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '#'
}

#[cfg(test)]
mod tests {
    use super::*;

    const PKG: &str = r#"
CREATE OR REPLACE PACKAGE BODY demo_pkg AS
  PROCEDURE unsafe_helper IS
  BEGIN
    COMMIT;
  END unsafe_helper;

  PROCEDURE calls_helper IS
  BEGIN
    unsafe_helper;
  END calls_helper;

  FUNCTION pure_add(a NUMBER, b NUMBER) RETURN NUMBER IS
  BEGIN
    -- @param a
    RETURN a + b;
  END pure_add;

  FUNCTION touches_remote RETURN NUMBER IS
  BEGIN
    RETURN remote_seq.NEXTVAL@remote_db;
  END touches_remote;
BEGIN
  NULL;
END demo_pkg;
"#;

    #[test]
    fn pure_member_does_not_inherit_unrelated_commit() {
        let scoped = scope_package_member(PKG, "pure_add")
            .unwrap()
            .expect("package body");
        assert!(!scoped.to_ascii_uppercase().contains("COMMIT"), "{scoped}");
        assert!(scoped.to_ascii_uppercase().contains("PURE_ADD"), "{scoped}");
    }

    #[test]
    fn caller_inherits_unsafe_helper() {
        let scoped = scope_package_member(PKG, "calls_helper")
            .unwrap()
            .expect("package body");
        assert!(scoped.to_ascii_uppercase().contains("COMMIT"), "{scoped}");
        assert!(
            scoped.to_ascii_uppercase().contains("UNSAFE_HELPER"),
            "{scoped}"
        );
    }

    #[test]
    fn wrapped_package_fails_closed() {
        let err = scope_package_member("PACKAGE BODY hidden WRAPPED\nabc", "x").unwrap_err();
        assert!(err.contains("WRAPPED"), "{err}");
    }

    #[test]
    fn missing_member_fails_closed() {
        let err = scope_package_member(PKG, "no_such_member").unwrap_err();
        assert!(err.contains("could not be scoped"), "{err}");
    }

    #[test]
    fn vendored_package_bodies_scope_their_members() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../bench/external-100/upstream");
        if !root.exists() {
            return;
        }
        let mut failures = Vec::new();
        let mut scoped = 0usize;
        for entry in walk_pkb(&root) {
            let source = std::fs::read_to_string(&entry).unwrap();
            if !contains_package_body(&source) {
                continue;
            }
            let tokens = tokenize(&source);
            let names: Vec<String> = tokens
                .windows(2)
                .filter(|pair| pair[0].text == "PROCEDURE" || pair[0].text == "FUNCTION")
                .map(|pair| pair[1].text.clone())
                .collect();
            for name in names {
                match scope_package_member(&source, &name) {
                    Ok(Some(_)) => scoped += 1,
                    Ok(None) => {
                        failures.push(format!("{} {name}: not a package body", entry.display()))
                    }
                    Err(err) if err.contains("could not be scoped") => {
                        // Nested local routines are not package members.
                    }
                    Err(err) => failures.push(format!("{} {name}: {err}", entry.display())),
                }
            }
        }
        assert!(scoped > 100, "scoped only {scoped} members");
        assert!(
            failures.is_empty(),
            "failed to scope {} members:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    fn walk_pkb(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("pkb") {
                    out.push(path);
                }
            }
        }
        out
    }

    #[test]
    fn bare_end_does_not_swallow_the_next_function() {
        let src = r#"
package body oos_util_crypto as
  function bitor( x number, y number )
  return number
  is
  begin
    return x + y - bitand( x, y );
  end;
  function bitxor( x number, y number )
  return number
  is
  begin
    return x + y;
  end;
end;
"#;
        let scoped = scope_package_member(src, "bitor").expect("scoped").unwrap();
        assert!(scoped.to_ascii_lowercase().contains("bitor"), "{scoped}");
        assert!(!scoped.to_ascii_lowercase().contains("bitxor"), "{scoped}");
    }

    #[test]
    fn case_expression_does_not_end_the_member_early() {
        let src = r#"
PACKAGE BODY demo_pkg AS
  FUNCTION pick(p NUMBER) RETURN NUMBER IS
  BEGIN
    RETURN CASE WHEN p > 0 THEN 1 ELSE 0 END;
  END pick;
  PROCEDURE later IS
  BEGIN
    COMMIT;
  END later;
END demo_pkg;
"#;
        let scoped = scope_package_member(src, "pick").unwrap().unwrap();
        assert!(scoped.to_ascii_uppercase().contains("PICK"), "{scoped}");
        assert!(!scoped.to_ascii_uppercase().contains("COMMIT"), "{scoped}");
    }
}
