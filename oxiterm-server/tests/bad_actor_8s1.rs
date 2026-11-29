//! BAD ACTOR (Opus, D-33) for stage 8.S1 + U.S1: script file access on the server
//! (`FsPageSource::load_text_asset`) and the local-mode `pages.json` script bundle.
//! `ba_s1_*` = findings (fail on f9b8d66), `probe_*` = attacks that held.
//! Report: docs/stages/8.S1/bad-actor.md.

use std::path::{Path, PathBuf};

use oxiterm_server::fs_page_source::FsPageSource;
use oxiterm_server::local_mode as lm;
use oxiterm_server::page_source::PageSource;

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let d = base.join(format!("ba-s1-{}-{}-{}", name, std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, s: impl AsRef<[u8]>) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, s).unwrap();
}

const OK_SRC: &str = "export function main(): void {}";

/// BA-S1-07: the hidden-segment check runs on the whole resolved path, not on the path inside
/// the app root. An app deployed under any dot-directory (`~/.local/share/app`,
/// `.claude/worktrees/...`, `/srv/.apps/x`) can never load a `src="..."` script.
#[test]
fn ba_s1_07_dot_directory_above_app_root_refuses_every_script() {
    let root = scratch("hidden-root").join(".deploy").join("app");
    write(&root.join("index.thtml"), r#"<screen><script lang="oxs" src="logic.oxs" /><text>x</text></screen>"#);
    write(&root.join("logic.oxs"), OK_SRC);
    let src = FsPageSource::new(root.clone());
    let page = src.resolve(None, "index.thtml", false).expect("page resolves");
    let r = src.load_text_asset(&page, "logic.oxs");
    assert!(r.is_ok(), "plain script inside the app root refused: {r:?}");
}

/// Probe: traversal, absolute paths, hidden files, symlinks (to inside or outside), hard links,
/// FIFOs, wrong extension, non-UTF-8 and oversized files are all refused by the server loader.
#[test]
fn probe_fs_script_loader_refuses_everything_but_plain_files() {
    let top = scratch("fs-refuse");
    let root = top.join("app");
    write(&top.join("outside.oxs"), OK_SRC);
    write(&root.join("index.thtml"), "<screen><text>x</text></screen>");
    write(&root.join("ok.oxs"), OK_SRC);
    write(&root.join("sub/ok2.oxs"), OK_SRC);
    write(&root.join(".hidden.oxs"), OK_SRC);
    write(&root.join(".git/x.oxs"), OK_SRC);
    write(&root.join("secret.env"), "PASSWORD=1");
    write(&root.join("big.oxs"), vec![b' '; 600 * 1024]);
    write(&root.join("bad.oxs"), [0xff, 0xfe, 0x00, 0x41]);
    write(&root.join("hard_src.oxs"), OK_SRC);
    std::fs::hard_link(root.join("hard_src.oxs"), root.join("hard.oxs")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("secret.env"), root.join("in_link.oxs")).unwrap();
        std::os::unix::fs::symlink(top.join("outside.oxs"), root.join("out_link.oxs")).unwrap();
        std::os::unix::fs::symlink(root.join(".git"), root.join("gitdir")).unwrap();
        let fifo = root.join("pipe.oxs");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: plain libc call on a valid NUL-terminated path.
        unsafe { libc_mkfifo(c.as_ptr(), 0o600) };
    }
    let src = FsPageSource::new(root.canonicalize().unwrap());
    let page = src.resolve(None, "index.thtml", false).unwrap();
    // Only valid when the scratch path has no dot-directory (see BA-S1-07).
    let base_has_dot = root.canonicalize().unwrap().components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    if !base_has_dot {
        assert!(src.load_text_asset(&page, "ok.oxs").is_ok());
        assert!(src.load_text_asset(&page, "sub/ok2.oxs").is_ok());
        assert!(src.load_text_asset(&page, "sub/../ok.oxs").is_ok());
    }
    for bad in [
        "../outside.oxs",
        "sub/../../outside.oxs",
        "/etc/passwd.oxs",
        ".hidden.oxs",
        ".git/x.oxs",
        "secret.env",
        "in_link.oxs",
        "out_link.oxs",
        "pipe.oxs",
        "big.oxs",
        "bad.oxs",
        "hard.oxs",
        "ok.oxs\0.oxs",
        "ok.OXS",
        "%2e%2e/outside.oxs",
        "file:ok.oxs",
        "ok.oxs/",
        "sub\\..\\ok.oxs",
    ] {
        let r = src.load_text_asset(&page, bad);
        assert!(r.is_err(), "`{bad}` loaded: {r:?}");
    }
}

#[cfg(unix)]
extern "C" {
    #[link_name = "mkfifo"]
    fn libc_mkfifo(path: *const std::os::raw::c_char, mode: u32) -> i32;
}

/// Probe: the local-mode index bundles only `.oxs` files a page references, inside the base,
/// never hidden, linked, traversing or unreferenced files.
#[test]
fn probe_local_index_bundles_only_referenced_plain_scripts() {
    let top = scratch("local-bundle");
    let app = top.join("app");
    write(&top.join("outside.oxs"), "OUTSIDE");
    write(&app.join("secret.env"), "PASSWORD=1");
    write(&app.join("ok.oxs"), "OK");
    write(&app.join("unref.oxs"), "UNREF");
    write(&app.join(".h/x.oxs"), "HIDDEN");
    write(&app.join("hard_src.oxs"), "HARD");
    std::fs::hard_link(app.join("hard_src.oxs"), app.join("hard.oxs")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(app.join("secret.env"), app.join("link.oxs")).unwrap();
        std::os::unix::fs::symlink(app.join(".h"), app.join("hdir")).unwrap();
    }
    let page = r#"<screen>
<script lang="oxs" src="ok.oxs" />
<text>x</text></screen>"#;
    write(&app.join("index.thtml"), page);
    for (i, s) in ["../outside.oxs", ".h/x.oxs", "link.oxs", "hard.oxs", "secret.env", "sub/../../outside.oxs"].iter().enumerate() {
        write(
            &app.join(format!("p{i}.thtml")),
            format!(r#"<screen><script lang="oxs" src="{s}" /><text>x</text></screen>"#),
        );
    }
    let bytes = lm::index_json(&app, "index.thtml", false).expect("index");
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let scripts = v["scripts"].as_object().cloned().unwrap_or_default();
    let keys: Vec<&String> = scripts.keys().collect();
    let body = String::from_utf8_lossy(&bytes);
    for leak in ["OUTSIDE", "PASSWORD", "UNREF", "HIDDEN", "HARD"] {
        assert!(!body.contains(leak), "pages.json carries `{leak}` (scripts: {keys:?})");
    }
    assert_eq!(scripts.get("ok.oxs").and_then(|s| s.as_str()), Some("OK"), "{keys:?}");
}

/// BA-S1-10: a symlinked DIRECTORY is followed. `gitdir -> .git` (inside the root) makes
/// `src="gitdir/x.oxs"` load a file from a hidden directory: the hidden-segment check runs on the
/// lexical path and `symlink_metadata` only refuses a symlink in the last component (the module
/// docs promise "symlinks ... are never followed").
#[cfg(unix)]
#[test]
fn ba_s1_10_fs_loader_follows_directory_symlink_into_hidden_dir() {
    let root = scratch("fs-dirlink").join("app");
    write(&root.join("index.thtml"), "<screen><text>x</text></screen>");
    write(&root.join(".git/x.oxs"), OK_SRC);
    std::os::unix::fs::symlink(root.join(".git"), root.join("gitdir")).unwrap();
    let src = FsPageSource::new(root.canonicalize().unwrap());
    let page = src.resolve(None, "index.thtml", false).unwrap();
    let r = src.load_text_asset(&page, "gitdir/x.oxs");
    assert!(r.is_err(), "file in a hidden directory loaded through a directory symlink: {r:?}");
}

/// BA-S1-11: same in the local-mode bundle: `hdir -> .h` puts `.h/x.oxs` into `pages.json`.
#[cfg(unix)]
#[test]
fn ba_s1_11_local_bundle_follows_directory_symlink_into_hidden_dir() {
    let app = scratch("local-dirlink").join("app");
    write(&app.join(".h/x.oxs"), "HIDDEN");
    std::os::unix::fs::symlink(app.join(".h"), app.join("hdir")).unwrap();
    write(&app.join("index.thtml"), r#"<screen><script lang="oxs" src="hdir/x.oxs" /><text>x</text></screen>"#);
    let bytes = lm::index_json(&app, "index.thtml", false).expect("index");
    assert!(!String::from_utf8_lossy(&bytes).contains("HIDDEN"), "pages.json carries a file from a hidden directory");
}
