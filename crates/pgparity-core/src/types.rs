use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dialect {
    Oracle,
    Postgres,
    DemoOracle,
    DemoPostgres,
}

impl Dialect {
    pub fn family(self) -> &'static str {
        match self {
            Dialect::Oracle | Dialect::DemoOracle => "oracle",
            Dialect::Postgres | Dialect::DemoPostgres => "postgres",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ParamMode {
    In,
    Out,
    InOut,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub position: i32,
    pub mode: ParamMode,
    pub data_type: String,
    pub data_length: Option<i32>,
    pub precision: Option<i32>,
    pub scale: Option<i32>,
    #[serde(default)]
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Routine {
    pub schema: String,
    pub package: Option<String>,
    pub name: String,
    pub kind: RoutineKind,
    pub parameters: Vec<Parameter>,
    pub source: String,
    pub dialect: Dialect,
    #[serde(default)]
    pub return_type: Option<String>,
}

impl Routine {
    pub fn qualified_name(&self) -> String {
        match &self.package {
            Some(pkg) => format!("{}.{}.{}", self.schema, pkg, self.name),
            None => format!("{}.{}", self.schema, self.name),
        }
    }

    pub fn pairing_key(&self) -> String {
        match &self.package {
            Some(pkg) => format!("{}_{}", pkg, self.name).to_ascii_lowercase(),
            None => self.name.to_ascii_lowercase(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutineKind {
    Procedure,
    Function,
    Package,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "value")]
pub enum Value {
    Null,
    Bool(bool),
    Integer(i64),
    Number(String),
    Float(f64),
    Text(String),
    Bytes(String),
    Date(String),
    Timestamp(String),
    Uuid(String),
    Json(serde_json::Value),
    Cursor(Vec<RowMap>),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(s)
            | Value::Number(s)
            | Value::Date(s)
            | Value::Timestamp(s)
            | Value::Uuid(s) => Some(s),
            _ => None,
        }
    }

    pub fn display(&self) -> String {
        match self {
            Value::Null => "NULL".into(),
            Value::Bool(v) => v.to_string(),
            Value::Integer(v) => v.to_string(),
            Value::Number(v) => v.clone(),
            Value::Float(v) => v.to_string(),
            Value::Text(v) => format!("{v:?}"),
            Value::Bytes(v) => format!("hex:{v}"),
            Value::Date(v) => v.clone(),
            Value::Timestamp(v) => v.clone(),
            Value::Uuid(v) => v.clone(),
            Value::Json(v) => v.to_string(),
            Value::Cursor(rows) => format!("CURSOR({} rows)", rows.len()),
        }
    }
}

pub type RowMap = BTreeMap<String, Value>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CallArgs {
    pub values: BTreeMap<String, Value>,
    pub trap_tags: Vec<String>,
}

impl CallArgs {
    pub fn new() -> Self {
        Self {
            values: BTreeMap::new(),
            trap_tags: Vec::new(),
        }
    }
}

impl Default for CallArgs {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DbException {
    pub code: String,
    pub sqlstate: Option<String>,
    pub message: String,
    pub mapped_sqlstate: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CallOutcome {
    pub return_value: Option<Value>,
    pub out_params: BTreeMap<String, Value>,
    pub cursors: BTreeMap<String, Vec<RowMap>>,
    pub exception: Option<DbException>,
    pub rows_affected: u64,
}

impl CallOutcome {
    pub fn ok() -> Self {
        Self {
            return_value: None,
            out_params: BTreeMap::new(),
            cursors: BTreeMap::new(),
            exception: None,
            rows_affected: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TableDelta {
    pub table: String,
    pub inserted: Vec<RowMap>,
    pub deleted: Vec<RowMap>,
    pub updated: Vec<RowChange>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RowChange {
    pub before: RowMap,
    pub after: RowMap,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TableSnapshot {
    pub tables: BTreeMap<String, Vec<RowMap>>,
    #[serde(default)]
    pub primary_keys: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RoutinePair {
    pub id: String,
    pub oracle: Routine,
    pub postgres: Routine,
    pub mapping_source: MappingSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingSource {
    Exact,
    PackageSchema,
    PackagePrefix,
    Override,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnsafeFinding {
    pub routine: String,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaseStatus {
    Pass,
    Fail,
    Unsafe,
    Skipped,
    Error,
    NotProven,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FieldDiff {
    pub path: String,
    pub oracle: String,
    pub postgres: String,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaseResult {
    pub pair_id: String,
    pub oracle_routine: String,
    pub postgres_routine: String,
    pub status: CaseStatus,
    pub inputs: CallArgs,
    pub oracle: Option<CallOutcome>,
    pub postgres: Option<CallOutcome>,
    pub diffs: Vec<FieldDiff>,
    pub table_deltas_oracle: Vec<TableDelta>,
    pub table_deltas_postgres: Vec<TableDelta>,
    pub unsafe_findings: Vec<String>,
    pub shrunk_inputs: Option<CallArgs>,
    pub duration_ms: u64,
    pub error: Option<String>,
    #[serde(default)]
    pub coverage: Option<RoutineCoverage>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BranchInfo {
    pub id: String,
    pub kind: String,
    pub condition: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RoutineCoverage {
    pub routine: String,
    pub method: String,
    pub total_branches: usize,
    pub exercised_branches: usize,
    pub coverage_pct: f64,
    pub threshold_pct: f64,
    pub uncovered: Vec<BranchInfo>,
    pub exercised: Vec<String>,
    pub proven: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub unsafe_blocked: usize,
    pub skipped: usize,
    pub errors: usize,
    #[serde(default)]
    pub not_proven: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GovernanceMeta {
    pub tool: String,
    pub version: String,
    pub generated_at: String,
    pub mode: String,
    pub oracle_target: String,
    pub postgres_target: String,
    pub postgres_flavour: String,
    pub allow_unsafe: bool,
    pub disposable: bool,
    pub masking: MaskingConfig,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: String,
    pub project: String,
    pub environment: String,
    pub summary: RunSummary,
    pub governance: GovernanceMeta,
    pub pairs: Vec<RoutinePairSummary>,
    pub cases: Vec<CaseResult>,
    #[serde(default)]
    pub coverage: Vec<RoutineCoverage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoutinePairSummary {
    pub id: String,
    pub oracle: String,
    pub postgres: String,
    pub mapping_source: MappingSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaskingConfig {
    pub mask_clocks: bool,
    pub mask_sequences: bool,
    pub mask_uuids: bool,
    pub float_tolerance: f64,
    pub trim_char_padding: bool,
    /// When true (the default), return and OUT values must match in type and
    /// exact representation. Table-row comparison still treats equivalent
    /// numeric values as equal across Oracle NUMBER and PostgreSQL NUMERIC.
    #[serde(default = "default_strict_types")]
    pub strict_types: bool,
}

fn default_strict_types() -> bool {
    true
}

impl Default for MaskingConfig {
    fn default() -> Self {
        Self {
            mask_clocks: false,
            mask_sequences: false,
            mask_uuids: false,
            float_tolerance: 1e-9,
            trim_char_padding: false,
            strict_types: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MappingFile {
    #[serde(default)]
    pub pairs: Vec<MappingOverride>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MappingOverride {
    pub oracle: String,
    pub postgres: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiscoveryResult {
    pub oracle_routines: Vec<Routine>,
    pub postgres_routines: Vec<Routine>,
    pub pairs: Vec<RoutinePair>,
    pub unmatched_oracle: Vec<String>,
    pub unmatched_postgres: Vec<String>,
    pub unsafe_findings: Vec<UnsafeFinding>,
}
