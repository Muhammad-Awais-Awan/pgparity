use crate::driver::{referenced_tables, CallableSource, Engine};
use crate::source::{
    extract_calls, has_dynamic_sql, is_opaque_language, is_wrapped_source,
    looks_like_missing_source,
};
use crate::types::{Routine, UnsafeFinding};
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

struct Rule {
    name: &'static str,
    pattern: &'static str,
}

const RULES: &[Rule] = &[
    Rule {
        name: "COMMIT",
        pattern: r"(?i)\bCOMMIT\b",
    },
    Rule {
        name: "ROLLBACK",
        pattern: r"(?i)\bROLLBACK\b",
    },
    Rule {
        name: "PRAGMA AUTONOMOUS_TRANSACTION",
        pattern: r"(?i)PRAGMA\s+AUTONOMOUS_TRANSACTION",
    },
    Rule {
        name: "UTL_FILE",
        pattern: r"(?i)\bUTL_FILE\b",
    },
    Rule {
        name: "UTL_HTTP",
        pattern: r"(?i)\bUTL_HTTP\b",
    },
    Rule {
        name: "UTL_SMTP",
        pattern: r"(?i)\bUTL_SMTP\b",
    },
    Rule {
        name: "UTL_TCP",
        pattern: r"(?i)\bUTL_TCP\b",
    },
    Rule {
        name: "DBMS_SCHEDULER",
        pattern: r"(?i)\bDBMS_SCHEDULER\b",
    },
    Rule {
        name: "DBMS_JOB",
        pattern: r"(?i)\bDBMS_JOB\b",
    },
    Rule {
        name: "DBMS_PIPE",
        pattern: r"(?i)\bDBMS_PIPE\b",
    },
    Rule {
        name: "DBMS_ALERT",
        pattern: r"(?i)\bDBMS_ALERT\b",
    },
    Rule {
        name: "DBMS_AQ",
        pattern: r"(?i)\bDBMS_AQ\b",
    },
    Rule {
        name: "DBLINK",
        pattern: r"(?i)@[A-Z0-9_]+",
    },
    Rule {
        name: "pg_file_write",
        pattern: r"(?i)\bpg_file_write\b",
    },
    Rule {
        name: "pg_read_file",
        pattern: r"(?i)\bpg_read_file\b",
    },
    Rule {
        name: "pg_file_unlink",
        pattern: r"(?i)\bpg_file_unlink\b",
    },
    Rule {
        name: "COPY PROGRAM",
        pattern: r"(?i)\bCOPY\b[\s\S]{0,80}\bPROGRAM\b",
    },
    Rule {
        name: "dblink",
        pattern: r"(?i)\bdblink(_exec|_connect)?\b",
    },
    Rule {
        name: "lo_export",
        pattern: r"(?i)\blo_export\b",
    },
    Rule {
        name: "lo_import",
        pattern: r"(?i)\blo_import\b",
    },
];

fn compiled() -> &'static Vec<(&'static str, Regex)> {
    static CELL: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    CELL.get_or_init(|| {
        RULES
            .iter()
            .map(|r| (r.name, Regex::new(r.pattern).expect("unsafe rule regex")))
            .collect()
    })
}

pub fn scan_source(source: &str) -> Vec<String> {
    let code = crate::source::code_for_safety_scan(source);
    let mut hits = Vec::new();
    for (name, re) in compiled() {
        if re.is_match(&code) {
            hits.push((*name).to_string());
        }
    }
    hits
}

fn scoped_source(routine: &Routine) -> Result<String, String> {
    if routine.package.is_some() && routine.dialect.family() == "oracle" {
        match crate::package_scope::scope_package_member(&routine.source, &routine.name) {
            Ok(Some(scoped)) => Ok(scoped),
            Ok(None) => Ok(routine.source.clone()),
            Err(reason) => Err(reason),
        }
    } else {
        Ok(routine.source.clone())
    }
}

pub fn scan_routine(routine: &Routine) -> Option<UnsafeFinding> {
    let mut reasons = fail_closed_source_reasons(routine);
    match scoped_source(routine) {
        Ok(source) => reasons.extend(scan_source(&source)),
        Err(reason) => reasons.push(reason),
    }
    reasons.sort();
    reasons.dedup();
    if reasons.is_empty() {
        None
    } else {
        Some(UnsafeFinding {
            routine: routine.qualified_name(),
            reasons,
        })
    }
}

fn fail_closed_source_reasons(routine: &Routine) -> Vec<String> {
    let mut reasons = Vec::new();
    if looks_like_missing_source(&routine.source) {
        reasons.push("unanalysable: empty routine source".into());
    }
    if is_wrapped_source(&routine.source) {
        reasons.push("unanalysable: WRAPPED routine source".into());
    }
    reasons
}

struct ScanState<'a> {
    family: &'a str,
    allow_dynamic_sql: bool,
    allowlist: &'a [String],
    root: &'a Routine,
    visited: HashSet<String>,
    reasons: Vec<String>,
}

pub fn analyze_routine(
    engine: &mut dyn Engine,
    routine: &Routine,
    allow_dynamic_sql: bool,
    allowlist: &[String],
) -> crate::error::Result<Option<UnsafeFinding>> {
    let mut state = ScanState {
        family: routine.dialect.family(),
        allow_dynamic_sql,
        allowlist,
        root: routine,
        visited: HashSet::new(),
        reasons: Vec::new(),
    };
    let scoped = match scoped_source(routine) {
        Ok(source) => source,
        Err(reason) => {
            state.reasons.push(reason);
            String::new()
        }
    };
    if !scoped.is_empty() {
        walk_callable(
            engine,
            &mut state,
            &routine.schema,
            routine.package.as_deref().unwrap_or(&routine.name),
            &scoped,
            0,
        )?;
    }

    let mut tables = referenced_tables(if scoped.is_empty() {
        &routine.source
    } else {
        &scoped
    });
    tables.extend(engine.trigger_target_tables(&tables).unwrap_or_default());
    tables = crate::names::normalize_table_list(tables);
    match engine.trigger_sources(&tables) {
        Ok(triggers) => {
            for trigger in triggers {
                scan_callable_body(&trigger, &mut state, true);
                for call in extract_calls(&trigger.source) {
                    walk_named(engine, &mut state, &trigger.schema, &call, 1)?;
                }
            }
        }
        Err(e) => state
            .reasons
            .push(format!("unanalysable: trigger inspection failed: {e}")),
    }

    state.reasons.sort();
    state.reasons.dedup();
    if state.reasons.is_empty() {
        Ok(None)
    } else {
        Ok(Some(UnsafeFinding {
            routine: routine.qualified_name(),
            reasons: state.reasons,
        }))
    }
}

fn walk_named(
    engine: &mut dyn Engine,
    state: &mut ScanState<'_>,
    schema: &str,
    name: &str,
    depth: usize,
) -> crate::error::Result<()> {
    let bare = name.rsplit('.').next().unwrap_or(name);
    match engine.fetch_callable(schema, bare) {
        Ok(Some(src)) => walk_callable(engine, state, &src.schema, &src.name, &src.source, depth),
        Ok(None) => Ok(()),
        Err(e) => {
            state
                .reasons
                .push(format!("unanalysable: cannot fetch `{name}`: {e}"));
            Ok(())
        }
    }
}

fn walk_callable(
    engine: &mut dyn Engine,
    state: &mut ScanState<'_>,
    schema: &str,
    name: &str,
    source: &str,
    depth: usize,
) -> crate::error::Result<()> {
    if depth > 12 {
        state
            .reasons
            .push("unanalysable: dependency graph deeper than 12".into());
        return Ok(());
    }
    let key = format!(
        "{}.{}",
        schema.to_ascii_uppercase(),
        name.to_ascii_uppercase()
    );
    if !state.visited.insert(key) {
        return Ok(());
    }

    let language = engine
        .fetch_callable(schema, name)
        .ok()
        .flatten()
        .map(|c| c.language)
        .or_else(|| engine.routine_language(state.root).ok())
        .unwrap_or_else(|| state.family.to_string());
    let wrapped = is_wrapped_source(source)
        || engine
            .fetch_callable(schema, name)
            .ok()
            .flatten()
            .map(|c| c.wrapped)
            .unwrap_or(false);
    let mut owned = source.to_string();
    if crate::package_scope::contains_package_body(&owned) {
        match crate::package_scope::scope_package_member(&owned, name) {
            Ok(Some(scoped)) => owned = scoped,
            Ok(None) => {}
            Err(reason) => {
                // A dependency recorded under the package name is not a single
                // member. Scanning the whole body stays fail-closed. A member
                // that cannot be scoped is refused.
                if reason.contains("could not be scoped") {
                    state.reasons.push(reason);
                    return Ok(());
                }
                state.reasons.push(reason);
            }
        }
    }
    let source = owned.as_str();
    let callable = CallableSource {
        schema: schema.into(),
        name: name.into(),
        source: source.into(),
        language,
        wrapped,
    };
    scan_callable_body(&callable, state, depth > 0);

    let stub = Routine {
        schema: schema.into(),
        package: None,
        name: name.into(),
        kind: state.root.kind,
        parameters: vec![],
        source: source.into(),
        dialect: state.root.dialect,
        return_type: None,
    };
    let mut callees = extract_calls(source);
    let listed = match engine.callable_dependencies(if depth == 0 { state.root } else { &stub }) {
        Ok(deps) => deps,
        Err(_) => {
            state
                .reasons
                .push("unanalysable: dependency dictionary query failed".into());
            Vec::new()
        }
    };
    if depth == 0 && state.root.package.is_some() {
        let mentioned: HashSet<String> = crate::source::code_identifiers(source)
            .into_iter()
            .collect();
        callees.extend(
            listed
                .iter()
                .filter(|dep| {
                    let bare = dep.rsplit('.').next().unwrap_or(dep).to_ascii_uppercase();
                    mentioned.contains(&bare)
                })
                .cloned(),
        );
    } else {
        callees.extend(listed.iter().cloned());
    }
    callees.sort();
    callees.dedup();
    for call in callees {
        let bare = call.rsplit('.').next().unwrap_or(&call);
        if bare.eq_ignore_ascii_case(name) {
            continue;
        }
        match engine.fetch_callable(schema, bare) {
            Ok(Some(src)) => {
                walk_callable(
                    engine,
                    state,
                    &src.schema,
                    &src.name,
                    &src.source,
                    depth + 1,
                )?;
            }
            Ok(None) => {
                let dictionary_hit = listed
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(bare) || d.eq_ignore_ascii_case(&call));
                if dictionary_hit && !is_system_dependency(bare) {
                    state.reasons.push(format!(
                        "unanalysable: dependency `{call}` could not be fetched"
                    ));
                }
            }
            Err(e) => state
                .reasons
                .push(format!("unanalysable: cannot fetch `{call}`: {e}")),
        }
    }
    Ok(())
}

fn scan_callable_body(callable: &CallableSource, state: &mut ScanState<'_>, nested: bool) {
    let prefix = if nested {
        format!("{}: ", callable.name)
    } else {
        String::new()
    };
    if callable.wrapped || is_wrapped_source(&callable.source) {
        state
            .reasons
            .push(format!("{prefix}unanalysable: WRAPPED routine source"));
    }
    if looks_like_missing_source(&callable.source) {
        state
            .reasons
            .push(format!("{prefix}unanalysable: empty routine source"));
    }
    if is_opaque_language(&callable.language) {
        state.reasons.push(format!(
            "{prefix}unanalysable: opaque language `{}`",
            callable.language
        ));
    }
    for hit in scan_source(&callable.source) {
        state.reasons.push(format!("{prefix}{hit}"));
    }
    let dynamic = has_dynamic_sql(&callable.source, state.family);
    if !dynamic.is_empty() && !dynamic_allowed(state.root, state.allow_dynamic_sql, state.allowlist)
    {
        for hit in dynamic {
            state.reasons.push(format!("{prefix}dynamic SQL ({hit})"));
        }
    }
}

fn is_system_dependency(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "STANDARD"
            | "DBMS_STANDARD"
            | "SYS"
            | "DBMS_OUTPUT"
            | "DBMS_LOB"
            | "VARCHAR"
            | "NUMERIC"
            | "CLOCK_TIMESTAMP"
    )
}

fn dynamic_allowed(routine: &Routine, allow_dynamic_sql: bool, allowlist: &[String]) -> bool {
    if !allow_dynamic_sql && allowlist.is_empty() {
        return false;
    }
    if allowlist.is_empty() {
        return allow_dynamic_sql;
    }
    let q = routine.qualified_name();
    allowlist.iter().any(|item| {
        item.eq_ignore_ascii_case(&q)
            || item.eq_ignore_ascii_case(&routine.name)
            || q.to_ascii_lowercase().ends_with(&item.to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_commit_and_autonomous() {
        let src = "BEGIN INSERT INTO t VALUES (1); COMMIT; END;";
        assert!(scan_source(src).iter().any(|r| r == "COMMIT"));
        let src = "PRAGMA AUTONOMOUS_TRANSACTION; BEGIN NULL; END;";
        assert!(scan_source(src)
            .iter()
            .any(|r| r == "PRAGMA AUTONOMOUS_TRANSACTION"));
    }

    #[test]
    fn detects_postgres_file_write_and_copy_program() {
        let src = "BEGIN PERFORM pg_file_write('/tmp/x', 'y', false); END;";
        assert!(scan_source(src).iter().any(|r| r == "pg_file_write"));
        let src = "COPY t TO PROGRAM 'cat';";
        assert!(scan_source(src).iter().any(|r| r == "COPY PROGRAM"));
    }

    #[test]
    fn clean_procedure_is_safe() {
        let src = "BEGIN UPDATE emp SET sal = sal * 1.1 WHERE empno = p_id; END;";
        assert!(scan_source(src).is_empty());
    }

    #[test]
    fn pldoc_comments_are_not_database_links() {
        let src = "/*\n * @param p_x binary_integer\n * @return binary_integer\n */\n\
                   -- @author someone\n\
                   FUNCTION bitand(p_x NUMBER) RETURN NUMBER IS BEGIN RETURN p_x; END;";
        assert!(
            !scan_source(src).iter().any(|r| r == "DBLINK"),
            "{:?}",
            scan_source(src)
        );
        let remote = "BEGIN n := remote_seq.NEXTVAL@remote_db; END;";
        assert!(scan_source(remote).iter().any(|r| r == "DBLINK"));
    }

    #[test]
    fn literals_and_dollar_bodies_are_scanned_correctly() {
        assert!(!scan_source("v := 'COMMIT';").iter().any(|r| r == "COMMIT"));
        assert!(!scan_source("v := q'[COMMIT @remote_db]';")
            .iter()
            .any(|r| r == "COMMIT" || r == "DBLINK"));
        let body = "CREATE FUNCTION f() RETURNS void AS $$\nBEGIN\n  -- @param x\n  PERFORM pg_file_write('/tmp/x', 'y', false);\nEND;\n$$ LANGUAGE plpgsql;";
        assert!(scan_source(body).iter().any(|r| r == "pg_file_write"));
        assert!(!scan_source(body).iter().any(|r| r == "DBLINK"));
    }

    fn package_routine(name: &str, source: &str) -> Routine {
        Routine {
            schema: "DEMO_PKG".into(),
            package: Some("DEMO_PKG".into()),
            name: name.into(),
            kind: crate::types::RoutineKind::Procedure,
            parameters: vec![],
            source: source.into(),
            dialect: crate::types::Dialect::Oracle,
            return_type: None,
        }
    }

    #[test]
    fn package_member_scope_blocks_only_reachable_unsafe_helpers() {
        let src = r#"
CREATE OR REPLACE PACKAGE BODY demo_pkg AS
  PROCEDURE unsafe_helper IS
  BEGIN
    COMMIT;
  END;
  PROCEDURE calls_helper IS
  BEGIN
    unsafe_helper;
  END;
  PROCEDURE pure_member IS
  BEGIN
    NULL;
  END;
END demo_pkg;
"#;
        assert!(scan_routine(&package_routine("pure_member", src)).is_none());
        let caller =
            scan_routine(&package_routine("calls_helper", src)).expect("caller must be blocked");
        assert!(caller.reasons.iter().any(|r| r == "COMMIT"), "{caller:?}");
        let helper =
            scan_routine(&package_routine("unsafe_helper", src)).expect("helper must be blocked");
        assert!(helper.reasons.iter().any(|r| r == "COMMIT"), "{helper:?}");
    }
}
