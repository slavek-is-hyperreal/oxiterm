//! `host:fs@1` and `host:clock@1` are native-operator capabilities: the browser playground, the
//! wasm bundles and OxiUI page scripts must never be able to register them. The structural
//! guarantee is that no crate but `oxi` depends on `oxiscript-hostio`; this test fails when one does.

#![allow(clippy::doc_markdown)]

use std::path::{Path, PathBuf};

fn manifests(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if depth < 4 && !matches!(name.as_str(), "target" | ".git" | "node_modules" | "vendor" | ".claude") {
                manifests(&p, out, depth + 1);
            }
        } else if name == "Cargo.toml" {
            out.push(p);
        }
    }
}

#[test]
fn only_the_oxi_cli_depends_on_the_hostio_crate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut all = Vec::new();
    manifests(&root, &mut all, 0);
    assert!(all.len() > 10, "found only {} manifests: the scan is broken", all.len());
    let mut dependents = Vec::new();
    for m in &all {
        let text = std::fs::read_to_string(m).unwrap();
        // the workspace manifest only lists members; it has no `[package]`
        let is_self = text.contains("name = \"oxiscript-hostio\"") || !text.contains("[package]");
        if !is_self && text.contains("oxiscript-hostio") {
            let name = text.lines().find_map(|l| l.strip_prefix("name = ")).unwrap_or("?").trim_matches('"').to_string();
            dependents.push(name);
        }
    }
    assert_eq!(dependents, vec!["oxiscript-cli".to_string()], "only `oxi` may link the native capabilities");
}

#[test]
fn the_scan_would_notice_a_playground_dependency() {
    // the playground and the page-script host are among the manifests that are scanned
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut all = Vec::new();
    manifests(&root, &mut all, 0);
    let names: Vec<String> = all.iter().filter_map(|m| std::fs::read_to_string(m).ok()).filter_map(|t| t.lines().find_map(|l| l.strip_prefix("name = ").map(|n| n.trim_matches('"').to_string()))).collect();
    for must in ["oxiscript-playground", "oxiterm-core", "oxiscript-runtime", "oxiscript-wasm"] {
        assert!(names.iter().any(|n| n == must), "{must} is not scanned: {names:?}");
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if depth < 7 && !matches!(name.as_str(), "target" | ".git" | "node_modules" | "vendor" | ".claude") {
                rust_files(&p, out, depth + 1);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// `host:iso` is granted by `EntryDef::grant_iso` and by nothing else: only the runtime (its own tests) and `oxi run`
/// (`oxiscript-cli/src/isorun.rs`) ever set it, so the playground, the wasm bundles and `OxiUI` page scripts, which
/// build their hosts elsewhere, cannot give a program the isolate layer.
#[test]
fn only_oxi_run_and_the_runtime_grant_the_isolate_capability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut all = Vec::new();
    rust_files(&root, &mut all, 0);
    assert!(all.len() > 200, "found only {} source files: the scan is broken", all.len());
    let mut users = Vec::new();
    for f in &all {
        let rel = f.strip_prefix(&root).unwrap_or(f).to_string_lossy().replace('\\', "/");
        let allowed = rel.contains("oxiscript-runtime/") || rel.ends_with("oxiscript-cli/src/isorun.rs") || rel.ends_with("oxiscript-cli/src/isorun_tests.rs") || rel.contains("oxiscript-hostio/tests/not_linked.rs");
        if allowed {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        if text.contains("grant_iso") || text.contains("iso::Network") || text.contains("iso_parallel") {
            users.push(rel);
        }
    }
    assert!(users.is_empty(), "these files use the isolate network outside `oxi run`: {users:?}");
}
