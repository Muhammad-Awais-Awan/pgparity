//! Offline dual-engine that encodes well-known Oracle vs PostgreSQL semantic
//! traps. Used by `pgparity demo`, unit tests, and CI when live clones are
//! unavailable. Live Oracle/PostgreSQL drivers implement the same [`Engine`]
//! trait.

use crate::driver::Engine;
use crate::error::{Error, Result};
use crate::exceptions::{oracle_exception, postgres_exception};
use crate::types::{
    CallArgs, CallOutcome, Dialect, ParamMode, Parameter, Routine, RoutineKind, RowMap,
    TableSnapshot, Value,
};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Emp {
    empno: i64,
    ename: String,
    job: String,
    deptno: i64,
    sal: String,
    comm: Option<String>,
    hire_date: String,
    email: Option<String>,
}

#[derive(Clone)]
struct Dept {
    deptno: i64,
    dname: String,
    loc: String,
    code: String,
}

pub struct DemoEngine {
    dialect: Dialect,
    employees: Vec<Emp>,
    departments: Vec<Dept>,
    snapshot_emp: Option<Vec<Emp>>,
    in_tx: bool,
}

impl DemoEngine {
    pub fn oracle() -> Self {
        Self::new(Dialect::DemoOracle)
    }

    pub fn postgres() -> Self {
        Self::new(Dialect::DemoPostgres)
    }

    fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            employees: seed_employees(),
            departments: seed_departments(),
            snapshot_emp: None,
            in_tx: false,
        }
    }

    fn is_oracle(&self) -> bool {
        matches!(self.dialect, Dialect::DemoOracle | Dialect::Oracle)
    }
}

impl Engine for DemoEngine {
    fn dialect(&self) -> Dialect {
        self.dialect
    }

    fn discover(&mut self, _schema: Option<&str>) -> Result<Vec<Routine>> {
        Ok(catalog(self.dialect))
    }

    fn sample_rows(&mut self, table: &str, limit: usize) -> Result<Vec<RowMap>> {
        let snap = self.snapshot(&[table.to_string()])?;
        Ok(snap
            .tables
            .get(&table.to_ascii_uppercase())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(limit)
            .collect())
    }

    fn list_tables(&mut self, _schema: Option<&str>) -> Result<Vec<String>> {
        Ok(vec!["EMPLOYEES".into(), "DEPARTMENTS".into()])
    }

    fn begin(&mut self) -> Result<()> {
        self.snapshot_emp = Some(self.employees.clone());
        self.in_tx = true;
        Ok(())
    }

    fn execute(
        &mut self,
        routine: &Routine,
        args: &CallArgs,
        max_cursor_rows: usize,
    ) -> Result<CallOutcome> {
        dispatch(self, routine, args, max_cursor_rows)
    }

    fn snapshot(&mut self, tables: &[String]) -> Result<TableSnapshot> {
        let mut snap = TableSnapshot::default();
        for t in tables {
            let key = crate::names::normalize_table_name(t);
            match key.as_str() {
                "EMPLOYEES" | "EMP" => {
                    snap.tables.insert(
                        "EMPLOYEES".into(),
                        self.employees.iter().map(emp_row).collect(),
                    );
                    snap.primary_keys
                        .insert("EMPLOYEES".into(), vec!["EMPNO".into()]);
                }
                "DEPARTMENTS" | "DEPT" => {
                    snap.tables.insert(
                        "DEPARTMENTS".into(),
                        self.departments.iter().map(dept_row).collect(),
                    );
                    snap.primary_keys
                        .insert("DEPARTMENTS".into(), vec!["DEPTNO".into()]);
                }
                other => {
                    snap.tables.insert(other.to_string(), vec![]);
                }
            }
        }
        Ok(snap)
    }

    fn primary_keys(&mut self, table: &str) -> Result<Vec<String>> {
        match crate::names::normalize_table_name(table).as_str() {
            "EMPLOYEES" | "EMP" => Ok(vec!["EMPNO".into()]),
            "DEPARTMENTS" | "DEPT" => Ok(vec!["DEPTNO".into()]),
            _ => Ok(Vec::new()),
        }
    }

    fn fetch_callable(
        &mut self,
        _schema: &str,
        name: &str,
    ) -> Result<Option<crate::driver::CallableSource>> {
        let want = name.rsplit('.').next().unwrap_or(name);
        Ok(catalog(self.dialect)
            .into_iter()
            .find(|r| r.name.eq_ignore_ascii_case(want))
            .map(|r| crate::driver::CallableSource {
                schema: r.schema,
                name: r.name,
                wrapped: crate::source::is_wrapped_source(&r.source),
                language: if self.is_oracle() {
                    "PL/SQL".into()
                } else {
                    "plpgsql".into()
                },
                source: r.source,
            }))
    }

    fn callable_dependencies(&mut self, routine: &Routine) -> Result<Vec<String>> {
        Ok(crate::source::extract_calls(&routine.source))
    }

    fn routine_language(&mut self, _routine: &Routine) -> Result<String> {
        Ok(if self.is_oracle() {
            "PL/SQL".into()
        } else {
            "plpgsql".into()
        })
    }

    fn rollback(&mut self) -> Result<()> {
        if let Some(prev) = self.snapshot_emp.take() {
            self.employees = prev;
        }
        self.in_tx = false;
        Ok(())
    }
}

fn seed_employees() -> Vec<Emp> {
    vec![
        Emp {
            empno: 7369,
            ename: "SMITH".into(),
            job: "CLERK".into(),
            deptno: 20,
            sal: "800.00".into(),
            comm: None,
            hire_date: "1980-12-17 09:15:00".into(),
            email: Some("smith@examplecorp.com".into()),
        },
        Emp {
            empno: 7499,
            ename: "ALLEN".into(),
            job: "SALESMAN".into(),
            deptno: 30,
            sal: "1600.00".into(),
            comm: Some("300.00".into()),
            hire_date: "1981-02-20 14:30:00".into(),
            email: Some("".into()),
        },
        Emp {
            empno: 7521,
            ename: "WARD".into(),
            job: "SALESMAN".into(),
            deptno: 30,
            sal: "1250.00".into(),
            comm: Some("500.00".into()),
            hire_date: "1981-02-22 08:00:00".into(),
            email: None,
        },
        Emp {
            empno: 7839,
            ename: "KING".into(),
            job: "PRESIDENT".into(),
            deptno: 10,
            sal: "5000.00".into(),
            comm: None,
            hire_date: "1981-11-17 00:00:00".into(),
            email: Some("king@examplecorp.com".into()),
        },
        Emp {
            empno: 7902,
            ename: "FORD".into(),
            job: "ANALYST".into(),
            deptno: 20,
            sal: "3000.00".into(),
            comm: None,
            hire_date: "1981-12-03 11:45:00".into(),
            email: Some("ford@examplecorp.com".into()),
        },
        Emp {
            empno: 7654,
            ename: "MARTIN".into(),
            job: "SALESMAN".into(),
            deptno: 30,
            sal: "1250.00".into(),
            comm: None,
            hire_date: "1981-09-28 16:20:00".into(),
            email: Some("martin@examplecorp.com".into()),
        },
    ]
}

fn seed_departments() -> Vec<Dept> {
    vec![
        Dept {
            deptno: 10,
            dname: "ACCOUNTING".into(),
            loc: "NEW YORK".into(),
            code: "ACCT".into(),
        },
        Dept {
            deptno: 20,
            dname: "RESEARCH".into(),
            loc: "DALLAS".into(),
            code: "RD  ".into(),
        },
        Dept {
            deptno: 30,
            dname: "SALES".into(),
            loc: "CHICAGO".into(),
            code: "SALE".into(),
        },
    ]
}

fn emp_row(e: &Emp) -> RowMap {
    let mut r = RowMap::new();
    r.insert("EMPNO".into(), Value::Integer(e.empno));
    r.insert("ENAME".into(), Value::Text(e.ename.clone()));
    r.insert("JOB".into(), Value::Text(e.job.clone()));
    r.insert("DEPTNO".into(), Value::Integer(e.deptno));
    r.insert("SAL".into(), Value::Number(e.sal.clone()));
    r.insert(
        "COMM".into(),
        e.comm
            .as_ref()
            .map(|c| Value::Number(c.clone()))
            .unwrap_or(Value::Null),
    );
    r.insert("HIRE_DATE".into(), Value::Timestamp(e.hire_date.clone()));
    r.insert(
        "EMAIL".into(),
        match &e.email {
            None => Value::Null,
            Some(s) => Value::Text(s.clone()),
        },
    );
    r
}

fn dept_row(d: &Dept) -> RowMap {
    let mut r = RowMap::new();
    r.insert("DEPTNO".into(), Value::Integer(d.deptno));
    r.insert("DNAME".into(), Value::Text(d.dname.clone()));
    r.insert("LOC".into(), Value::Text(d.loc.clone()));
    r.insert("CODE".into(), Value::Text(d.code.clone()));
    r
}

fn p(name: &str, pos: i32, mode: ParamMode, ty: &str) -> Parameter {
    Parameter {
        name: name.into(),
        position: pos,
        mode,
        data_type: ty.into(),
        data_length: None,
        precision: None,
        scale: None,
        default_value: None,
    }
}

fn catalog(dialect: Dialect) -> Vec<Routine> {
    let ora = matches!(dialect, Dialect::DemoOracle | Dialect::Oracle);
    let schema = if ora { "HR" } else { "hr" };
    let mk = |name: &str,
              kind: RoutineKind,
              package: Option<&str>,
              params: Vec<Parameter>,
              source: &str| {
        Routine {
            schema: schema.into(),
            package: package.map(|s| {
                if ora {
                    s.to_string()
                } else {
                    s.to_ascii_lowercase()
                }
            }),
            name: if ora {
                name.to_string()
            } else {
                name.to_ascii_lowercase()
            },
            kind,
            parameters: params,
            source: source.into(),
            dialect,
            return_type: None,
        }
    };

    vec![
        mk(
            "GET_EMPLOYEE_NAME",
            RoutineKind::Function,
            None,
            vec![p("P_EMPNO", 1, ParamMode::In, "NUMBER")],
            "FUNCTION get_employee_name(p_empno NUMBER) RETURN VARCHAR2 IS v VARCHAR2(40); BEGIN SELECT ename INTO v FROM employees WHERE empno = p_empno; RETURN v; END;",
        ),
        mk(
            "NORMALIZE_EMAIL",
            RoutineKind::Function,
            None,
            vec![p("P_EMAIL", 1, ParamMode::In, "VARCHAR2")],
            "FUNCTION normalize_email(p_email VARCHAR2) RETURN VARCHAR2 IS BEGIN IF p_email IS NULL THEN RETURN 'MISSING'; END IF; RETURN LOWER(p_email); END;",
        ),
        mk(
            "HIRE_STAMP",
            RoutineKind::Function,
            None,
            vec![p("P_EMPNO", 1, ParamMode::In, "NUMBER")],
            "FUNCTION hire_stamp(p_empno NUMBER) RETURN DATE IS v DATE; BEGIN SELECT hire_date INTO v FROM employees WHERE empno = p_empno; RETURN v; END;",
        ),
        mk(
            "ROUND_COMMISSION",
            RoutineKind::Function,
            None,
            vec![p("P_AMOUNT", 1, ParamMode::In, "NUMBER")],
            "FUNCTION round_commission(p_amount NUMBER) RETURN NUMBER IS BEGIN RETURN ROUND(p_amount, 2); END;",
        ),
        mk(
            "FIND_DEPT_BY_CODE",
            RoutineKind::Function,
            None,
            vec![p("P_CODE", 1, ParamMode::In, "CHAR")],
            "FUNCTION find_dept_by_code(p_code CHAR) RETURN NUMBER IS v NUMBER; BEGIN SELECT deptno INTO v FROM departments WHERE code = p_code; RETURN v; END;",
        ),
        mk(
            "LIST_EMPLOYEES",
            RoutineKind::Procedure,
            None,
            vec![
                p("P_DEPTNO", 1, ParamMode::In, "NUMBER"),
                p("P_CURSOR", 2, ParamMode::Out, "REF CURSOR"),
            ],
            "PROCEDURE list_employees(p_deptno NUMBER, p_cursor OUT SYS_REFCURSOR) IS BEGIN OPEN p_cursor FOR SELECT empno, ename, comm FROM employees WHERE deptno = p_deptno ORDER BY comm, empno; END;",
        ),
        mk(
            "RAISE_SALARY",
            RoutineKind::Procedure,
            None,
            vec![
                p("P_EMPNO", 1, ParamMode::In, "NUMBER"),
                p("P_PCT", 2, ParamMode::In, "NUMBER"),
                p("P_NEW_SAL", 3, ParamMode::Out, "NUMBER"),
            ],
            "PROCEDURE raise_salary(p_empno NUMBER, p_pct NUMBER, p_new_sal OUT NUMBER) IS BEGIN UPDATE employees SET sal = sal * (1 + p_pct/100) WHERE empno = p_empno; SELECT sal INTO p_new_sal FROM employees WHERE empno = p_empno; END;",
        ),
        mk(
            "SAFE_DIVIDE",
            RoutineKind::Function,
            None,
            vec![
                p("P_A", 1, ParamMode::In, "NUMBER"),
                p("P_B", 2, ParamMode::In, "NUMBER"),
            ],
            "FUNCTION safe_divide(p_a NUMBER, p_b NUMBER) RETURN NUMBER IS BEGIN RETURN p_a / p_b; END;",
        ),
        mk(
            "DIVIDE_OR_NULL",
            RoutineKind::Function,
            None,
            vec![
                p("P_A", 1, ParamMode::In, "NUMBER"),
                p("P_B", 2, ParamMode::In, "NUMBER"),
            ],
            "FUNCTION divide_or_null(p_a NUMBER, p_b NUMBER) RETURN NUMBER IS BEGIN RETURN p_a / p_b; EXCEPTION WHEN ZERO_DIVIDE THEN RETURN NULL; END;",
        ),
        mk(
            "GET_COUNT",
            RoutineKind::Function,
            Some("EMP_PKG"),
            vec![p("P_DEPTNO", 1, ParamMode::In, "NUMBER")],
            "PACKAGE EMP_PKG FUNCTION get_count(p_deptno NUMBER) RETURN NUMBER;",
        ),
        mk(
            "UNSAFE_COMMIT_AUDIT",
            RoutineKind::Procedure,
            None,
            vec![p("P_NOTE", 1, ParamMode::In, "VARCHAR2")],
            "PROCEDURE unsafe_commit_audit(p_note VARCHAR2) IS BEGIN INSERT INTO employees(empno,ename,job,deptno,sal,hire_date) VALUES (9999,'AUDIT','CLERK',10,1,SYSDATE); COMMIT; END;",
        ),
        mk(
            "CLOCK_NOW",
            RoutineKind::Function,
            None,
            vec![],
            "FUNCTION clock_now RETURN DATE IS BEGIN RETURN SYSDATE; END; -- clock",
        ),
        mk(
            "SESSION_FLAG",
            RoutineKind::Function,
            None,
            vec![p("P_TOKEN", 1, ParamMode::In, "VARCHAR2")],
            "FUNCTION session_flag(p_token VARCHAR2) RETURN NUMBER IS BEGIN IF SYS_CONTEXT('USERENV','SID') = '1' THEN RETURN 1; END IF; RETURN 0; END;",
        ),
    ]
}

fn arg<'a>(args: &'a CallArgs, name: &str) -> Option<&'a Value> {
    args.values
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn as_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Integer(i)) => Some(*i),
        Some(Value::Number(n)) => n.parse().ok(),
        Some(Value::Text(s)) => s.parse().ok(),
        _ => None,
    }
}

fn as_text(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::Text(s)) => Some(s.clone()),
        Some(other) => Some(other.display().trim_matches('"').to_string()),
    }
}

fn as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Float(f)) => Some(*f),
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(n)) => n.parse().ok(),
        Some(Value::Text(s)) => s.parse().ok(),
        _ => None,
    }
}

fn dispatch(
    eng: &mut DemoEngine,
    routine: &Routine,
    args: &CallArgs,
    max_cursor_rows: usize,
) -> Result<CallOutcome> {
    let name = routine.name.to_ascii_uppercase();
    match name.as_str() {
        "GET_EMPLOYEE_NAME" => get_employee_name(eng, args),
        "NORMALIZE_EMAIL" => Ok(normalize_email(eng, args)),
        "HIRE_STAMP" => hire_stamp(eng, args),
        "ROUND_COMMISSION" => Ok(round_commission(eng, args)),
        "FIND_DEPT_BY_CODE" => find_dept_by_code(eng, args),
        "LIST_EMPLOYEES" => Ok(list_employees(eng, args, max_cursor_rows)),
        "RAISE_SALARY" => raise_salary(eng, args),
        "SAFE_DIVIDE" => Ok(safe_divide(eng, args)),
        "DIVIDE_OR_NULL" => Ok(divide_or_null(eng, args)),
        "GET_COUNT" => Ok(get_count(eng, args)),
        "UNSAFE_COMMIT_AUDIT" => Ok(unsafe_commit_audit(eng, args)),
        "CLOCK_NOW" => Ok(clock_now(eng)),
        "SESSION_FLAG" => Ok(session_flag()),
        other => Err(Error::msg(format!("demo engine has no routine {other}"))),
    }
}

fn get_employee_name(eng: &DemoEngine, args: &CallArgs) -> Result<CallOutcome> {
    let id = as_i64(arg(args, "P_EMPNO")).unwrap_or(-1);
    let mut out = CallOutcome::ok();
    match eng.employees.iter().find(|e| e.empno == id) {
        Some(e) => out.return_value = Some(Value::Text(e.ename.clone())),
        None => {
            out.exception = Some(if eng.is_oracle() {
                oracle_exception("ORA-01403", "no data found")
            } else {
                postgres_exception("P0002", "query returned no rows")
            });
        }
    }
    Ok(out)
}

fn normalize_email(eng: &DemoEngine, args: &CallArgs) -> CallOutcome {
    let raw = arg(args, "P_EMAIL");
    let mut out = CallOutcome::ok();
    // Oracle: empty string is NULL. PostgreSQL: empty string is a value.
    let is_null = match raw {
        None | Some(Value::Null) => true,
        Some(Value::Text(s)) if s.is_empty() && eng.is_oracle() => true,
        _ => false,
    };
    if is_null {
        out.return_value = Some(Value::Text("MISSING".into()));
    } else {
        let s = as_text(raw).unwrap_or_default();
        out.return_value = Some(Value::Text(s.to_ascii_lowercase()));
    }
    out
}

fn hire_stamp(eng: &DemoEngine, args: &CallArgs) -> Result<CallOutcome> {
    let id = as_i64(arg(args, "P_EMPNO")).unwrap_or(-1);
    let mut out = CallOutcome::ok();
    match eng.employees.iter().find(|e| e.empno == id) {
        Some(e) => {
            if eng.is_oracle() {
                out.return_value = Some(Value::Timestamp(e.hire_date.clone()));
            } else {
                // Converted DATE column dropped the time component.
                let day = e
                    .hire_date
                    .split_whitespace()
                    .next()
                    .unwrap_or(&e.hire_date);
                out.return_value = Some(Value::Date(format!("{day} 00:00:00")));
            }
        }
        None => {
            out.exception = Some(if eng.is_oracle() {
                oracle_exception("ORA-01403", "no data found")
            } else {
                postgres_exception("P0002", "query returned no rows")
            });
        }
    }
    Ok(out)
}

fn round_commission(eng: &DemoEngine, args: &CallArgs) -> CallOutcome {
    let amount = as_f64(arg(args, "P_AMOUNT")).unwrap_or(0.0);
    let mut out = CallOutcome::ok();
    if eng.is_oracle() {
        // Oracle ROUND half away from zero.
        let rounded = (amount * 100.0).round() / 100.0;
        out.return_value = Some(Value::Number(format!("{rounded:.2}")));
    } else {
        // Naive PG conversion used truncating CAST to numeric(5,2) in one path,
        // and banker's rounding via float in another. Demo uses truncation
        // toward zero at 2 d.p. to surface a silent conversion bug.
        let truncated = (amount * 100.0).trunc() / 100.0;
        out.return_value = Some(Value::Number(format!("{truncated:.2}")));
    }
    out
}

fn find_dept_by_code(eng: &DemoEngine, args: &CallArgs) -> Result<CallOutcome> {
    let code = as_text(arg(args, "P_CODE")).unwrap_or_default();
    let mut out = CallOutcome::ok();
    let found = if eng.is_oracle() {
        // CHAR comparison blank-pads.
        eng.departments
            .iter()
            .find(|d| d.code.trim_end() == code.trim_end())
    } else {
        // VARCHAR conversion kept trailing spaces on the column but the bind
        // was trimmed, or vice versa — equality fails for padded CHAR.
        eng.departments.iter().find(|d| d.code == code)
    };
    match found {
        Some(d) => out.return_value = Some(Value::Integer(d.deptno)),
        None => {
            out.exception = Some(if eng.is_oracle() {
                oracle_exception("ORA-01403", "no data found")
            } else {
                postgres_exception("P0002", "query returned no rows")
            });
        }
    }
    Ok(out)
}

fn list_employees(eng: &DemoEngine, args: &CallArgs, max_cursor_rows: usize) -> CallOutcome {
    let dept = as_i64(arg(args, "P_DEPTNO")).unwrap_or(-1);
    let mut rows: Vec<&Emp> = eng.employees.iter().filter(|e| e.deptno == dept).collect();
    if eng.is_oracle() {
        // Oracle ORDER BY comm ASC puts NULLs last.
        rows.sort_by(|a, b| match (&a.comm, &b.comm) {
            (None, None) => a.empno.cmp(&b.empno),
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) => x.cmp(y).then(a.empno.cmp(&b.empno)),
        });
    } else {
        // PostgreSQL ORDER BY comm ASC puts NULLs first by default.
        rows.sort_by(|a, b| match (&a.comm, &b.comm) {
            (None, None) => a.empno.cmp(&b.empno),
            (None, Some(_)) => std::cmp::Ordering::Less,
            (Some(_), None) => std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => x.cmp(y).then(a.empno.cmp(&b.empno)),
        });
    }
    let cursor: Vec<RowMap> = rows
        .into_iter()
        .take(max_cursor_rows)
        .map(|e| {
            let mut r = RowMap::new();
            r.insert("EMPNO".into(), Value::Integer(e.empno));
            r.insert("ENAME".into(), Value::Text(e.ename.clone()));
            r.insert(
                "COMM".into(),
                e.comm
                    .as_ref()
                    .map(|c| Value::Number(c.clone()))
                    .unwrap_or(Value::Null),
            );
            r
        })
        .collect();
    let mut out = CallOutcome::ok();
    out.cursors.insert("P_CURSOR".into(), cursor.clone());
    out.out_params
        .insert("P_CURSOR".into(), Value::Cursor(cursor));
    out
}

fn raise_salary(eng: &mut DemoEngine, args: &CallArgs) -> Result<CallOutcome> {
    let id = as_i64(arg(args, "P_EMPNO")).unwrap_or(-1);
    let pct = as_f64(arg(args, "P_PCT")).unwrap_or(0.0);
    let oracle = eng.is_oracle();
    let mut out = CallOutcome::ok();
    let Some(emp) = eng.employees.iter_mut().find(|e| e.empno == id) else {
        out.exception = Some(if oracle {
            oracle_exception("ORA-01403", "no data found")
        } else {
            postgres_exception("P0002", "query returned no rows")
        });
        return Ok(out);
    };
    let sal: f64 = emp.sal.parse().unwrap_or(0.0);
    let new_sal = if oracle {
        sal * (1.0 + pct / 100.0)
    } else {
        // Converted routine applied the raise to COMM instead of SAL.
        if let Some(comm) = emp.comm.as_mut() {
            let c: f64 = comm.parse().unwrap_or(0.0);
            *comm = format!("{:.2}", c * (1.0 + pct / 100.0));
        }
        sal
    };
    if oracle {
        emp.sal = format!("{new_sal:.2}");
    }
    out.out_params
        .insert("P_NEW_SAL".into(), Value::Number(format!("{new_sal:.2}")));
    out.rows_affected = 1;
    Ok(out)
}

fn safe_divide(eng: &DemoEngine, args: &CallArgs) -> CallOutcome {
    let a = as_f64(arg(args, "P_A")).unwrap_or(0.0);
    let b = as_f64(arg(args, "P_B")).unwrap_or(0.0);
    let mut out = CallOutcome::ok();
    if b == 0.0 {
        out.exception = Some(if eng.is_oracle() {
            oracle_exception("ORA-01476", "divisor is equal to zero")
        } else {
            postgres_exception("22012", "division by zero")
        });
    } else {
        out.return_value = Some(Value::Number(format!("{}", a / b)));
    }
    out
}

fn divide_or_null(eng: &DemoEngine, args: &CallArgs) -> CallOutcome {
    let a = as_f64(arg(args, "P_A")).unwrap_or(0.0);
    let b = as_f64(arg(args, "P_B")).unwrap_or(0.0);
    let mut out = CallOutcome::ok();
    if b == 0.0 {
        if eng.is_oracle() {
            // Converted handler was dropped: Oracle demo keeps ZERO_DIVIDE -> NULL
            // while a buggy PG conversion lets 22012 escape. Invert for a real bug:
            out.return_value = Some(Value::Null);
        } else {
            out.exception = Some(postgres_exception("22012", "division by zero"));
        }
    } else {
        out.return_value = Some(Value::Number(format!("{}", a / b)));
    }
    out
}

fn get_count(eng: &DemoEngine, args: &CallArgs) -> CallOutcome {
    let dept = as_i64(arg(args, "P_DEPTNO")).unwrap_or(-1);
    let n = eng.employees.iter().filter(|e| e.deptno == dept).count() as i64;
    let mut out = CallOutcome::ok();
    out.return_value = Some(Value::Integer(n));
    out
}

fn unsafe_commit_audit(eng: &mut DemoEngine, args: &CallArgs) -> CallOutcome {
    let _ = args;
    eng.employees.push(Emp {
        empno: 9999,
        ename: "AUDIT".into(),
        job: "CLERK".into(),
        deptno: 10,
        sal: "1.00".into(),
        comm: None,
        hire_date: "2026-12-26 00:00:00".into(),
        email: None,
    });
    // COMMIT: rollback will not restore. Snapshot is discarded to model this.
    eng.snapshot_emp = None;
    CallOutcome::ok()
}

fn session_flag() -> CallOutcome {
    let mut out = CallOutcome::ok();
    out.return_value = Some(Value::Integer(0));
    out
}

fn clock_now(eng: &DemoEngine) -> CallOutcome {
    let mut out = CallOutcome::ok();
    if eng.is_oracle() {
        out.return_value = Some(Value::Timestamp("2026-12-26 14:00:01".into()));
    } else {
        out.return_value = Some(Value::Timestamp("2026-12-26 14:00:02".into()));
    }
    out
}

pub fn demo_tables() -> Vec<String> {
    vec!["EMPLOYEES".into(), "DEPARTMENTS".into()]
}

#[allow(dead_code)]
fn _keep_btreemap() -> BTreeMap<String, Value> {
    BTreeMap::new()
}
