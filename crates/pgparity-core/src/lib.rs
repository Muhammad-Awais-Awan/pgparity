//! pgparity core: discover, pair, generate, execute, diff, shrink, and report
//! Oracle vs PostgreSQL stored-routine behaviour.

pub mod config;
pub mod coverage;
pub mod decimal;
pub mod demo;
pub mod diff;
pub mod driver;
pub mod error;
pub mod exceptions;
pub mod generate;
pub mod masking;
pub mod names;
pub mod oracle;
pub mod package_scope;
pub mod pairing;
pub mod postgres;
pub mod report;
pub mod run;
pub mod shrink;
pub mod source;
pub mod tls;
pub mod types;
pub mod typing;
pub mod unsafe_scan;
pub mod upload;

pub use config::{parse_oracle_url, ConnectConfig, RunOptions};
pub use error::{Error, Result};
pub use run::{discover, run_parity};
pub use types::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
