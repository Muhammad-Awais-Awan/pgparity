use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use pgparity_core::config::{ConnectConfig, RunOptions};
use pgparity_core::exceptions::load_error_map;
use pgparity_core::report::{to_html, to_junit, write_all};
use pgparity_core::run::{discover, run_exit_code, run_parity};
use pgparity_core::types::MaskingConfig;
use pgparity_core::upload::{load_report, upload_report};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "pgparity",
    version,
    about = "Oracle-to-PostgreSQL stored-routine behaviour-parity tester",
    long_about = "Single static binary. Discovers and pairs PL/SQL and PL/pgSQL routines, generates trap-aware inputs, executes both sides under rollback, diffs results, shrinks failures, and writes JUnit/JSON/HTML evidence."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Read both data dictionaries and pair routines.
    Discover(CommonArgs),
    /// Generate trap-aware adversarial inputs for paired routines.
    Generate(CommonArgs),
    /// Execute paired routines, diff, shrink, and write reports.
    Run(Box<RunArgs>),
    /// Rebuild HTML/JUnit reports from a JSON run file.
    Report(ReportArgs),
    /// Upload a JSON run to the Team Server.
    Upload(UploadArgs),
    /// Offline demo against the built-in Oracle/PostgreSQL semantic engine.
    Demo(DemoArgs),
}

#[derive(Parser, Debug, Clone)]
struct CommonArgs {
    /// Use the built-in offline demo engines.
    #[arg(long)]
    demo: bool,
    /// Oracle URL: oracle://user:pass@host:1521/SERVICE
    #[arg(long, env = "PGPARITY_ORACLE_URL")]
    oracle_url: Option<String>,
    /// PostgreSQL URL: postgres://user:pass@host:5432/db
    #[arg(long, env = "PGPARITY_POSTGRES_URL")]
    postgres_url: Option<String>,
    #[arg(long)]
    oracle_schema: Option<String>,
    #[arg(long)]
    postgres_schema: Option<String>,
    /// YAML or TOML mapping overrides.
    #[arg(long)]
    mapping: Option<PathBuf>,
    /// PostgreSQL sslmode: disable|prefer|require|verify-ca|verify-full.
    #[arg(long, env = "PGSSLMODE")]
    pg_sslmode: Option<String>,
    /// Root CA certificate path for PostgreSQL TLS verification.
    #[arg(long, env = "PGSSLROOTCERT")]
    pg_sslrootcert: Option<PathBuf>,
}

#[derive(Parser, Debug, Clone)]
struct RunArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Allow unsafe routines (requires --disposable).
    #[arg(long)]
    allow_unsafe: bool,
    /// Confirm targets are disposable test clones.
    #[arg(long)]
    disposable: bool,
    #[arg(long, default_value = "pgparity-out")]
    out: PathBuf,
    #[arg(long, default_value = "pgparity")]
    project: String,
    #[arg(long, default_value = "local")]
    environment: String,
    /// Label stored on the report. Only community PostgreSQL has been exercised here.
    #[arg(long, default_value = "community")]
    postgres_flavour: String,
    #[arg(long, default_value_t = 500)]
    max_cursor_rows: usize,
    #[arg(long, default_value_t = true)]
    shrink: bool,
    /// Opt in to masking clock-like values. Off by default.
    #[arg(long)]
    mask_clocks: bool,
    /// Opt in to masking UUID values. Off by default.
    #[arg(long)]
    mask_uuids: bool,
    /// Opt in to masking sequence / `*id` values. Off by default.
    #[arg(long)]
    mask_sequences: bool,
    /// Allow `10` to match `10.00` and numeric text to match numbers.
    #[arg(long)]
    no_strict_types: bool,
    #[arg(long, default_value_t = 1e-9)]
    float_tolerance: f64,
    /// Fail with `snapshot_limit_exceeded` if a watched table exceeds this row count.
    #[arg(long)]
    snapshot_limit: Option<usize>,
    /// Permit exit 0 when routines are blocked, skipped, or no cases ran.
    #[arg(long)]
    allow_incomplete: bool,
    /// YAML/TOML/JSON map of Oracle error codes to PostgreSQL SQLSTATE values.
    #[arg(long)]
    error_map: Option<PathBuf>,
    /// Required exercised-branch percentage. Default 100 marks unhit branches not_proven.
    #[arg(long, default_value_t = 100.0)]
    coverage_threshold: f64,
    /// Allow dynamic SQL. Without --dynamic-sql-allowlist this permits every routine.
    #[arg(long)]
    allow_dynamic_sql: bool,
    /// Comma-separated routine names allowed to use dynamic SQL.
    #[arg(long, value_delimiter = ',')]
    dynamic_sql_allowlist: Vec<String>,
    /// Upload the JSON report after the run.
    #[arg(long, env = "PGPARITY_SERVER_URL")]
    server_url: Option<String>,
    #[arg(long, env = "PGPARITY_API_TOKEN")]
    token: Option<String>,
}

#[derive(Parser, Debug)]
struct ReportArgs {
    #[arg(long)]
    input: PathBuf,
    #[arg(long, default_value = "pgparity-out")]
    out: PathBuf,
}

#[derive(Parser, Debug)]
struct UploadArgs {
    #[arg(long)]
    input: PathBuf,
    #[arg(long, env = "PGPARITY_SERVER_URL")]
    server_url: String,
    #[arg(long, env = "PGPARITY_API_TOKEN", default_value = "pgparity-dev-token")]
    token: String,
}

#[derive(Parser, Debug)]
struct DemoArgs {
    #[arg(long, default_value = "pgparity-out")]
    out: PathBuf,
    #[arg(long)]
    allow_unsafe: bool,
    #[arg(long)]
    allow_incomplete: bool,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();
    let cli = Cli::parse();
    match cli.command {
        Commands::Discover(args) => cmd_discover(args),
        Commands::Generate(args) => cmd_generate(args),
        Commands::Run(args) => cmd_run(*args),
        Commands::Report(args) => cmd_report(args),
        Commands::Upload(args) => cmd_upload(args),
        Commands::Demo(args) => cmd_demo(args),
    }
}

fn options_from_common(common: &CommonArgs) -> RunOptions {
    let mut opts = RunOptions::default();
    let demo = common.demo || (common.oracle_url.is_none() && common.postgres_url.is_none());
    opts.connect = ConnectConfig {
        oracle_url: common.oracle_url.clone(),
        postgres_url: common.postgres_url.clone(),
        oracle_schema: common.oracle_schema.clone(),
        postgres_schema: common.postgres_schema.clone(),
        demo,
        postgres_sslmode: common.pg_sslmode.clone(),
        postgres_sslrootcert: common.pg_sslrootcert.clone(),
    };
    opts.mapping_path = common.mapping.clone();
    opts
}

fn cmd_discover(args: CommonArgs) -> Result<()> {
    let opts = options_from_common(&args);
    let result = discover(&opts)?;
    println!(
        "Oracle routines: {}  PostgreSQL routines: {}  paired: {}",
        result.oracle_routines.len(),
        result.postgres_routines.len(),
        result.pairs.len()
    );
    for p in &result.pairs {
        println!(
            "  {}  ->  {}  ({:?})",
            p.oracle.qualified_name(),
            p.postgres.qualified_name(),
            p.mapping_source
        );
    }
    if !result.unmatched_oracle.is_empty() {
        println!("Unmatched Oracle: {}", result.unmatched_oracle.join(", "));
    }
    if !result.unsafe_findings.is_empty() {
        println!("Unsafe findings:");
        for f in &result.unsafe_findings {
            println!("  {} [{}]", f.routine, f.reasons.join(", "));
        }
    }
    Ok(())
}

fn cmd_generate(args: CommonArgs) -> Result<()> {
    let mut opts = options_from_common(&args);
    opts.generate_traps = true;
    let discovery = discover(&opts)?;
    let mut oracle: Box<dyn pgparity_core::driver::Engine> = if opts.connect.demo {
        Box::new(pgparity_core::demo::DemoEngine::oracle())
    } else {
        let url = opts
            .connect
            .oracle_url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing --oracle-url (or pass --demo)"))?;
        Box::new(pgparity_core::oracle::OracleEngine::connect(url)?)
    };
    for pair in &discovery.pairs {
        let cases =
            pgparity_core::generate::generate_cases(&mut *oracle, pair, opts.sample_limit, true)?;
        println!("{}  ({} cases)", pair.id, cases.len());
        for c in cases {
            println!(
                "  {}  tags={}",
                serde_json::to_string(&c.values)?,
                c.trap_tags.join(",")
            );
        }
    }
    Ok(())
}

fn cmd_run(args: RunArgs) -> Result<()> {
    if args.allow_unsafe && !args.disposable {
        bail!("--allow-unsafe requires --disposable (test clones only)");
    }
    let mut opts = options_from_common(&args.common);
    opts.allow_unsafe = args.allow_unsafe;
    opts.disposable = args.disposable;
    opts.out_dir = args.out.clone();
    opts.project = args.project;
    opts.environment = args.environment;
    opts.postgres_flavour = args.postgres_flavour;
    opts.max_cursor_rows = args.max_cursor_rows;
    opts.shrink = args.shrink;
    opts.masking = MaskingConfig {
        mask_clocks: args.mask_clocks,
        mask_uuids: args.mask_uuids,
        mask_sequences: args.mask_sequences,
        float_tolerance: args.float_tolerance,
        strict_types: !args.no_strict_types,
        ..MaskingConfig::default()
    };
    opts.snapshot_limit = args.snapshot_limit;
    opts.allow_incomplete = args.allow_incomplete;
    opts.error_map = load_error_map(args.error_map.as_deref())?;
    opts.coverage_threshold = args.coverage_threshold;
    opts.allow_dynamic_sql = args.allow_dynamic_sql || !args.dynamic_sql_allowlist.is_empty();
    opts.dynamic_sql_allowlist = args.dynamic_sql_allowlist;
    let report = run_parity(&opts)?;
    let paths = write_all(&report, &opts.out_dir)?;
    print_summary(&report);
    println!("JSON  {}", paths.json.display());
    println!("JUnit {}", paths.junit.display());
    println!("HTML  {}", paths.html.display());
    if let Some(url) = args.server_url {
        let token = args.token.unwrap_or_else(|| "pgparity-dev-token".into());
        let body = upload_report(&url, &token, &report)?;
        println!("Uploaded: {body}");
    }
    finish_run(&report, args.allow_incomplete)
}

fn cmd_report(args: ReportArgs) -> Result<()> {
    let report = load_report(&args.input)?;
    let paths = write_all(&report, &args.out)?;
    // rewrite html/junit from the loaded JSON even if write_all already did
    std::fs::write(&paths.html, to_html(&report))?;
    std::fs::write(&paths.junit, to_junit(&report))?;
    println!("Wrote {}", paths.html.display());
    println!("Wrote {}", paths.junit.display());
    Ok(())
}

fn cmd_upload(args: UploadArgs) -> Result<()> {
    let report = load_report(&args.input).context("reading run JSON")?;
    let body = upload_report(&args.server_url, &args.token, &report)?;
    println!("{body}");
    Ok(())
}

fn cmd_demo(args: DemoArgs) -> Result<()> {
    let mut opts = RunOptions::default();
    opts.connect.demo = true;
    opts.out_dir = args.out;
    opts.project = "hr-sample".into();
    opts.environment = "demo".into();
    opts.allow_unsafe = args.allow_unsafe;
    opts.disposable = args.allow_unsafe;
    let report = run_parity(&opts)?;
    let paths = write_all(&report, &opts.out_dir)?;
    print_summary(&report);
    println!("JSON  {}", paths.json.display());
    println!("JUnit {}", paths.junit.display());
    println!("HTML  {}", paths.html.display());
    finish_run(&report, args.allow_incomplete)
}

fn finish_run(report: &pgparity_core::types::RunReport, allow_incomplete: bool) -> Result<()> {
    let code = run_exit_code(&report.summary, allow_incomplete);
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

fn print_summary(report: &pgparity_core::types::RunReport) {
    let untested = report.summary.unsafe_blocked + report.summary.skipped;
    println!(
        "pgparity {}  total={} pass={} fail={} unsafe={} skipped={} untested={} not_proven={} error={}",
        report.run_id,
        report.summary.total,
        report.summary.passed,
        report.summary.failed,
        report.summary.unsafe_blocked,
        report.summary.skipped,
        untested,
        report.summary.not_proven,
        report.summary.errors
    );
    if report.summary.not_proven > 0 {
        println!(
            "NOT PROVEN: {} case(s) passed comparison but left branches unexercised",
            report.summary.not_proven
        );
    }
    for cov in &report.coverage {
        println!(
            "coverage {}  {}/{} ({:.1}%){}",
            cov.routine,
            cov.exercised_branches,
            cov.total_branches,
            cov.coverage_pct,
            if cov.uncovered.is_empty() {
                String::new()
            } else {
                format!(
                    "  uncovered: {}",
                    cov.uncovered
                        .iter()
                        .map(|b| b.condition.as_str())
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            }
        );
    }
    if report.summary.total == 0 {
        println!("UNTESTED: zero cases ran (empty schema or no paired routines)");
    }
    if report.summary.unsafe_blocked > 0 {
        println!(
            "BLOCKED: {} routine(s) were refused as unsafe and were not tested",
            report.summary.unsafe_blocked
        );
    }
    if report.summary.skipped > 0 {
        println!(
            "SKIPPED: {} case(s) were not executed",
            report.summary.skipped
        );
    }
}
