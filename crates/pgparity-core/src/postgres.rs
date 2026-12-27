//! Native PostgreSQL adapter using the `postgres` crate (tokio-postgres core).
//! Exercised against community PostgreSQL in this repository. Other PostgreSQL
//! distributions have not been verified here.

use crate::driver::{referenced_tables, CallableSource, Engine, ForeignKey};
use crate::error::{Error, Result};
use crate::exceptions::postgres_exception;
use crate::names::normalize_table_name;
use crate::tls::{apply_sslmode, make_tls_connector, resolve_rootcert, resolve_sslmode, PgSslMode};
use crate::types::{
    CallArgs, CallOutcome, Dialect, ParamMode, Parameter, Routine, RoutineKind, RowMap,
    TableSnapshot, Value,
};
use crate::typing::coerce_typed_text;
use postgres::types::{FromSql, IsNull, ToSql, Type};
use postgres::{Client, NoTls, Row, SimpleQueryMessage};
use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::path::Path;

pub struct PostgresEngine {
    client: Client,
    in_tx: bool,
    schema: String,
}

impl PostgresEngine {
    pub fn connect(url: &str, schema: Option<&str>) -> Result<Self> {
        Self::connect_tls(url, schema, None, None)
    }

    pub fn connect_tls(
        url: &str,
        schema: Option<&str>,
        sslmode: Option<&str>,
        sslrootcert: Option<&Path>,
    ) -> Result<Self> {
        let mode = resolve_sslmode(url, sslmode)?;
        let root = resolve_rootcert(url, sslrootcert);
        let mut client = connect_client(url, mode, root.as_deref())?;
        let schema = schema.unwrap_or("public").to_string();
        let search_path = format!(
            "SET search_path TO {}, public",
            quote_ident(&schema.to_ascii_lowercase())
        );
        client
            .batch_execute(&search_path)
            .map_err(|e| Error::Postgres(e.to_string()))?;
        Ok(Self {
            client,
            in_tx: false,
            schema,
        })
    }
}

fn connect_client(url: &str, mode: PgSslMode, rootcert: Option<&str>) -> Result<Client> {
    let mut config: postgres::Config = url
        .parse()
        .map_err(|e: postgres::Error| Error::Postgres(e.to_string()))?;
    apply_sslmode(&mut config, mode);
    match mode {
        PgSslMode::Disable => config
            .connect(NoTls)
            .map_err(|e| Error::Postgres(e.to_string())),
        PgSslMode::Prefer => {
            let tls = make_tls_connector(mode, rootcert)?;
            match config.connect(tls) {
                Ok(client) => Ok(client),
                Err(_) => {
                    let mut fallback: postgres::Config = url
                        .parse()
                        .map_err(|e: postgres::Error| Error::Postgres(e.to_string()))?;
                    apply_sslmode(&mut fallback, PgSslMode::Disable);
                    fallback
                        .connect(NoTls)
                        .map_err(|e| Error::Postgres(e.to_string()))
                }
            }
        }
        PgSslMode::Require | PgSslMode::VerifyCa | PgSslMode::VerifyFull => {
            let tls = make_tls_connector(mode, rootcert)?;
            config
                .connect(tls)
                .map_err(|e| Error::Postgres(e.to_string()))
        }
    }
}

impl Engine for PostgresEngine {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn discover(&mut self, schema: Option<&str>) -> Result<Vec<Routine>> {
        let rows = if let Some(schema_filter) = schema {
            self.client
                .query(
                    "SELECT n.nspname, p.proname, p.prokind,
                            pg_get_function_identity_arguments(p.oid) AS args,
                            COALESCE(pg_get_functiondef(p.oid), '') AS src,
                            pg_catalog.format_type(p.prorettype, NULL) AS return_type
                     FROM pg_proc p
                     JOIN pg_namespace n ON n.oid = p.pronamespace
                     WHERE n.nspname = $1
                       AND p.prokind IN ('f', 'p')
                     ORDER BY n.nspname, p.proname",
                    &[&schema_filter],
                )
                .map_err(|e| Error::Postgres(e.to_string()))?
        } else {
            self.client
                .query(
                    "SELECT n.nspname, p.proname, p.prokind,
                            pg_get_function_identity_arguments(p.oid) AS args,
                            COALESCE(pg_get_functiondef(p.oid), '') AS src,
                            pg_catalog.format_type(p.prorettype, NULL) AS return_type
                     FROM pg_proc p
                     JOIN pg_namespace n ON n.oid = p.pronamespace
                     WHERE n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast')
                       AND p.prokind IN ('f', 'p')
                     ORDER BY n.nspname, p.proname",
                    &[],
                )
                .map_err(|e| Error::Postgres(e.to_string()))?
        };
        let mut routines = Vec::new();
        for row in rows {
            let nsp: String = row.get(0);
            let name: String = row.get(1);
            let kind: i8 = row.get(2);
            let src: String = row.get(4);
            let return_type: Option<String> = row.get(5);
            let parameters = load_pg_params(&mut self.client, &nsp, &name)?;
            routines.push(Routine {
                schema: nsp,
                package: None,
                name,
                kind: if kind == b'p' as i8 {
                    RoutineKind::Procedure
                } else {
                    RoutineKind::Function
                },
                parameters,
                source: src,
                dialect: Dialect::Postgres,
                return_type,
            });
        }
        Ok(routines)
    }

    fn sample_rows(&mut self, table: &str, limit: usize) -> Result<Vec<RowMap>> {
        let sql = format!(
            "SELECT * FROM {} LIMIT {}",
            qualify_table(&self.schema, table),
            limit
        );
        snapshot_query(&mut self.client, &sql)
    }

    fn list_tables(&mut self, schema: Option<&str>) -> Result<Vec<String>> {
        let schema = schema.unwrap_or("public");
        let rows = self
            .client
            .query(
                "SELECT tablename FROM pg_tables WHERE schemaname = $1 ORDER BY tablename",
                &[&schema],
            )
            .map_err(|e| Error::Postgres(e.to_string()))?;
        Ok(rows.iter().map(|r| r.get::<_, String>(0)).collect())
    }

    fn begin(&mut self) -> Result<()> {
        if !self.in_tx {
            self.client
                .batch_execute("BEGIN")
                .map_err(|e| Error::Postgres(e.to_string()))?;
            self.in_tx = true;
        }
        if self
            .client
            .batch_execute("SAVEPOINT pgparity_case")
            .is_err()
        {
            let _ = self.client.batch_execute("ROLLBACK");
            self.client
                .batch_execute("BEGIN; SAVEPOINT pgparity_case")
                .map_err(|e| Error::Postgres(e.to_string()))?;
            self.in_tx = true;
        }
        Ok(())
    }

    fn execute(
        &mut self,
        routine: &Routine,
        args: &CallArgs,
        max_cursor_rows: usize,
    ) -> Result<CallOutcome> {
        execute_pg(&mut self.client, routine, args, max_cursor_rows)
    }

    fn snapshot(&mut self, tables: &[String]) -> Result<TableSnapshot> {
        let mut snap = TableSnapshot::default();
        for t in tables {
            let key = normalize_table_name(t);
            let sql = format!("SELECT * FROM {}", qualify_table(&self.schema, t));
            let _ = self.client.batch_execute("SAVEPOINT pgparity_snap");
            match snapshot_query(&mut self.client, &sql) {
                Ok(rows) => {
                    let _ = self.client.batch_execute("RELEASE SAVEPOINT pgparity_snap");
                    let pk = self.primary_keys(&key).unwrap_or_default();
                    snap.primary_keys.insert(key.clone(), pk);
                    snap.tables.insert(key, rows);
                }
                Err(e) => {
                    let _ = self
                        .client
                        .batch_execute("ROLLBACK TO SAVEPOINT pgparity_snap");
                    return Err(e);
                }
            }
        }
        Ok(snap)
    }

    fn rollback(&mut self) -> Result<()> {
        let result = self
            .client
            .batch_execute("ROLLBACK")
            .map_err(|e| Error::Postgres(e.to_string()));
        self.in_tx = false;
        result
    }

    fn primary_keys(&mut self, table: &str) -> Result<Vec<String>> {
        let rel = normalize_table_name(table).to_ascii_lowercase();
        let schema = self.schema.to_ascii_lowercase();
        let rows = self
            .client
            .query(
                "SELECT a.attname
                 FROM pg_index i
                 JOIN pg_class c ON c.oid = i.indrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 JOIN pg_attribute a
                   ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey)
                 WHERE i.indisprimary
                   AND n.nspname = $1
                   AND c.relname = $2
                 ORDER BY array_position(i.indkey, a.attnum)",
                &[&schema, &rel],
            )
            .map_err(|e| Error::Postgres(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| r.get::<_, String>(0).to_ascii_uppercase())
            .collect())
    }

    fn trigger_target_tables(&mut self, tables: &[String]) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let schema = self.schema.to_ascii_lowercase();
        for table in tables {
            let rel = normalize_table_name(table).to_ascii_lowercase();
            let defs = self
                .client
                .query(
                    "SELECT pg_get_functiondef(t.tgfoid)
                     FROM pg_trigger t
                     JOIN pg_class c ON c.oid = t.tgrelid
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     WHERE NOT t.tgisinternal
                       AND n.nspname = $1
                       AND c.relname = $2",
                    &[&schema, &rel],
                )
                .unwrap_or_default();
            for row in defs {
                let src: String = row.get(0);
                found.extend(referenced_tables(&src));
            }
            let deps = self
                .client
                .query(
                    "SELECT DISTINCT c2.relname
                     FROM pg_trigger t
                     JOIN pg_class c ON c.oid = t.tgrelid
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     JOIN pg_proc p ON p.oid = t.tgfoid
                     JOIN pg_depend d ON d.objid = p.oid
                     JOIN pg_class c2 ON c2.oid = d.refobjid
                     WHERE NOT t.tgisinternal
                       AND n.nspname = $1
                       AND c.relname = $2
                       AND c2.relkind = 'r'
                       AND c2.oid <> c.oid",
                    &[&schema, &rel],
                )
                .unwrap_or_default();
            for row in deps {
                found.push(normalize_table_name(&row.get::<_, String>(0)));
            }
        }
        found.retain(|t| t != "DUAL");
        found.sort();
        found.dedup();
        Ok(found)
    }

    fn check_constraints(&mut self, table: &str) -> Result<Vec<String>> {
        let rel = normalize_table_name(table).to_ascii_lowercase();
        let schema = self.schema.to_ascii_lowercase();
        let rows = self
            .client
            .query(
                "SELECT pg_get_constraintdef(c.oid)
                 FROM pg_constraint c
                 JOIN pg_class t ON t.oid = c.conrelid
                 JOIN pg_namespace n ON n.oid = t.relnamespace
                 WHERE c.contype = 'c' AND n.nspname = $1 AND t.relname = $2",
                &[&schema, &rel],
            )
            .map_err(|e| Error::Postgres(e.to_string()))?;
        Ok(rows.iter().map(|r| r.get::<_, String>(0)).collect())
    }

    fn foreign_keys(&mut self, table: &str) -> Result<Vec<ForeignKey>> {
        let rel = normalize_table_name(table).to_ascii_lowercase();
        let schema = self.schema.to_ascii_lowercase();
        let rows = self
            .client
            .query(
                "SELECT att.attname, ref.relname, ratt.attname
                 FROM pg_constraint c
                 JOIN pg_class t ON t.oid = c.conrelid
                 JOIN pg_namespace n ON n.oid = t.relnamespace
                 JOIN pg_class ref ON ref.oid = c.confrelid
                 JOIN unnest(c.conkey) WITH ORDINALITY AS ck(attnum, ord) ON true
                 JOIN unnest(c.confkey) WITH ORDINALITY AS fk(attnum, ord) ON fk.ord = ck.ord
                 JOIN pg_attribute att ON att.attrelid = t.oid AND att.attnum = ck.attnum
                 JOIN pg_attribute ratt ON ratt.attrelid = ref.oid AND ratt.attnum = fk.attnum
                 WHERE c.contype = 'f' AND n.nspname = $1 AND t.relname = $2",
                &[&schema, &rel],
            )
            .map_err(|e| Error::Postgres(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| ForeignKey {
                column: r.get::<_, String>(0),
                ref_table: normalize_table_name(&r.get::<_, String>(1)),
                ref_column: r.get::<_, String>(2),
            })
            .collect())
    }

    fn callable_dependencies(&mut self, routine: &Routine) -> Result<Vec<String>> {
        let schema = routine.schema.to_ascii_lowercase();
        let name = routine.name.to_ascii_lowercase();
        let rows = self
            .client
            .query(
                "SELECT DISTINCT p2.proname
                 FROM pg_proc p
                 JOIN pg_namespace n ON n.oid = p.pronamespace
                 JOIN pg_depend d ON d.objid = p.oid
                 JOIN pg_proc p2 ON p2.oid = d.refobjid
                 JOIN pg_namespace n2 ON n2.oid = p2.pronamespace
                 WHERE n.nspname = $1 AND p.proname = $2
                   AND n2.nspname = $1
                   AND p2.oid <> p.oid",
                &[&schema, &name],
            )
            .unwrap_or_default();
        let mut out: Vec<String> = rows.iter().map(|r| r.get::<_, String>(0)).collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn fetch_callable(&mut self, schema: &str, name: &str) -> Result<Option<CallableSource>> {
        let schema = if schema.is_empty() {
            self.schema.to_ascii_lowercase()
        } else {
            schema.to_ascii_lowercase()
        };
        let bare = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
        let rows = self
            .client
            .query(
                "SELECT n.nspname, p.proname,
                        COALESCE(pg_get_functiondef(p.oid), p.prosrc, '') AS src,
                        l.lanname
                 FROM pg_proc p
                 JOIN pg_namespace n ON n.oid = p.pronamespace
                 JOIN pg_language l ON l.oid = p.prolang
                 WHERE n.nspname = $1 AND p.proname = $2
                 LIMIT 1",
                &[&schema, &bare],
            )
            .map_err(|e| Error::Postgres(e.to_string()))?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let src: String = row.get(2);
        Ok(Some(CallableSource {
            schema: row.get(0),
            name: row.get(1),
            wrapped: false,
            language: row.get(3),
            source: src,
        }))
    }

    fn trigger_sources(&mut self, tables: &[String]) -> Result<Vec<CallableSource>> {
        let mut out = Vec::new();
        let schema = self.schema.to_ascii_lowercase();
        for table in tables {
            let rel = normalize_table_name(table).to_ascii_lowercase();
            let rows = self
                .client
                .query(
                    "SELECT t.tgname, pg_get_functiondef(t.tgfoid), l.lanname, p.proname
                     FROM pg_trigger t
                     JOIN pg_class c ON c.oid = t.tgrelid
                     JOIN pg_namespace n ON n.oid = c.relnamespace
                     JOIN pg_proc p ON p.oid = t.tgfoid
                     JOIN pg_language l ON l.oid = p.prolang
                     WHERE NOT t.tgisinternal
                       AND n.nspname = $1
                       AND c.relname = $2",
                    &[&schema, &rel],
                )
                .map_err(|e| Error::Postgres(e.to_string()))?;
            for row in rows {
                out.push(CallableSource {
                    schema: schema.clone(),
                    name: row.get::<_, String>(0),
                    source: row.get::<_, String>(1),
                    language: row.get::<_, String>(2),
                    wrapped: false,
                });
            }
        }
        Ok(out)
    }

    fn routine_language(&mut self, routine: &Routine) -> Result<String> {
        Ok(self
            .fetch_callable(&routine.schema, &routine.name)?
            .map(|c| c.language)
            .unwrap_or_else(|| "plpgsql".into()))
    }
}

fn snapshot_query(client: &mut Client, sql: &str) -> Result<Vec<RowMap>> {
    let stmt = client
        .prepare(sql)
        .map_err(|e| Error::Postgres(e.to_string()))?;
    let columns: Vec<(String, String)> = stmt
        .columns()
        .iter()
        .map(|c| (c.name().to_string(), c.type_().name().to_string()))
        .collect();
    let messages = client
        .simple_query(sql)
        .map_err(|e| Error::Postgres(e.to_string()))?;
    let mut rows = Vec::new();
    for msg in messages {
        if let SimpleQueryMessage::Row(row) = msg {
            let mut map = BTreeMap::new();
            for (i, (name, ty)) in columns.iter().enumerate() {
                map.insert(
                    name.to_ascii_uppercase(),
                    coerce_typed_text(row.get(i), Some(ty)),
                );
            }
            rows.push(map);
        }
    }
    Ok(rows)
}

fn load_pg_params(client: &mut Client, schema: &str, name: &str) -> Result<Vec<Parameter>> {
    let rows = client
        .query(
            "SELECT p.parameter_name, p.ordinal_position, p.parameter_mode, p.data_type,
                    p.character_maximum_length, p.numeric_precision, p.numeric_scale,
                    p.parameter_default
             FROM information_schema.parameters p
             JOIN information_schema.routines r
               ON r.specific_name = p.specific_name
              AND r.specific_schema = p.specific_schema
             WHERE r.routine_schema = $1 AND r.routine_name = $2
             ORDER BY p.ordinal_position",
            &[&schema, &name],
        )
        .unwrap_or_default();
    let mut params = Vec::new();
    for row in rows {
        let pname: Option<String> = row.get(0);
        let pos: i32 = row.get(1);
        let mode: String = row.get(2);
        let ty: String = row.get(3);
        params.push(Parameter {
            name: pname.unwrap_or_else(|| format!("p{pos}")),
            position: pos,
            mode: match mode.to_ascii_uppercase().as_str() {
                "OUT" => ParamMode::Out,
                "INOUT" => ParamMode::InOut,
                _ => ParamMode::In,
            },
            data_type: ty,
            data_length: row.get(4),
            precision: row.get(5),
            scale: row.get(6),
            default_value: row
                .get::<_, Option<String>>(7)
                .filter(|s| !s.trim().is_empty()),
        });
    }
    Ok(params)
}

fn execute_pg(
    client: &mut Client,
    routine: &Routine,
    args: &CallArgs,
    max_cursor_rows: usize,
) -> Result<CallOutcome> {
    let in_params: Vec<&Parameter> = routine
        .parameters
        .iter()
        .filter(|p| matches!(p.mode, ParamMode::In | ParamMode::InOut))
        .collect();
    let mut binds: Vec<PgBind> = Vec::new();
    let mut placeholders = Vec::new();
    for (i, p) in in_params.iter().enumerate() {
        let v = args
            .values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&p.name))
            .map(|(_, v)| v)
            .unwrap_or(&Value::Null);
        binds.push(PgBind::from_value(v, &p.data_type));
        placeholders.push(typed_placeholder(i + 1, &p.data_type));
    }
    let qname = format!(
        "{}.{}",
        quote_ident(&routine.schema),
        quote_ident(&routine.name)
    );
    let sql = if routine.kind == RoutineKind::Procedure {
        format!("CALL {qname}({})", placeholders.join(", "))
    } else {
        format!("SELECT * FROM {qname}({})", placeholders.join(", "))
    };
    let bind_refs: Vec<&(dyn ToSql + Sync)> = binds.iter().map(|b| b.as_tosql()).collect();

    match client.query(&sql, &bind_refs) {
        Ok(rows) => {
            let mut outcome = CallOutcome::ok();
            if routine.kind == RoutineKind::Function {
                if is_table_function(routine) || rows.first().map(|r| r.len() > 1).unwrap_or(false)
                {
                    let mapped: Vec<RowMap> = rows
                        .iter()
                        .take(max_cursor_rows)
                        .map(|r| typed_query_row(r, routine))
                        .collect();
                    outcome.cursors.insert("result".into(), mapped);
                } else if rows.len() == 1 && rows[0].len() == 1 {
                    let raw = cell_text(&rows[0], 0);
                    outcome.return_value = Some(coerce_typed_text(
                        raw.as_deref(),
                        routine.return_type.as_deref(),
                    ));
                } else if rows.is_empty() {
                    outcome.return_value = Some(Value::Null);
                } else {
                    let mapped: Vec<RowMap> = rows
                        .iter()
                        .take(max_cursor_rows)
                        .map(|r| typed_query_row(r, routine))
                        .collect();
                    outcome.cursors.insert("result".into(), mapped);
                }
            } else if let Some(row) = rows.first() {
                for (i, col) in row.columns().iter().enumerate() {
                    let name = col.name();
                    let ty = routine
                        .parameters
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(name))
                        .map(|p| p.data_type.as_str());
                    outcome.out_params.insert(
                        name.to_string(),
                        coerce_typed_text(cell_text(row, i).as_deref(), ty),
                    );
                }
            }
            let cursor_names: Vec<String> = outcome
                .out_params
                .iter()
                .filter_map(|(k, v)| match v {
                    Value::Text(s)
                        if s.starts_with("<unnamed portal")
                            || k.to_ascii_lowercase().contains("cursor") =>
                    {
                        Some(s.clone())
                    }
                    _ => None,
                })
                .collect();
            for cname in cursor_names {
                let fetch = format!("FETCH ALL FROM \"{}\"", cname.replace('"', ""));
                if let Ok(crows) = client.query(&fetch, &[]) {
                    let mapped: Vec<RowMap> = crows
                        .iter()
                        .take(max_cursor_rows)
                        .map(query_row_to_map)
                        .collect();
                    outcome.cursors.insert("P_CURSOR".into(), mapped);
                }
            }
            Ok(outcome)
        }
        Err(e) => {
            if client
                .batch_execute("ROLLBACK TO SAVEPOINT pgparity_case")
                .is_err()
            {
                let _ = client.batch_execute("ROLLBACK");
                let _ = client.batch_execute("BEGIN; SAVEPOINT pgparity_case");
            }
            let mut outcome = CallOutcome::ok();
            let sqlstate = e
                .code()
                .map(|c| c.code().to_string())
                .unwrap_or_else(|| "XX000".into());
            let message = e
                .as_db_error()
                .map(|d| d.message().to_string())
                .unwrap_or_else(|| e.to_string());
            outcome.exception = Some(postgres_exception(sqlstate, message));
            Ok(outcome)
        }
    }
}

/// Bind every argument as text, then cast in SQL. The `postgres` crate
/// serializes `String` as `text`; a bare `$n::numeric` makes the server expect
/// a binary numeric bind and fails with `error serializing parameter`.
pub fn typed_placeholder(idx: usize, data_type: &str) -> String {
    let t = data_type.to_ascii_lowercase();
    let cast = if t.contains("uuid") {
        "uuid"
    } else if t.contains("bool") {
        "boolean"
    } else if t.contains("timestamp") {
        "timestamp"
    } else if t == "date" || t.ends_with(".date") {
        "date"
    } else if t.contains("bytea") {
        "bytea"
    } else if crate::typing::is_integer_type(&t) {
        "bigint"
    } else if crate::typing::is_numeric_type(&t) || t.contains("numeric") || t.contains("decimal") {
        "numeric"
    } else if t.contains("float") || t.contains("double") || t.contains("real") {
        "double precision"
    } else {
        "text"
    };
    if cast == "text" {
        format!("${idx}::text")
    } else {
        format!("${idx}::text::{cast}")
    }
}

#[derive(Debug)]
enum PgBind {
    NullText,
    Text(String),
}

impl PgBind {
    fn from_value(v: &Value, _data_type: &str) -> Self {
        match v {
            Value::Null => PgBind::NullText,
            Value::Bool(b) => PgBind::Text(if *b { "true".into() } else { "false".into() }),
            Value::Integer(i) => PgBind::Text(i.to_string()),
            Value::Number(n) => PgBind::Text(n.clone()),
            Value::Float(f) => PgBind::Text(f.to_string()),
            Value::Uuid(s)
            | Value::Date(s)
            | Value::Timestamp(s)
            | Value::Text(s)
            | Value::Bytes(s) => PgBind::Text(s.clone()),
            other => PgBind::Text(other.display().trim_matches('"').to_string()),
        }
    }

    fn as_tosql(&self) -> &(dyn ToSql + Sync) {
        match self {
            PgBind::NullText => &None::<String>,
            PgBind::Text(v) => v,
        }
    }
}

fn typed_query_row(row: &Row, routine: &Routine) -> RowMap {
    row.columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let ty = routine
                .parameters
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(col.name()))
                .map(|p| p.data_type.as_str())
                .or(Some(col.type_().name()));
            (
                col.name().to_ascii_uppercase(),
                coerce_typed_text(cell_text(row, i).as_deref(), ty),
            )
        })
        .collect()
}

fn query_row_to_map(row: &Row) -> RowMap {
    row.columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            (
                col.name().to_ascii_uppercase(),
                coerce_typed_text(cell_text(row, i).as_deref(), Some(col.type_().name())),
            )
        })
        .collect()
}

fn cell_text(row: &Row, idx: usize) -> Option<String> {
    if let Ok(v) = row.try_get::<_, Option<AnyText>>(idx) {
        return v.and_then(|t| t.0);
    }
    None
}

#[derive(Debug)]
struct AnyText(Option<String>);

impl<'a> FromSql<'a> for AnyText {
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> std::result::Result<Self, Box<dyn StdError + Sync + Send>> {
        Ok(AnyText(Some(decode_pg_bytes(ty, raw)?)))
    }

    fn from_sql_null(_ty: &Type) -> std::result::Result<Self, Box<dyn StdError + Sync + Send>> {
        Ok(AnyText(None))
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

fn decode_pg_bytes(
    ty: &Type,
    raw: &[u8],
) -> std::result::Result<String, Box<dyn StdError + Sync + Send>> {
    match *ty {
        Type::BOOL => Ok(if raw.first().copied().unwrap_or(0) == 0 {
            "f".into()
        } else {
            "t".into()
        }),
        Type::INT2 => Ok(i16::from_be_bytes(raw.try_into()?).to_string()),
        Type::INT4 => Ok(i32::from_be_bytes(raw.try_into()?).to_string()),
        Type::INT8 => Ok(i64::from_be_bytes(raw.try_into()?).to_string()),
        Type::FLOAT4 => Ok(f32::from_be_bytes(raw.try_into()?).to_string()),
        Type::FLOAT8 => Ok(f64::from_be_bytes(raw.try_into()?).to_string()),
        Type::NUMERIC => decode_numeric(raw),
        Type::BYTEA => Ok(hex::encode(raw)),
        Type::UUID => {
            if raw.len() == 16 {
                let u = uuid::Uuid::from_slice(raw)?;
                Ok(u.to_string())
            } else {
                Ok(String::from_utf8_lossy(raw).into_owned())
            }
        }
        Type::DATE => {
            let days = i32::from_be_bytes(raw.try_into()?);
            let epoch = chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
            Ok((epoch + chrono::Duration::days(days as i64))
                .format("%Y-%m-%d")
                .to_string())
        }
        Type::TIMESTAMP | Type::TIMESTAMPTZ => {
            let micros = i64::from_be_bytes(raw.try_into()?);
            let epoch = chrono::NaiveDate::from_ymd_opt(2000, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap();
            Ok((epoch + chrono::Duration::microseconds(micros))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string())
        }
        _ => Ok(String::from_utf8_lossy(raw).into_owned()),
    }
}

fn decode_numeric(raw: &[u8]) -> std::result::Result<String, Box<dyn StdError + Sync + Send>> {
    if raw.len() < 8 {
        return Err("numeric value too short".into());
    }
    let ndigits = i16::from_be_bytes(raw[0..2].try_into()?) as usize;
    let weight = i16::from_be_bytes(raw[2..4].try_into()?);
    let sign = u16::from_be_bytes(raw[4..6].try_into()?);
    let dscale = u16::from_be_bytes(raw[6..8].try_into()?) as usize;
    if sign == 0xC000 {
        return Ok("NaN".into());
    }
    let mut digits = Vec::new();
    for i in 0..ndigits {
        let off = 8 + i * 2;
        if off + 2 > raw.len() {
            break;
        }
        digits.push(i16::from_be_bytes(raw[off..off + 2].try_into()?));
    }
    let mut int_part = String::new();
    let mut frac_part = String::new();
    if weight >= 0 {
        for i in 0..=weight {
            let d = digits.get(i as usize).copied().unwrap_or(0);
            if int_part.is_empty() {
                int_part.push_str(&d.to_string());
            } else {
                int_part.push_str(&format!("{d:04}"));
            }
        }
        if int_part.is_empty() {
            int_part.push('0');
        }
        for i in (weight + 1)..(weight + 1 + dscale.div_ceil(4) as i16) {
            let d = digits.get(i as usize).copied().unwrap_or(0);
            frac_part.push_str(&format!("{d:04}"));
        }
    } else {
        int_part.push('0');
        for _ in 0..((-weight) - 1) {
            frac_part.push_str("0000");
        }
        for d in &digits {
            frac_part.push_str(&format!("{d:04}"));
        }
    }
    if dscale == 0 {
        frac_part.clear();
    } else if frac_part.len() > dscale {
        frac_part.truncate(dscale);
    } else {
        while frac_part.len() < dscale {
            frac_part.push('0');
        }
    }
    let mut out = if frac_part.is_empty() {
        int_part
    } else {
        format!("{int_part}.{frac_part}")
    };
    if sign == 0x4000 {
        out.insert(0, '-');
    }
    Ok(out)
}

#[allow(dead_code)]
fn _keep_fromsql_null(_: IsNull) {}

fn is_table_function(routine: &Routine) -> bool {
    let src = routine.source.to_ascii_uppercase();
    src.contains("RETURNS TABLE") || src.contains("RETURNS SETOF")
}

fn qualify_table(schema: &str, name: &str) -> String {
    let clean = sanitize_ident(name);
    let bare = clean.rsplit('.').next().unwrap_or(&clean);
    format!(
        "{}.{}",
        quote_ident(&schema.to_ascii_lowercase()),
        quote_ident(&bare.to_ascii_lowercase())
    )
}

fn sanitize_ident(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        .collect()
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
