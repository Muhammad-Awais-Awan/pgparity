use crate::error::Result;
use crate::types::{CaseStatus, RunReport};
use std::fs;
use std::path::Path;

pub fn write_all(report: &RunReport, out_dir: &Path) -> Result<ReportPaths> {
    fs::create_dir_all(out_dir)?;
    let json_path = out_dir.join("pgparity-run.json");
    let junit_path = out_dir.join("pgparity-junit.xml");
    let html_path = out_dir.join("pgparity-report.html");
    fs::write(&json_path, serde_json::to_string_pretty(report)?)?;
    fs::write(&junit_path, to_junit(report))?;
    fs::write(&html_path, to_html(report))?;
    Ok(ReportPaths {
        json: json_path,
        junit: junit_path,
        html: html_path,
    })
}

pub struct ReportPaths {
    pub json: std::path::PathBuf,
    pub junit: std::path::PathBuf,
    pub html: std::path::PathBuf,
}

pub fn to_junit(report: &RunReport) -> String {
    let mut xml = String::new();
    xml.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    xml.push('\n');
    let incomplete =
        report.summary.unsafe_blocked + report.summary.skipped + report.summary.not_proven;
    let tests = if report.summary.total == 0 {
        1
    } else {
        report.summary.total
    };
    let errors = report.summary.errors + incomplete + usize::from(report.summary.total == 0);
    xml.push_str(&format!(
        r#"<testsuites name="pgparity" tests="{}" failures="{}" errors="{}" skipped="0" untested="{}">"#,
        tests,
        report.summary.failed,
        errors,
        incomplete + usize::from(report.summary.total == 0)
    ));
    xml.push('\n');
    xml.push_str(&format!(
        r#"  <testsuite name="{}" tests="{}" failures="{}" errors="{}" skipped="0" untested="{}">"#,
        xml_escape(&report.project),
        tests,
        report.summary.failed,
        errors,
        incomplete + usize::from(report.summary.total == 0)
    ));
    xml.push('\n');
    if report.summary.total == 0 {
        xml.push_str("    <testcase classname=\"pgparity\" name=\"untested\" time=\"0.000\">\n");
        xml.push_str(
            "      <error message=\"incomplete: zero cases ran; empty schema or no paired routines\"/>\n",
        );
        xml.push_str("    </testcase>\n");
    }
    for case in &report.cases {
        let name = format!("{} :: {}", case.oracle_routine, case.postgres_routine);
        xml.push_str(&format!(
            r#"    <testcase classname="pgparity" name="{}" time="{:.3}">"#,
            xml_escape(&name),
            case.duration_ms as f64 / 1000.0
        ));
        xml.push('\n');
        match case.status {
            CaseStatus::Fail => {
                let body = case
                    .diffs
                    .iter()
                    .map(|d| format!("{}: oracle={} postgres={}", d.path, d.oracle, d.postgres))
                    .collect::<Vec<_>>()
                    .join("\n");
                xml.push_str(&format!(
                    "      <failure message=\"behaviour mismatch\">{}</failure>\n",
                    xml_escape(&body)
                ));
            }
            CaseStatus::Error => {
                xml.push_str(&format!(
                    "      <error message=\"{}\"/>\n",
                    xml_escape(case.error.as_deref().unwrap_or("error"))
                ));
            }
            CaseStatus::Unsafe => {
                xml.push_str(&format!(
                    "      <error message=\"incomplete: unsafe blocked — {}\"/>\n",
                    xml_escape(
                        case.error
                            .as_deref()
                            .unwrap_or("unsafe routine was not tested")
                    )
                ));
            }
            CaseStatus::Skipped => {
                xml.push_str(&format!(
                    "      <error message=\"incomplete: skipped — {}\"/>\n",
                    xml_escape(case.error.as_deref().unwrap_or("case was not tested"))
                ));
            }
            CaseStatus::NotProven => {
                xml.push_str(&format!(
                    "      <error message=\"not_proven: {}\"/>\n",
                    xml_escape(
                        case.error
                            .as_deref()
                            .unwrap_or("branch coverage incomplete; parity is not proven")
                    )
                ));
            }
            CaseStatus::Pass => {}
        }
        xml.push_str("    </testcase>\n");
    }
    xml.push_str("  </testsuite>\n</testsuites>\n");
    xml
}

pub fn to_html(report: &RunReport) -> String {
    let mut rows = String::new();
    for (i, case) in report.cases.iter().enumerate() {
        let pill = match case.status {
            CaseStatus::Pass => "pass",
            CaseStatus::Fail => "fail",
            CaseStatus::Unsafe => "unsafe",
            CaseStatus::Skipped => "skip",
            CaseStatus::Error => "fail",
            CaseStatus::NotProven => "unsafe",
        };
        let diffs = if case.diffs.is_empty() {
            "<span class=\"muted\">—</span>".into()
        } else {
            case.diffs
                .iter()
                .map(|d| {
                    format!(
                        "<div class=\"diff\"><div class=\"path\">{}</div><div class=\"split\"><pre class=\"ora\">{}</pre><pre class=\"pg\">{}</pre></div>{}</div>",
                        html_escape(&d.path),
                        html_escape(&d.oracle),
                        html_escape(&d.postgres),
                        d.note
                            .as_ref()
                            .map(|n| format!("<div class=\"note\">{}</div>", html_escape(n)))
                            .unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("")
        };
        let repro = case
            .shrunk_inputs
            .as_ref()
            .map(|s| html_escape(&serde_json::to_string_pretty(&s.values).unwrap_or_default()))
            .unwrap_or_else(|| "—".into());
        rows.push_str(&format!(
            r#"<article class="case" id="case-{i}">
              <header>
                <span class="pill {pill}">{status}</span>
                <h3>{ora} <span class="arrow">↔</span> {pg}</h3>
                <span class="muted">{ms} ms</span>
              </header>
              <div class="inputs"><strong>Inputs</strong><pre>{inputs}</pre></div>
              {diffs}
              <div class="repro"><strong>Minimal reproducer</strong><pre>{repro}</pre></div>
            </article>"#,
            pill = pill,
            status = format!("{:?}", case.status).to_ascii_uppercase(),
            ora = html_escape(&case.oracle_routine),
            pg = html_escape(&case.postgres_routine),
            ms = case.duration_ms,
            inputs =
                html_escape(&serde_json::to_string_pretty(&case.inputs.values).unwrap_or_default()),
            diffs = diffs,
            repro = repro,
        ));
    }

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>pgparity cutover sign-off · {project}</title>
<link rel="preconnect" href="https://fonts.googleapis.com"/>
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;600;700&family=JetBrains+Mono:wght@400;500&display=swap" rel="stylesheet"/>
<style>
:root {{
  --bg: #0b0d10; --panel: #12151a; --line: #232833; --text: #e8eaed; --muted: #9aa3b2;
  --pass: #3fb950; --fail: #f85149; --unsafe: #d29922; --ora: #3d1f24; --pg: #1b3326;
  --accent: #58a6ff;
}}
@media (prefers-color-scheme: light) {{
  :root {{
    --bg: #f6f8fa; --panel: #ffffff; --line: #d0d7de; --text: #1f2328; --muted: #656d76;
    --ora: #ffebe9; --pg: #dafbe1;
  }}
}}
* {{ box-sizing: border-box; }}
body {{ margin: 0; font-family: Inter, ui-sans-serif, system-ui, sans-serif; background: var(--bg); color: var(--text); }}
header.top {{ padding: 28px 32px; border-bottom: 1px solid var(--line); }}
h1 {{ margin: 0 0 6px; font-size: 22px; letter-spacing: -0.02em; }}
.muted {{ color: var(--muted); }}
.kpis {{ display: grid; grid-template-columns: repeat(7, minmax(0,1fr)); gap: 12px; padding: 20px 32px; }}
.banner {{ margin: 16px 32px 0; padding: 12px 16px; border-radius: 10px; background: #9e6a0333; color: var(--unsafe); font-weight: 600; }}
.kpi {{ background: var(--panel); border: 1px solid var(--line); border-radius: 10px; padding: 14px 16px; }}
.kpi b {{ display: block; font-size: 22px; }}
main {{ padding: 8px 32px 48px; }}
.case {{ background: var(--panel); border: 1px solid var(--line); border-radius: 12px; padding: 16px 18px; margin: 12px 0; }}
.case header {{ display: flex; gap: 12px; align-items: center; }}
.case h3 {{ margin: 0; font-size: 15px; font-weight: 600; flex: 1; }}
.pill {{ font-size: 11px; font-weight: 700; letter-spacing: .04em; padding: 3px 8px; border-radius: 999px; }}
.pill.pass {{ background: #23863633; color: var(--pass); }}
.pill.fail {{ background: #da363333; color: var(--fail); }}
.pill.unsafe {{ background: #9e6a0333; color: var(--unsafe); }}
.pill.skip {{ background: #30363d; color: var(--muted); }}
pre {{ font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; white-space: pre-wrap; margin: 8px 0 0; }}
.split {{ display: grid; grid-template-columns: 1fr 1fr; gap: 8px; }}
.split .ora {{ background: var(--ora); padding: 8px; border-radius: 8px; }}
.split .pg {{ background: var(--pg); padding: 8px; border-radius: 8px; }}
.path {{ font-size: 12px; color: var(--accent); margin-top: 10px; }}
.note {{ font-size: 12px; color: var(--muted); }}
.gov {{ padding: 0 32px 32px; color: var(--muted); font-size: 13px; }}
.arrow {{ color: var(--muted); }}
</style>
</head>
<body>
<header class="top">
  <h1>pgparity cutover sign-off</h1>
  <div class="muted">{project} · {env} · run {run} · {when} · mode {mode}</div>
</header>
{banner}
<section class="kpis">
  <div class="kpi"><span class="muted">Total</span><b>{total}</b></div>
  <div class="kpi"><span class="muted">Passed</span><b>{passed}</b></div>
  <div class="kpi"><span class="muted">Failed</span><b>{failed}</b></div>
  <div class="kpi"><span class="muted">Unsafe blocked</span><b>{unsafe}</b></div>
  <div class="kpi"><span class="muted">Skipped</span><b>{skipped}</b></div>
  <div class="kpi"><span class="muted">Untested</span><b>{untested}</b></div>
  <div class="kpi"><span class="muted">Errors</span><b>{errors}</b></div>
  <div class="kpi"><span class="muted">Not proven</span><b>{not_proven}</b></div>
</section>
{coverage}
<main>
{rows}
</main>
<section class="gov">
  <p>Governance evidence: tool {tool} {version}. Oracle target {ora}. PostgreSQL target {pg} ({flavour}). Allow unsafe: {allow}. Disposable: {disp}.</p>
  <p>A pass means no difference was found on these inputs. It is not a formal proof of equivalence. Masking: clocks={clocks}, sequences={seq}, uuids={uuids}, float tolerance={tol}.</p>
</section>
</body>
</html>"##,
        project = html_escape(&report.project),
        env = html_escape(&report.environment),
        run = html_escape(&report.run_id),
        when = html_escape(&report.governance.generated_at),
        mode = html_escape(&report.governance.mode),
        banner = incomplete_banner(report),
        total = report.summary.total,
        passed = report.summary.passed,
        failed = report.summary.failed,
        unsafe = report.summary.unsafe_blocked,
        skipped = report.summary.skipped,
        untested = report.summary.unsafe_blocked
            + report.summary.skipped
            + usize::from(report.summary.total == 0),
        errors = report.summary.errors,
        not_proven = report.summary.not_proven,
        coverage = coverage_html(report),
        rows = rows,
        tool = html_escape(&report.governance.tool),
        version = html_escape(&report.governance.version),
        ora = html_escape(&report.governance.oracle_target),
        pg = html_escape(&report.governance.postgres_target),
        flavour = html_escape(&report.governance.postgres_flavour),
        allow = report.governance.allow_unsafe,
        disp = report.governance.disposable,
        clocks = report.governance.masking.mask_clocks,
        seq = report.governance.masking.mask_sequences,
        uuids = report.governance.masking.mask_uuids,
        tol = report.governance.masking.float_tolerance,
    )
}

fn incomplete_banner(report: &RunReport) -> String {
    let untested = report.summary.unsafe_blocked
        + report.summary.skipped
        + report.summary.not_proven
        + usize::from(report.summary.total == 0);
    if untested == 0 {
        return String::new();
    }
    format!(
        "<div class=\"banner\">UNTESTED / INCOMPLETE: {} blocked, {} skipped, {} not proven, {} total cases. This run is not a green parity result.</div>",
        report.summary.unsafe_blocked,
        report.summary.skipped,
        report.summary.not_proven,
        report.summary.total
    )
}

fn coverage_html(report: &RunReport) -> String {
    if report.coverage.is_empty() {
        return String::new();
    }
    let mut rows = String::from(
        "<section class=\"gov\"><h2>Branch coverage</h2><table><thead><tr><th>Routine</th><th>Exercised</th><th>Total</th><th>Coverage</th><th>Uncovered</th></tr></thead><tbody>",
    );
    for cov in &report.coverage {
        let uncovered = if cov.uncovered.is_empty() {
            "—".into()
        } else {
            cov.uncovered
                .iter()
                .map(|b| html_escape(&b.condition))
                .collect::<Vec<_>>()
                .join("; ")
        };
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:.1}%</td><td>{}</td></tr>",
            html_escape(&cov.routine),
            cov.exercised_branches,
            cov.total_branches,
            cov.coverage_pct,
            uncovered
        ));
    }
    rows.push_str("</tbody></table></section>");
    rows
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_escape(s: &str) -> String {
    xml_escape(s).replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RunOptions;
    use crate::run::run_parity;

    #[test]
    fn junit_and_html_contain_failures() {
        let mut opts = RunOptions::default();
        opts.connect.demo = true;
        opts.shrink = true;
        let report = run_parity(&opts).unwrap();
        let xml = to_junit(&report);
        assert!(xml.contains("<testsuites"));
        assert!(xml.contains("<failure") || report.summary.failed == 0);
        let html = to_html(&report);
        assert!(html.contains("cutover sign-off"));
        assert!(html.contains("Minimal reproducer"));
    }
}
