use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pgparity"))
}

#[test]
fn demo_run_exits_nonzero_because_failures_and_blocked_routines_exist() {
    let dir = tempfile::tempdir().unwrap();
    let output = bin()
        .args(["demo", "--out", dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert_ne!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn demo_discover_still_runs() {
    let output = bin().args(["discover", "--demo"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn demo_run_reports_not_proven_and_nonzero_exit() {
    let dir = tempfile::tempdir().unwrap();
    let output = bin()
        .args(["demo", "--out", dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("not_proven="),
        "CLI summary should include not_proven: {stdout}"
    );
    let json = std::fs::read_to_string(dir.path().join("pgparity-run.json")).unwrap();
    assert!(json.contains("\"not_proven\""), "{json}");
    assert!(
        json.contains("SESSION_FLAG") || json.contains("session_flag"),
        "{json}"
    );
}
