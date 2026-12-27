use crate::types::MaskingConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectConfig {
    pub oracle_url: Option<String>,
    pub postgres_url: Option<String>,
    pub oracle_schema: Option<String>,
    pub postgres_schema: Option<String>,
    pub demo: bool,
    /// libpq sslmode: disable | prefer | require | verify-ca | verify-full.
    /// Default `prefer` keeps local Docker PostgreSQL working without TLS.
    pub postgres_sslmode: Option<String>,
    pub postgres_sslrootcert: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunOptions {
    pub connect: ConnectConfig,
    pub mapping_path: Option<PathBuf>,
    pub allow_unsafe: bool,
    pub disposable: bool,
    pub masking: MaskingConfig,
    pub max_cursor_rows: usize,
    pub shrink: bool,
    pub sample_limit: usize,
    pub tables: Vec<String>,
    pub project: String,
    pub environment: String,
    pub postgres_flavour: String,
    pub out_dir: PathBuf,
    pub generate_traps: bool,
    /// `None` means snapshot every row. A configured cap fails loudly with
    /// `snapshot_limit_exceeded` instead of truncating.
    pub snapshot_limit: Option<usize>,
    pub allow_incomplete: bool,
    pub error_map: std::collections::BTreeMap<String, String>,
    /// Strict default: every extracted branch must be exercised or the routine
    /// is `not_proven` rather than a clean pass.
    pub coverage_threshold: f64,
    pub allow_dynamic_sql: bool,
    pub dynamic_sql_allowlist: Vec<String>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            connect: ConnectConfig {
                oracle_url: None,
                postgres_url: None,
                oracle_schema: None,
                postgres_schema: None,
                demo: true,
                postgres_sslmode: None,
                postgres_sslrootcert: None,
            },
            mapping_path: None,
            allow_unsafe: false,
            disposable: false,
            masking: MaskingConfig::default(),
            max_cursor_rows: 500,
            shrink: true,
            sample_limit: 8,
            tables: Vec::new(),
            project: "pgparity".into(),
            environment: "demo".into(),
            postgres_flavour: "community".into(),
            out_dir: PathBuf::from("pgparity-out"),
            generate_traps: true,
            snapshot_limit: None,
            allow_incomplete: false,
            error_map: std::collections::BTreeMap::new(),
            coverage_threshold: 100.0,
            allow_dynamic_sql: false,
            dynamic_sql_allowlist: Vec::new(),
        }
    }
}

/// Parse `oracle://user:pass@host:1521/SERVICE` or `user/pass@host:1521/SERVICE`.
pub fn parse_oracle_url(url: &str) -> crate::error::Result<(String, String, String)> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("oracle://") {
        let (creds, host) = rest
            .split_once('@')
            .ok_or_else(|| crate::error::Error::Config("oracle URL missing @".into()))?;
        let (user, pass) = creds
            .split_once(':')
            .ok_or_else(|| crate::error::Error::Config("oracle URL missing password".into()))?;
        let connect = host.replace('/', ":/").replacen(":/", "/", 1);
        // host:port/service -> host:port/service (oracledb easy connect)
        let connect_string = if host.contains('/') {
            host.to_string()
        } else {
            connect
        };
        return Ok((
            urlencoding::decode(user)
                .unwrap_or_else(|_| user.into())
                .into_owned(),
            urlencoding::decode(pass)
                .unwrap_or_else(|_| pass.into())
                .into_owned(),
            connect_string,
        ));
    }
    if let Some((creds, host)) = trimmed.split_once('@') {
        if let Some((user, pass)) = creds.split_once('/') {
            return Ok((user.to_string(), pass.to_string(), host.to_string()));
        }
    }
    Err(crate::error::Error::Config(format!(
        "unrecognised Oracle URL `{url}`; expected oracle://user:pass@host:1521/SERVICE"
    )))
}
