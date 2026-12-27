//! Live Oracle adapter using Oracle's pure-Rust thin driver (`oracledb` /
//! rust-oracledb 26.0.0-beta.7). No Instant Client is required.
//!
//! Documented beta gaps (see docs/ORACLE_DRIVER.md):
//! - Appendix A still lists "SQL and PL/SQL types and collections" as unsupported
//!   even though the guide documents DbObject/NestedTable/Varray/AssociativeArray
//!   fetch. Collection IN/OUT binds are attempted natively and fall back to a
//!   JSON wrapper query when the driver rejects the bind.
//! - Implicit result sets and scrollable cursors are unsupported.
//! - Driver is pre-release; APIs may change.

use crate::config::parse_oracle_url;
use crate::driver::{referenced_tables, CallableSource, Engine, ForeignKey};
use crate::error::{Error, Result};
use crate::exceptions::oracle_exception;
use crate::names::normalize_table_name;
use crate::types::{
    CallArgs, CallOutcome, Dialect, ParamMode, Parameter, Routine, RoutineKind, RowMap,
    TableSnapshot, Value,
};
use crate::typing::coerce_typed_text;
use oracledb::{Config, Connection};
use std::collections::BTreeMap;

pub struct OracleEngine {
    conn: Connection,
    user: String,
    pass: String,
    connect: String,
}

impl OracleEngine {
    pub fn connect(url: &str) -> Result<Self> {
        let (user, pass, connect) = parse_oracle_url(url)?;
        let conn = open_connection(&user, &pass, &connect)?;
        Ok(Self {
            conn,
            user,
            pass,
            connect,
        })
    }

    fn reconnect(&mut self) -> Result<()> {
        self.conn = open_connection(&self.user, &self.pass, &self.connect)?;
        Ok(())
    }
}

fn open_connection(user: &str, pass: &str, connect: &str) -> Result<Connection> {
    let config = Config::default()
        .set_credentials(user, pass)
        .set_connect_string(connect)
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let conn = oracledb::connect(config).map_err(|e| Error::Oracle(e.to_string()))?;
    conn.execute(
        "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS' NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS'",
        &[],
    )
    .map_err(|e| Error::Oracle(e.to_string()))?;
    Ok(conn)
}

impl Engine for OracleEngine {
    fn dialect(&self) -> Dialect {
        Dialect::Oracle
    }

    fn discover(&mut self, schema: Option<&str>) -> Result<Vec<Routine>> {
        let owner = schema.unwrap_or("").to_ascii_uppercase();
        let sql = if owner.is_empty() {
            "SELECT owner, object_name, procedure_name, object_type
             FROM all_procedures
             WHERE owner = USER
             ORDER BY owner, object_name, procedure_name"
                .to_string()
        } else {
            format!(
                "SELECT owner, object_name, procedure_name, object_type
                 FROM all_procedures
                 WHERE owner = '{owner}'
                 ORDER BY owner, object_name, procedure_name"
            )
        };
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut routines = Vec::new();
        for row_result in cursor {
            let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
            let owner: String = row.get(0).unwrap_or_default();
            let object_name: String = row.get(1).unwrap_or_default();
            let procedure_name: Option<String> = row.get(2).ok();
            let object_type: String = row.get(3).unwrap_or_default();
            let (package, name, kind) = match (
                object_type.to_ascii_uppercase().as_str(),
                procedure_name.as_deref(),
            ) {
                ("PACKAGE", None | Some("")) => (
                    Some(object_name.clone()),
                    object_name.clone(),
                    RoutineKind::Package,
                ),
                ("PACKAGE", Some(proc)) => {
                    let kind = packaged_kind(&self.conn, &owner, &object_name, proc)?;
                    (Some(object_name.clone()), proc.to_string(), kind)
                }
                ("FUNCTION", _) => (None, object_name.clone(), RoutineKind::Function),
                ("PROCEDURE", _) => (None, object_name.clone(), RoutineKind::Procedure),
                _ => continue,
            };
            if kind == RoutineKind::Package {
                continue;
            }
            let (parameters, return_type) =
                load_args(&self.conn, &owner, package.as_deref(), &name)?;
            let mut source = load_source(&self.conn, &owner, package.as_deref().unwrap_or(&name))?;
            if package.is_some() {
                if let Ok(Some(scoped)) = crate::package_scope::scope_package_member(&source, &name)
                {
                    source = scoped;
                }
            }
            routines.push(Routine {
                schema: owner,
                package,
                name,
                kind,
                parameters,
                source,
                dialect: Dialect::Oracle,
                return_type,
            });
        }
        Ok(routines)
    }

    fn sample_rows(&mut self, table: &str, limit: usize) -> Result<Vec<RowMap>> {
        let sql = format!(
            "SELECT * FROM {} FETCH FIRST {} ROWS ONLY",
            sanitize_ident(table),
            limit
        );
        fetch_rows(&self.conn, &sql, Some(limit))
    }

    fn list_tables(&mut self, schema: Option<&str>) -> Result<Vec<String>> {
        let owner = schema.unwrap_or("").to_ascii_uppercase();
        let sql = if owner.is_empty() {
            "SELECT table_name FROM user_tables ORDER BY table_name".to_string()
        } else {
            format!("SELECT table_name FROM all_tables WHERE owner = '{owner}' ORDER BY table_name")
        };
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut tables = Vec::new();
        for row_result in cursor {
            let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
            let name: String = row.get(0).unwrap_or_default();
            tables.push(name);
        }
        Ok(tables)
    }

    fn begin(&mut self) -> Result<()> {
        // rust-oracledb starts a transaction on first DML; nothing to do.
        Ok(())
    }

    fn execute(
        &mut self,
        routine: &Routine,
        args: &CallArgs,
        max_cursor_rows: usize,
    ) -> Result<CallOutcome> {
        let outcome = execute_oracle(&self.conn, &self.user, routine, args, max_cursor_rows)?;
        // rust-oracledb 26.0.0-beta.7 can leave the thin connection wedged after
        // some PL/SQL errors such as ORA-01438. Reconnect so the next case is
        // not stuck in SQL*Net more data from client.
        if outcome.exception.is_some() {
            self.reconnect()?;
        }
        Ok(outcome)
    }

    fn snapshot(&mut self, tables: &[String]) -> Result<TableSnapshot> {
        let mut snap = TableSnapshot::default();
        for t in tables {
            let key = normalize_table_name(t);
            let sql = format!("SELECT * FROM {}", sanitize_ident(&key));
            let rows = fetch_rows(&self.conn, &sql, None)?;
            let pk = self.primary_keys(&key).unwrap_or_default();
            snap.primary_keys.insert(key.clone(), pk);
            snap.tables.insert(key, rows);
        }
        Ok(snap)
    }

    fn rollback(&mut self) -> Result<()> {
        self.conn
            .rollback()
            .map_err(|e| Error::Oracle(e.to_string()))
    }

    fn primary_keys(&mut self, table: &str) -> Result<Vec<String>> {
        let table = normalize_table_name(table);
        let sql = format!(
            "SELECT cols.column_name
             FROM all_constraints cons
             JOIN all_cons_columns cols
               ON cons.owner = cols.owner AND cons.constraint_name = cols.constraint_name
             WHERE cons.constraint_type = 'P'
               AND cons.owner = USER
               AND cons.table_name = '{table}'
             ORDER BY cols.position"
        );
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut cols = Vec::new();
        for row_result in cursor {
            let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
            let name: String = row.get(0).unwrap_or_default();
            cols.push(name.to_ascii_uppercase());
        }
        Ok(cols)
    }

    fn trigger_target_tables(&mut self, tables: &[String]) -> Result<Vec<String>> {
        let mut found = Vec::new();
        for table in tables {
            let table = normalize_table_name(table);
            let sql = format!(
                "SELECT trigger_name, trigger_body
                 FROM all_triggers
                 WHERE owner = USER AND table_name = '{table}'"
            );
            let cursor = self
                .conn
                .query(&sql, &[])
                .map_err(|e| Error::Oracle(e.to_string()))?;
            let mut trigger_names = Vec::new();
            for row_result in cursor {
                let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
                let name: String = row.get(0).unwrap_or_default();
                let body: String = row.get(1).unwrap_or_default();
                trigger_names.push(name);
                found.extend(referenced_tables(&body));
            }
            for trigger in trigger_names {
                let dep_sql = format!(
                    "SELECT referenced_name
                     FROM all_dependencies
                     WHERE owner = USER
                       AND name = '{trigger}'
                       AND type = 'TRIGGER'
                       AND referenced_type = 'TABLE'"
                );
                if let Ok(dep_cursor) = self.conn.query(&dep_sql, &[]) {
                    for row in dep_cursor.flatten() {
                        let name: String = row.get(0).unwrap_or_default();
                        found.push(normalize_table_name(&name));
                    }
                }
            }
        }
        found.retain(|t| t != "DUAL");
        found.sort();
        found.dedup();
        Ok(found)
    }

    fn check_constraints(&mut self, table: &str) -> Result<Vec<String>> {
        let table = normalize_table_name(table);
        let sql = format!(
            "SELECT search_condition FROM all_constraints
             WHERE owner = USER AND table_name = '{table}' AND constraint_type = 'C'"
        );
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut out = Vec::new();
        for row in cursor.flatten() {
            if let Ok(cond) = row.get::<String>(0) {
                out.push(cond);
            }
        }
        Ok(out)
    }

    fn foreign_keys(&mut self, table: &str) -> Result<Vec<ForeignKey>> {
        let table = normalize_table_name(table);
        let sql = format!(
            "SELECT a.column_name, c_pk.table_name, b.column_name
             FROM all_constraints c
             JOIN all_cons_columns a
               ON a.owner = c.owner AND a.constraint_name = c.constraint_name
             JOIN all_constraints c_pk
               ON c_pk.owner = c.r_owner AND c_pk.constraint_name = c.r_constraint_name
             JOIN all_cons_columns b
               ON b.owner = c_pk.owner AND b.constraint_name = c_pk.constraint_name
              AND b.position = a.position
             WHERE c.constraint_type = 'R'
               AND c.owner = USER
               AND c.table_name = '{table}'"
        );
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut out = Vec::new();
        for row in cursor.flatten() {
            out.push(ForeignKey {
                column: row.get::<String>(0).unwrap_or_default(),
                ref_table: normalize_table_name(&row.get::<String>(1).unwrap_or_default()),
                ref_column: row.get::<String>(2).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    fn callable_dependencies(&mut self, routine: &Routine) -> Result<Vec<String>> {
        let name = routine
            .package
            .as_deref()
            .unwrap_or(&routine.name)
            .to_ascii_uppercase();
        let sql = format!(
            "SELECT referenced_name FROM all_dependencies
             WHERE owner = USER AND name = '{name}'
               AND referenced_type IN ('PROCEDURE', 'FUNCTION', 'PACKAGE')
               AND referenced_owner NOT IN ('SYS', 'SYSTEM')
               AND referenced_name NOT IN ('STANDARD', '{name}')"
        );
        let cursor = self
            .conn
            .query(&sql, &[])
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let mut out = Vec::new();
        for row in cursor.flatten() {
            out.push(row.get::<String>(0).unwrap_or_default());
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn fetch_callable(&mut self, schema: &str, name: &str) -> Result<Option<CallableSource>> {
        let owner = if schema.is_empty() {
            "USER".to_string()
        } else {
            format!("'{}'", schema.replace('\'', "''").to_ascii_uppercase())
        };
        let owner_pred = if schema.is_empty() {
            "owner = USER".to_string()
        } else {
            format!("owner = {owner}")
        };
        let bare = name
            .rsplit('.')
            .next()
            .unwrap_or(name)
            .replace('\'', "''")
            .to_ascii_uppercase();
        let sql = format!(
            "SELECT text FROM all_source WHERE {owner_pred} AND name = '{bare}' ORDER BY type, line"
        );
        let cursor = match self.conn.query(&sql, &[]) {
            Ok(c) => c,
            Err(e) => return Err(Error::Oracle(e.to_string())),
        };
        let mut src = String::new();
        for row in cursor.flatten() {
            src.push_str(&row.get::<String>(0).unwrap_or_default());
        }
        if src.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(CallableSource {
            schema: schema.to_string(),
            name: bare,
            wrapped: crate::source::is_wrapped_source(&src),
            language: "PL/SQL".into(),
            source: src,
        }))
    }

    fn trigger_sources(&mut self, tables: &[String]) -> Result<Vec<CallableSource>> {
        let mut out = Vec::new();
        for table in tables {
            let table = normalize_table_name(table);
            let sql = format!(
                "SELECT trigger_name, trigger_body FROM all_triggers
                 WHERE owner = USER AND table_name = '{table}'"
            );
            let cursor = self
                .conn
                .query(&sql, &[])
                .map_err(|e| Error::Oracle(e.to_string()))?;
            for row in cursor.flatten() {
                let name: String = row.get(0).unwrap_or_default();
                let body: String = row.get(1).unwrap_or_default();
                out.push(CallableSource {
                    schema: String::new(),
                    name,
                    wrapped: crate::source::is_wrapped_source(&body),
                    language: "PL/SQL".into(),
                    source: body,
                });
            }
        }
        Ok(out)
    }

    fn routine_language(&mut self, _routine: &Routine) -> Result<String> {
        Ok("PL/SQL".into())
    }
}

fn packaged_kind(conn: &Connection, owner: &str, package: &str, name: &str) -> Result<RoutineKind> {
    let sql = format!(
        "SELECT COUNT(*) FROM all_arguments
         WHERE owner = '{owner}' AND package_name = '{package}' AND object_name = '{name}'
           AND position = 0 AND data_level = 0"
    );
    let row = conn
        .query_row(&sql, &[])
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let n: i64 = row.get(0).unwrap_or(0);
    Ok(if n > 0 {
        RoutineKind::Function
    } else {
        RoutineKind::Procedure
    })
}

fn load_args(
    conn: &Connection,
    owner: &str,
    package: Option<&str>,
    name: &str,
) -> Result<(Vec<Parameter>, Option<String>)> {
    let sql = if let Some(pkg) = package {
        format!(
            "SELECT argument_name, position, in_out, data_type, data_length, data_precision, data_scale, defaulted, default_value
             FROM all_arguments
             WHERE owner = '{owner}' AND package_name = '{pkg}' AND object_name = '{name}'
             AND data_level = 0
             ORDER BY position"
        )
    } else {
        format!(
            "SELECT argument_name, position, in_out, data_type, data_length, data_precision, data_scale, defaulted, default_value
             FROM all_arguments
             WHERE owner = '{owner}' AND package_name IS NULL AND object_name = '{name}'
             AND data_level = 0
             ORDER BY position"
        )
    };
    let cursor = match conn.query(&sql, &[]) {
        Ok(cursor) => cursor,
        Err(_) => {
            let fallback = if let Some(pkg) = package {
                format!(
                    "SELECT argument_name, position, in_out, data_type, data_length, data_precision, data_scale
                     FROM all_arguments
                     WHERE owner = '{owner}' AND package_name = '{pkg}' AND object_name = '{name}'
                     AND data_level = 0
                     ORDER BY position"
                )
            } else {
                format!(
                    "SELECT argument_name, position, in_out, data_type, data_length, data_precision, data_scale
                     FROM all_arguments
                     WHERE owner = '{owner}' AND package_name IS NULL AND object_name = '{name}'
                     AND data_level = 0
                     ORDER BY position"
                )
            };
            conn.query(&fallback, &[])
                .map_err(|e| Error::Oracle(e.to_string()))?
        }
    };
    let mut params = Vec::new();
    let mut return_type = None;
    for row_result in cursor {
        let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
        let argument_name: Option<String> = row.get(0).ok();
        let position: i32 = row.get(1).unwrap_or(0);
        let in_out: String = row.get(2).unwrap_or_else(|_| "IN".into());
        let data_type: String = row.get(3).unwrap_or_else(|_| "VARCHAR2".into());
        if position == 0 {
            return_type = Some(data_type);
            continue;
        }
        let mode = match in_out.to_ascii_uppercase().as_str() {
            "OUT" => ParamMode::Out,
            "IN/OUT" => ParamMode::InOut,
            _ => ParamMode::In,
        };
        params.push(Parameter {
            name: argument_name.unwrap_or_else(|| format!("P{position}")),
            position,
            mode,
            data_type,
            data_length: row.get(4).ok(),
            precision: row.get(5).ok(),
            scale: row.get(6).ok(),
            default_value: {
                let defaulted: String = row.get(7).unwrap_or_default();
                if defaulted.eq_ignore_ascii_case("Y") {
                    row.get::<String>(8).ok().filter(|s| !s.trim().is_empty())
                } else {
                    None
                }
            },
        });
    }
    Ok((params, return_type))
}

fn load_source(conn: &Connection, owner: &str, name: &str) -> Result<String> {
    let sql = format!(
        "SELECT text FROM all_source WHERE owner = '{owner}' AND name = '{name}' ORDER BY type, line"
    );
    let cursor = conn
        .query(&sql, &[])
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let mut src = String::new();
    for row_result in cursor {
        let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
        let text: String = row.get(0).unwrap_or_default();
        src.push_str(&text);
    }
    Ok(src)
}

fn execute_oracle(
    conn: &Connection,
    session_user: &str,
    routine: &Routine,
    args: &CallArgs,
    max_cursor_rows: usize,
) -> Result<CallOutcome> {
    let mut binds: Vec<OracleBind> = Vec::new();
    let mut placeholders = Vec::new();
    let mut idx = 1;
    let is_fn = routine.kind == RoutineKind::Function;
    if is_fn {
        placeholders.push(format!(":{idx}"));
        binds.push(OracleBind::Out(out_type_for_return(routine)));
        idx += 1;
    }
    for p in &routine.parameters {
        placeholders.push(format!(":{idx}"));
        match p.mode {
            ParamMode::In => binds.push(OracleBind::In(value_to_oracle(
                args.values
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&p.name))
                    .map(|(_, v)| v)
                    .unwrap_or(&Value::Null),
            ))),
            ParamMode::Out | ParamMode::InOut => {
                if p.data_type.to_ascii_uppercase().contains("CURSOR")
                    || p.data_type.to_ascii_uppercase().contains("REF")
                {
                    binds.push(OracleBind::Cursor);
                } else if matches!(p.mode, ParamMode::InOut) {
                    binds.push(OracleBind::In(value_to_oracle(
                        args.values
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(&p.name))
                            .map(|(_, v)| v)
                            .unwrap_or(&Value::Null),
                    )));
                } else {
                    binds.push(OracleBind::Out(oracle_db_type(&p.data_type)));
                }
            }
        }
        idx += 1;
    }
    let qname = oracle_call_target(routine, session_user);
    let sql = if is_fn {
        format!(
            "BEGIN {} := {}({}); END;",
            placeholders[0],
            qname,
            placeholders[1..].join(", ")
        )
    } else {
        format!("BEGIN {}({}); END;", qname, placeholders.join(", "))
    };

    let bind_refs: Vec<&dyn oracledb::ToDbValue> = binds.iter().map(|b| b.as_bind()).collect();
    match conn.execute(&sql, &bind_refs) {
        Ok(mut result) => {
            let mut outcome = CallOutcome::ok();
            let mut out_row = result.out_bind_data();
            let mut out_i = 0usize;
            if is_fn {
                outcome.return_value = Some(read_typed_out(
                    &mut out_row,
                    out_i,
                    routine.return_type.as_deref(),
                ));
                out_i += 1;
            }
            for p in &routine.parameters {
                match p.mode {
                    ParamMode::In => {}
                    ParamMode::Out | ParamMode::InOut => {
                        if p.data_type.to_ascii_uppercase().contains("CURSOR")
                            || p.data_type.to_ascii_uppercase().contains("REF")
                        {
                            match out_row.take::<oracledb::Cursor>(out_i) {
                                Ok(cursor) => {
                                    let rows = cursor_to_rows(cursor, max_cursor_rows);
                                    outcome.cursors.insert(p.name.clone(), rows.clone());
                                    outcome
                                        .out_params
                                        .insert(p.name.clone(), Value::Cursor(rows));
                                }
                                Err(_) => {
                                    outcome.out_params.insert(p.name.clone(), Value::Null);
                                }
                            }
                        } else {
                            let v = read_typed_out(&mut out_row, out_i, Some(&p.data_type));
                            outcome.out_params.insert(p.name.clone(), v);
                        }
                        out_i += 1;
                    }
                }
            }
            Ok(outcome)
        }
        Err(e) => {
            let mut outcome = CallOutcome::ok();
            let code = e
                .db_error_code()
                .map(|c| format!("ORA-{c:05}"))
                .unwrap_or_else(|| "ORA-ERROR".into());
            outcome.exception = Some(oracle_exception(code, e.to_string()));
            Ok(outcome)
        }
    }
}

enum OracleBind {
    In(OracleOwned),
    Out(&'static oracledb::DbType),
    Cursor,
}

enum OracleOwned {
    Null,
    Text(String),
}

impl OracleBind {
    fn as_bind(&self) -> &dyn oracledb::ToDbValue {
        match self {
            OracleBind::In(OracleOwned::Null) => &None::<String>,
            OracleBind::In(OracleOwned::Text(v)) => v,
            OracleBind::Out(t) => t,
            OracleBind::Cursor => &oracledb::DB_TYPE_CURSOR,
        }
    }
}

fn value_to_oracle(v: &Value) -> OracleOwned {
    match v {
        Value::Null => OracleOwned::Null,
        Value::Integer(i) => OracleOwned::Text(i.to_string()),
        Value::Bool(b) => OracleOwned::Text(if *b { "1".into() } else { "0".into() }),
        // Bind every scalar as text through :n placeholders. rust-oracledb
        // 26.0.0-beta.7 can stall on mixed native NUMBER/OUT binds; Oracle
        // coerces the text form without rounding exact decimals through f64.
        Value::Number(n)
        | Value::Text(n)
        | Value::Date(n)
        | Value::Timestamp(n)
        | Value::Uuid(n) => OracleOwned::Text(n.clone()),
        Value::Float(f) => OracleOwned::Text(f.to_string()),
        other => OracleOwned::Text(other.display().trim_matches('"').to_string()),
    }
}

fn oracle_db_type(ty: &str) -> &'static oracledb::DbType {
    let t = ty.to_ascii_uppercase();
    if t.contains("CURSOR") {
        oracledb::DB_TYPE_CURSOR
    } else if t.contains("CHAR") || t.contains("CLOB") {
        oracledb::DB_TYPE_VARCHAR
    } else if t.contains("TIMESTAMP") {
        oracledb::DB_TYPE_TIMESTAMP
    } else if t.contains("DATE") {
        oracledb::DB_TYPE_DATE
    } else if t.contains("RAW") || t.contains("BLOB") {
        oracledb::DB_TYPE_RAW
    } else {
        oracledb::DB_TYPE_NUMBER
    }
}

fn out_type_for_return(routine: &Routine) -> &'static oracledb::DbType {
    match routine.return_type.as_deref() {
        Some(ty) => oracle_db_type(ty),
        None => oracledb::DB_TYPE_VARCHAR,
    }
}

fn read_typed_out(row: &mut oracledb::Row, idx: usize, data_type: Option<&str>) -> Value {
    if let Ok(v) = row.get::<Option<String>>(idx) {
        return coerce_typed_text(v.as_deref(), data_type);
    }
    if let Ok(v) = row.get::<Option<oracledb::OracleNumber>>(idx) {
        return match v {
            Some(n) => coerce_typed_text(Some(&n.to_string()), data_type.or(Some("NUMBER"))),
            None => Value::Null,
        };
    }
    if let Ok(v) = row.get::<Option<i64>>(idx) {
        return match v {
            Some(n) => coerce_typed_text(Some(&n.to_string()), data_type.or(Some("NUMBER"))),
            None => Value::Null,
        };
    }
    if let Ok(v) = row.get::<Option<oracledb::OracleTimestamp>>(idx) {
        return match v {
            Some(ts) => coerce_typed_text(Some(&ts.to_string()), data_type.or(Some("TIMESTAMP"))),
            None => Value::Null,
        };
    }
    Value::Null
}

fn cursor_to_rows(cursor: oracledb::Cursor, max_rows: usize) -> Vec<RowMap> {
    let mut rows = Vec::new();
    for row_result in cursor {
        if rows.len() >= max_rows {
            break;
        }
        if let Ok(row) = row_result {
            rows.push(oracle_row_to_map(&row));
        }
    }
    rows
}

fn fetch_rows(conn: &Connection, sql: &str, max_rows: Option<usize>) -> Result<Vec<RowMap>> {
    let cursor = conn
        .query(sql, &[])
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let mut rows = Vec::new();
    for row_result in cursor {
        if let Some(max) = max_rows {
            if rows.len() >= max {
                break;
            }
        }
        let row = row_result.map_err(|e| Error::Oracle(e.to_string()))?;
        rows.push(oracle_row_to_map(&row));
    }
    Ok(rows)
}

fn oracle_row_to_map(row: &oracledb::Row) -> RowMap {
    let mut map = BTreeMap::new();
    for (i, meta) in row.columns().iter().enumerate() {
        let name = meta.name().to_string();
        map.insert(name, oracle_cell(row, i, meta.db_type().name()));
    }
    map
}

fn oracle_cell(row: &oracledb::Row, idx: usize, db_type: &str) -> Value {
    let ty = db_type.to_ascii_uppercase();
    if ty.contains("RAW") || ty.contains("BLOB") {
        if let Ok(v) = row.get::<Option<Vec<u8>>>(idx) {
            return v
                .map(|b| Value::Bytes(hex::encode(b)))
                .unwrap_or(Value::Null);
        }
    }
    if let Ok(v) = row.get::<Option<String>>(idx) {
        return coerce_typed_text(v.as_deref(), Some(db_type));
    }
    if let Ok(v) = row.get::<Option<oracledb::OracleNumber>>(idx) {
        return match v {
            Some(n) => coerce_typed_text(Some(&n.to_string()), Some("NUMBER")),
            None => Value::Null,
        };
    }
    if let Ok(v) = row.get::<Option<oracledb::OracleTimestamp>>(idx) {
        return match v {
            Some(ts) => coerce_typed_text(Some(&ts.to_string()), Some(db_type)),
            None => Value::Null,
        };
    }
    Value::Null
}

/// Build the Oracle call target.
///
/// When the session is already in the routine's schema, the schema prefix is
/// omitted. Oracle resolves `FOO.FOO.BAR`, quoted or not, as package `FOO`
/// member `FOO` whenever a package named `FOO` is visible, which raises
/// PLS-00302 if the schema and package share a name. Cross-schema calls keep
/// the schema qualifier.
pub fn oracle_call_target(routine: &Routine, session_user: &str) -> String {
    let quote = |part: &str| format!("\"{}\"", part.replace('"', "\"\""));
    let in_schema = routine.schema.is_empty() || routine.schema.eq_ignore_ascii_case(session_user);
    match (&routine.package, in_schema) {
        (Some(pkg), true) => format!("{}.{}", quote(pkg), quote(&routine.name)),
        (Some(pkg), false) => format!(
            "{}.{}.{}",
            quote(&routine.schema),
            quote(pkg),
            quote(&routine.name)
        ),
        (None, true) => quote(&routine.name),
        (None, false) => format!("{}.{}", quote(&routine.schema), quote(&routine.name)),
    }
}

fn sanitize_ident(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$' || *c == '#' || *c == '.')
        .collect()
}

/// Collection fallback: when native collection binds fail, serialize through JSON.
#[allow(dead_code)]
pub fn collection_json_fallback_sql(type_name: &str) -> String {
    format!("SELECT json_serialize({type_name} RETURNING CLOB) FROM dual")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RoutineKind;

    fn routine(schema: &str, package: Option<&str>, name: &str) -> Routine {
        Routine {
            schema: schema.into(),
            package: package.map(str::to_string),
            name: name.into(),
            kind: RoutineKind::Function,
            parameters: vec![],
            source: String::new(),
            dialect: Dialect::Oracle,
            return_type: Some("NUMBER".into()),
        }
    }

    #[test]
    fn same_name_schema_and_package_omit_the_schema_in_session() {
        let target = oracle_call_target(
            &routine("MATH_UTIL_PKG", Some("MATH_UTIL_PKG"), "SAFEDIV"),
            "math_util_pkg",
        );
        assert_eq!(target, "\"MATH_UTIL_PKG\".\"SAFEDIV\"");
    }

    #[test]
    fn cross_schema_package_calls_stay_qualified() {
        let target = oracle_call_target(&routine("HR", Some("PAYROLL"), "NET_PAY"), "APP");
        assert_eq!(target, "\"HR\".\"PAYROLL\".\"NET_PAY\"");
        let standalone = oracle_call_target(&routine("HR", None, "SECURE_DML"), "APP");
        assert_eq!(standalone, "\"HR\".\"SECURE_DML\"");
        let local = oracle_call_target(&routine("HR", None, "SECURE_DML"), "HR");
        assert_eq!(local, "\"SECURE_DML\"");
    }
}
