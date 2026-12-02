//! BAD ACTOR round on the measurement-only engine `oxiscript-wasmi-nofuel` (D-50). Findings NF-nn in
//! docs/stages/8.Bench/bad-actor-nofuel.md.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let d = base.join(format!("oxiperf-ba-nofuel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A `node` that answers the version probes and then hangs (`exec`, so killing it leaves no orphan).
fn hanging_node(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let p = bin.join("node");
    std::fs::write(&p, "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo v99.0.0; exit 0; fi\nif [ \"$1\" = \"-p\" ]; then echo 0.0; exit 0; fi\nexec sleep 30\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

/// NF-04: the harness waited for every child with `Command::output()` and no deadline. A child that
/// never finishes (the unmetered engine has neither fuel nor a wall-clock tick; the metered row runs
/// with `u64::MAX / 4` fuel) blocked the whole run until the CI job timeout. Each child now has a
/// deadline (`--child-timeout-ms`); a child past it is killed and its cell is reported as failed.
#[test]
fn nf04_a_hanging_child_is_killed_at_its_deadline() {
    let d = scratch("hang");
    let bin = hanging_node(&d);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let out = d.join("out");
    let t = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_oxiperf"))
        .args(["run", "--quick", "--workloads", "matmul", "--engines", "js-node", "--iters", "3", "--child-timeout-ms", "500", "--out", out.to_str().unwrap()])
        .env("PATH", path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn oxiperf");
    // never wait forever ourselves: past 25 s the harness has no deadline
    let deadline = Instant::now() + Duration::from_secs(25);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    let el = t.elapsed();
    assert!(status.is_some(), "oxiperf still running after {el:?}: no per-child deadline");
    assert!(err.contains("timed out"), "the killed child is not reported as a timeout:\n{err}");
    let summary: Value = std::fs::read_to_string(out.join("summary.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let fake_ok = summary["rows"].as_array().is_some_and(|rows| rows.iter().any(|r| r["engine"] == "js-node" && r["valid"] == Value::Bool(true)));
    assert!(!fake_ok, "a killed child produced a valid row: {summary}");
}

/// Probe (held): the nofuel row never shows a fuel figure (the child reports 0 and the table prints
/// fuel only for metered rows).
#[test]
fn probe_nofuel_row_reports_no_fuel() {
    let d = scratch("row");
    let out = d.join("out");
    let o = Command::new(env!("CARGO_BIN_EXE_oxiperf"))
        .args(["run", "--quick", "--workloads", "matmul", "--engines", "oxiscript-wasmi,oxiscript-wasmi-nofuel", "--iters", "3", "--out", out.to_str().unwrap()])
        .output()
        .expect("spawn oxiperf");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let raw = std::fs::read_to_string(out.join("raw.jsonl")).unwrap();
    let mut seen = 0;
    for line in raw.lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        if v["engine"] == "oxiscript-wasmi-nofuel" && v["kind"] != "pilot" {
            seen += 1;
            let fuel = v.get("fuel").and_then(Value::as_u64).unwrap_or(0);
            assert_eq!(fuel, 0, "nofuel row carries fuel: {v}");
        }
    }
    assert!(seen > 0, "no nofuel record in {raw}");
}
