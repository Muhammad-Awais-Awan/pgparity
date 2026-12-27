use crate::error::Result;
use crate::names::{normalize_table_list, normalize_table_name};
use crate::types::{CallArgs, CallOutcome, Dialect, Routine, RowMap, TableSnapshot};

#[derive(Clone, Debug)]
pub struct ForeignKey {
    pub column: String,
    pub ref_table: String,
    pub ref_column: String,
}

#[derive(Clone, Debug)]
pub struct CallableSource {
    pub schema: String,
    pub name: String,
    pub source: String,
    pub language: String,
    pub wrapped: bool,
}

/// Abstraction over Oracle, PostgreSQL, and the offline demo engines.
/// Collection IN/OUT binds on rust-oracledb 26.0.0-beta.7 remain incomplete
/// (Appendix A still lists "SQL and PL/SQL types and collections" as unsupported).
/// Adapters therefore expose collections as JSON text when native binds fail.
pub trait Engine {
    fn dialect(&self) -> Dialect;
    fn discover(&mut self, schema: Option<&str>) -> Result<Vec<Routine>>;
    fn sample_rows(&mut self, table: &str, limit: usize) -> Result<Vec<RowMap>>;
    fn list_tables(&mut self, schema: Option<&str>) -> Result<Vec<String>>;
    fn begin(&mut self) -> Result<()>;
    fn execute(
        &mut self,
        routine: &Routine,
        args: &CallArgs,
        max_cursor_rows: usize,
    ) -> Result<CallOutcome>;
    fn snapshot(&mut self, tables: &[String]) -> Result<TableSnapshot>;
    fn rollback(&mut self) -> Result<()>;

    fn snapshot_limited(
        &mut self,
        tables: &[String],
        limit: Option<usize>,
    ) -> Result<TableSnapshot> {
        let snap = self.snapshot(tables)?;
        if let Some(limit) = limit {
            for (table, rows) in &snap.tables {
                if rows.len() > limit {
                    return Err(crate::error::Error::msg(format!(
                        "snapshot_limit_exceeded: table {table} has {} rows (limit {limit})",
                        rows.len()
                    )));
                }
            }
        }
        Ok(snap)
    }

    fn primary_keys(&mut self, _table: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn trigger_target_tables(&mut self, _tables: &[String]) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn check_constraints(&mut self, _table: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn foreign_keys(&mut self, _table: &str) -> Result<Vec<ForeignKey>> {
        Ok(Vec::new())
    }

    fn callable_dependencies(&mut self, _routine: &Routine) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn fetch_callable(&mut self, _schema: &str, _name: &str) -> Result<Option<CallableSource>> {
        Ok(None)
    }

    fn trigger_sources(&mut self, _tables: &[String]) -> Result<Vec<CallableSource>> {
        Ok(Vec::new())
    }

    fn routine_language(&mut self, _routine: &Routine) -> Result<String> {
        Ok("pl/sql".into())
    }
}

pub fn referenced_tables(source: &str) -> Vec<String> {
    let re = regex::Regex::new(
        r"(?i)\b(?:FROM|JOIN|UPDATE|INSERT\s+INTO|DELETE\s+FROM|MERGE\s+INTO)\s+([A-Z][A-Z0-9_$#]*(?:\.[A-Z][A-Z0-9_$#]*)?)",
    )
    .unwrap();
    let mut tables = Vec::new();
    for cap in re.captures_iter(source) {
        let name = normalize_table_name(&cap[1]);
        if !matches!(
            name.as_str(),
            "DUAL" | "SELECT" | "SET" | "WHERE" | "VALUES" | "TABLE"
        ) && !tables.contains(&name)
        {
            tables.push(name);
        }
    }
    tables
}

pub fn expand_watched_tables(engine: &mut dyn Engine, tables: &[String]) -> Result<Vec<String>> {
    let mut watched = normalize_table_list(tables.iter().cloned());
    for _ in 0..3 {
        let extra = engine.trigger_target_tables(&watched)?;
        let before = watched.len();
        watched.extend(extra);
        watched = normalize_table_list(watched);
        if watched.len() == before {
            break;
        }
    }
    Ok(watched)
}

#[cfg(test)]
mod tests {
    use super::referenced_tables;

    #[test]
    fn ignores_into_variables_and_keeps_real_tables() {
        let src = r#"
            SELECT ename INTO v FROM employees WHERE empno = p_empno;
            SELECT COUNT(*) INTO n FROM hr.employees WHERE deptno = p_deptno;
            SELECT sal INTO STRICT p_new_sal FROM employees;
            UPDATE employees SET sal = sal * 1.1;
            INSERT INTO employees(empno) VALUES (1);
        "#;
        let tables = referenced_tables(src);
        assert!(tables.iter().any(|t| t == "EMPLOYEES"));
        assert!(!tables.iter().any(|t| t == "HR.EMPLOYEES"));
        assert!(!tables
            .iter()
            .any(|t| t == "V" || t == "N" || t == "STRICT" || t == "P_NEW_SAL"));
    }
}
