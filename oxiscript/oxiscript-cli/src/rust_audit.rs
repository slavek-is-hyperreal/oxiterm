//! The `unsafe` audit of linked Rust crates (8.N, BA-8N3-06; the policy input of 8.Capsule).
//!
//! Method (`METHOD`): a token walk, per package of the dependency graph that links into the module.
//! Every `.rs` file of the package (not `build.rs`, `tests/`, `benches/`, `examples/`) is lexed with
//! `proc_macro2`; the walk flags the keyword `unsafe` anywhere in the token tree (so also inside
//! `macro_rules!` bodies, submodules, impls and code behind any `cfg`: `cfg` is not evaluated, which
//! is conservative) and, inside an attribute (`#[...]`, `#![...]`, nested in `cfg_attr(...)`), the
//! names `no_mangle`, `export_name` and `link_section`, which the `unsafe_code` lint counts as unsafe
//! (edition 2024 writes them `#[unsafe(no_mangle)]`, caught by the keyword). Comments and strings are
//! not tokens, so they never count. A file that does not lex, is a symlink or cannot be read counts as
//! unsafe ("unknown", fail closed). Not covered, and printed with the method: code a proc-macro
//! generates (the proc-macro crate's own source is scanned, its output is not expanded).
//!
//! A probe build with `-F unsafe_code` was rejected: cargo passes `--cap-lints allow` to registry
//! dependencies (so the forbid cannot fail them), the toolchain's own path crates use `unsafe`, a
//! failed build stops at the first bad crate, and it needs a full compile on every `oxi check`.
//!
//! This file is also compiled into the `sync_rust_bridge_lock` example (the table of the bundled
//! crates is generated with the same code), so it uses nothing from the rest of the crate.

#![allow(dead_code)] // shared with the sync_rust_bridge_lock example, which uses items the binary does not

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};

/// What the build report prints as the audit method.
pub const METHOD: &str = "token walk v1: `unsafe`, #[no_mangle], #[export_name], #[link_section] in every .rs file of every linked crate; cfg not evaluated; proc-macro output not expanded";

/// Largest file or file count the walk reads before it gives up and answers "unknown".
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FILES: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tri {
    No,
    Yes,
    Unknown,
}

impl Tri {
    pub fn word(self) -> &'static str {
        match self {
            Tri::No => "no",
            Tri::Yes => "yes",
            Tri::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Tri {
        match s {
            "no" => Tri::No,
            "yes" => Tri::Yes,
            _ => Tri::Unknown,
        }
    }
}

/// Result of lexing one source text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenScan {
    /// Lines (1-based) of the keyword `unsafe`.
    pub unsafe_lines: Vec<u32>,
    /// `(line, attribute name)` of `no_mangle` / `export_name` / `link_section` inside an attribute.
    pub symbol_attrs: Vec<(u32, &'static str)>,
}

impl TokenScan {
    pub fn is_unsafe(&self) -> bool {
        !self.unsafe_lines.is_empty() || !self.symbol_attrs.is_empty()
    }
}

fn walk(ts: TokenStream, in_attr: bool, out: &mut TokenScan) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    for (i, tt) in toks.iter().enumerate() {
        match tt {
            TokenTree::Ident(id) => {
                let s = id.to_string();
                let line = u32::try_from(id.span().start().line).unwrap_or(u32::MAX);
                if s == "unsafe" {
                    out.unsafe_lines.push(line);
                } else if in_attr {
                    let which = match s.as_str() {
                        "no_mangle" => Some("no_mangle"),
                        "export_name" => Some("export_name"),
                        "link_section" => Some("link_section"),
                        _ => None,
                    };
                    if let Some(w) = which {
                        out.symbol_attrs.push((line, w));
                    }
                }
            }
            TokenTree::Group(g) => {
                // `#[...]` or `#![...]`: a bracket group right after `#` or `# !`
                let after_hash = |j: usize| matches!(toks.get(j), Some(TokenTree::Punct(p)) if p.as_char() == '#');
                let after_bang = |j: usize| matches!(toks.get(j), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                let attr = g.delimiter() == proc_macro2::Delimiter::Bracket
                    && ((i >= 1 && after_hash(i - 1)) || (i >= 2 && after_bang(i - 1) && after_hash(i - 2)));
                walk(g.stream(), in_attr || attr, out);
            }
            _ => {}
        }
    }
}

/// Lex `src` and walk it. `Err` when it does not lex (callers treat that as unsafe).
pub fn scan_source(src: &str) -> Result<TokenScan, String> {
    let ts: TokenStream = src.parse().map_err(|e| format!("{e}"))?;
    let mut out = TokenScan::default();
    walk(ts, false, &mut out);
    Ok(out)
}

/// Result of scanning one package directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirScan {
    /// `(file relative to the package, line)`, first few only.
    pub unsafe_at: Vec<(String, u32)>,
    pub unsafe_count: usize,
    pub symbol_count: usize,
    /// Files that could not be judged (do not lex, symlink, unreadable, too big).
    pub unknown: Vec<String>,
    pub files: usize,
}

impl DirScan {
    pub fn verdict(&self) -> Tri {
        if self.unsafe_count > 0 || self.symbol_count > 0 {
            Tri::Yes
        } else if !self.unknown.is_empty() {
            Tri::Unknown
        } else {
            Tri::No
        }
    }
    /// Short places for the report: `src/lib.rs:12`, at most 3.
    pub fn places(&self) -> Vec<String> {
        let mut v: Vec<String> = self.unsafe_at.iter().take(3).map(|(f, l)| format!("{f}:{l}")).collect();
        for u in self.unknown.iter().take(3usize.saturating_sub(v.len())) {
            v.push(format!("{u} (unknown)"));
        }
        v
    }
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "unsafe_at": self.unsafe_at.iter().map(|(f, l)| serde_json::json!([f, l])).collect::<Vec<_>>(),
            "unsafe_count": self.unsafe_count,
            "symbol_count": self.symbol_count,
            "unknown": self.unknown,
            "files": self.files,
        })
    }
    fn from_json(v: &serde_json::Value) -> Option<DirScan> {
        let unsafe_at = v
            .get("unsafe_at")?
            .as_array()?
            .iter()
            .filter_map(|e| Some((e.get(0)?.as_str()?.to_string(), u32::try_from(e.get(1)?.as_u64()?).ok()?)))
            .collect();
        Some(DirScan {
            unsafe_at,
            unsafe_count: usize::try_from(v.get("unsafe_count")?.as_u64()?).ok()?,
            symbol_count: usize::try_from(v.get("symbol_count")?.as_u64()?).ok()?,
            unknown: v.get("unknown")?.as_array()?.iter().filter_map(|s| s.as_str().map(str::to_string)).collect(),
            files: usize::try_from(v.get("files")?.as_u64()?).ok()?,
        })
    }
}

fn is_rs(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

fn skip_top_level(name: &str) -> bool {
    matches!(name, "tests" | "benches" | "examples" | "target" | ".git")
}

fn scan_dir_into(dir: &Path, root: &Path, top: bool, out: &mut DirScan) {
    let Ok(rd) = fs::read_dir(dir) else {
        out.unknown.push(format!("{} (unreadable)", rel(dir, root)));
        return;
    };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(fs::DirEntry::file_name);
    for ent in ents {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().to_string();
        let Ok(md) = fs::symlink_metadata(&p) else {
            out.unknown.push(rel(&p, root));
            continue;
        };
        let ft = md.file_type();
        if ft.is_symlink() {
            // never followed; a symlinked .rs file or directory could hide anything
            if is_rs(&name) || !name.contains('.') {
                out.unknown.push(format!("{} (symlink)", rel(&p, root)));
            }
        } else if ft.is_dir() {
            if top && skip_top_level(&name) {
                continue;
            }
            scan_dir_into(&p, root, false, out);
        } else if ft.is_file() && is_rs(&name) {
            if top && name == "build.rs" {
                continue;
            }
            if out.files >= MAX_FILES || md.len() > MAX_FILE_BYTES {
                out.unknown.push(format!("{} (too big)", rel(&p, root)));
                continue;
            }
            out.files += 1;
            let r = rel(&p, root);
            match fs::read_to_string(&p) {
                Ok(src) => match scan_source(&src) {
                    Ok(s) => {
                        out.unsafe_count += s.unsafe_lines.len();
                        out.symbol_count += s.symbol_attrs.len();
                        let mut lines: Vec<u32> = s.unsafe_lines.clone();
                        lines.extend(s.symbol_attrs.iter().map(|(l, _)| *l));
                        lines.sort_unstable();
                        for l in lines.into_iter().take(3) {
                            if out.unsafe_at.len() < 8 {
                                out.unsafe_at.push((r.clone(), l));
                            }
                        }
                    }
                    Err(_) => out.unknown.push(format!("{r} (does not lex)")),
                },
                Err(_) => out.unknown.push(format!("{r} (not readable as UTF-8)")),
            }
        }
    }
}

fn rel(p: &Path, root: &Path) -> String {
    p.strip_prefix(root)
        .map_or_else(|_| p.display().to_string(), |r| r.to_string_lossy().replace('\\', "/"))
}

/// Scan every `.rs` file under `dir` (a package directory).
pub fn scan_dir(dir: &Path) -> DirScan {
    let mut out = DirScan::default();
    scan_dir_into(dir, dir, true, &mut out);
    out
}

/// Where a package comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Registry,
    Path,
    Other,
}

/// The audit of one package of the linked graph.
#[derive(Clone, Debug)]
pub struct PkgAudit {
    pub name: String,
    pub version: String,
    pub source: Source,
    pub checksum: Option<String>,
    pub uses_unsafe: Tri,
    pub places: Vec<String>,
    pub proc_macro: bool,
    pub build_script: bool,
    /// The package at the root of the graph (the local crate itself).
    pub root: bool,
}

impl PkgAudit {
    pub fn key(&self) -> String {
        format!("{} {}", self.name, self.version)
    }
}

/// `(name, version) -> checksum` of a Cargo.lock, by a plain line scan (no TOML dependency needed).
pub fn lock_checksums(lock: &str) -> HashMap<(String, String), String> {
    let mut out = HashMap::new();
    let (mut name, mut version, mut sum) = (None::<String>, None::<String>, None::<String>);
    let mut flush = |name: &mut Option<String>, version: &mut Option<String>, sum: &mut Option<String>| {
        if let (Some(n), Some(v), Some(c)) = (name.take(), version.take(), sum.take()) {
            out.insert((n, v), c);
        }
        *name = None;
        *version = None;
        *sum = None;
    };
    for line in lock.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            flush(&mut name, &mut version, &mut sum);
        } else if let Some(v) = line.strip_prefix("name = ") {
            name = Some(v.trim_matches('"').to_string());
        } else if let Some(v) = line.strip_prefix("version = ") {
            if name.is_some() {
                version = Some(v.trim_matches('"').to_string());
            }
        } else if let Some(v) = line.strip_prefix("checksum = ") {
            sum = Some(v.trim_matches('"').to_string());
        }
    }
    flush(&mut name, &mut version, &mut sum);
    out
}

/// A registry package scan is a pure function of (name, version, checksum), so it is cached on disk.
fn cached_scan(cache: Option<&Path>, p: &PkgAudit, dir: &Path) -> DirScan {
    let key = match (&p.source, &p.checksum, cache) {
        (Source::Registry, Some(c), Some(root)) if c.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let safe: String = p.key().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '.' { ch } else { '_' }).collect();
            Some(root.join(format!("{safe}-{}.json", c.chars().take(16).collect::<String>())))
        }
        _ => None,
    };
    if let Some(path) = &key {
        if let Some(hit) = fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| DirScan::from_json(&v)) {
            return hit;
        }
    }
    let scan = scan_dir(dir);
    if let Some(path) = key {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, scan.to_json().to_string());
    }
    scan
}

fn pkg_kinds(p: &serde_json::Value) -> (bool, bool) {
    let mut build = false;
    let mut pm = false;
    if let Some(ts) = p.get("targets").and_then(serde_json::Value::as_array) {
        for t in ts {
            for k in t.get("kind").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str) {
                build |= k == "custom-build";
                pm |= k == "proc-macro";
            }
        }
    }
    (build, pm)
}

/// The packages that link into the module, from `cargo metadata` output: the root package and everything
/// reachable through normal dependencies (build-dependencies and dev-dependencies do not link, and
/// the walk does not descend into a proc-macro, whose own dependencies run only at build time).
/// Each is scanned with [`scan_dir`]; registry packages through `cache`.
pub fn audit_graph(meta: &serde_json::Value, root_name: &str, sums: &HashMap<(String, String), String>, cache: Option<&Path>) -> Vec<PkgAudit> {
    let pkgs: HashMap<&str, &serde_json::Value> = meta
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p.get("id")?.as_str()?, p)))
        .collect();
    let nodes: HashMap<&str, &serde_json::Value> = meta
        .get("resolve")
        .and_then(|r| r.get("nodes"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n.get("id")?.as_str()?, n)))
        .collect();
    let root_id = meta
        .get("resolve")
        .and_then(|r| r.get("root"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| pkgs.iter().find(|(_, p)| p.get("name").and_then(serde_json::Value::as_str) == Some(root_name)).map(|(id, _)| (*id).to_string()));
    let Some(root_id) = root_id else { return Vec::new() };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut stack = vec![root_id.clone()];
    let mut out = Vec::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(p) = pkgs.get(id.as_str()) else { continue };
        let name = p.get("name").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        let version = p.get("version").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        let source = match p.get("source").and_then(serde_json::Value::as_str) {
            None => Source::Path,
            Some(s) if s.starts_with("registry+") || s.starts_with("sparse+") => Source::Registry,
            Some(_) => Source::Other,
        };
        let (build_script, proc_macro) = pkg_kinds(p);
        let dir: PathBuf = p
            .get("manifest_path")
            .and_then(serde_json::Value::as_str)
            .and_then(|m| Path::new(m).parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let checksum = sums.get(&(name.clone(), version.clone())).cloned();
        let mut pa = PkgAudit { name, version, source, checksum, uses_unsafe: Tri::Unknown, places: Vec::new(), proc_macro, build_script, root: id == root_id };
        let scan = if dir.as_os_str().is_empty() { DirScan { unknown: vec!["(no manifest path)".to_string()], ..DirScan::default() } } else { cached_scan(cache, &pa, &dir) };
        pa.uses_unsafe = scan.verdict();
        pa.places = scan.places();
        out.push(pa);
        if proc_macro && id != root_id {
            continue;
        }
        if let Some(node) = nodes.get(id.as_str()) {
            for d in node.get("deps").and_then(serde_json::Value::as_array).into_iter().flatten() {
                let normal = d
                    .get("dep_kinds")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|ks| ks.iter().any(|k| k.get("kind").is_none_or(serde_json::Value::is_null)));
                if normal {
                    if let Some(dep) = d.get("pkg").and_then(serde_json::Value::as_str) {
                        stack.push(dep.to_string());
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| (a.name.as_str(), a.version.as_str()).cmp(&(b.name.as_str(), b.version.as_str())));
    out
}

/// Names (with versions when several) of the packages with `unsafe` or an unknown verdict.
pub fn unsafe_names(pkgs: &[&PkgAudit]) -> Vec<String> {
    let mut v: Vec<String> = pkgs
        .iter()
        .filter(|p| p.uses_unsafe != Tri::No)
        .map(|p| if p.uses_unsafe == Tri::Unknown { format!("{} (unknown)", p.name) } else { p.name.clone() })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The packages of `graph` that need an explicit choice: unsafe or unknown, and not vetted.
pub fn unvetted_unsafe<'a>(graph: &'a [PkgAudit], vetted: &dyn Fn(&PkgAudit) -> bool) -> Vec<&'a PkgAudit> {
    graph.iter().filter(|p| p.uses_unsafe != Tri::No && !vetted(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(src: &str) -> TokenScan {
        scan_source(src).expect("lexes")
    }

    #[test]
    fn plain_code_and_comments_and_strings_are_not_unsafe() {
        let t = s("// unsafe in a comment\n/* unsafe */\nfn f() -> &'static str { \"unsafe\" }\n/// unsafe doc\npub fn g() {}\nfn r#unsafe() {}\n");
        assert!(!t.is_unsafe(), "{t:?}");
    }

    #[test]
    fn unsafe_in_a_submodule_an_impl_a_trait_and_a_block() {
        assert!(s("mod m { pub mod n { pub fn f(p: *const u8) -> u8 { unsafe { *p } } } }").is_unsafe());
        assert!(s("struct S; impl S { fn f(&self) { let _ = unsafe { 1 }; } }").is_unsafe());
        assert!(s("unsafe trait T {} unsafe impl T for u8 {}").is_unsafe());
        assert!(s("extern \"C\" { fn abs(x: i32) -> i32; } fn f() -> i32 { unsafe { abs(1) } }").is_unsafe());
    }

    #[test]
    fn unsafe_inside_macro_rules_bodies_and_macro_arguments() {
        assert!(s("macro_rules! m { () => { unsafe { core::hint::unreachable_unchecked() } }; }").is_unsafe());
        assert!(s("fn f() { some_macro!(a, unsafe { b }); }").is_unsafe());
        assert!(!s("macro_rules! m { () => { 1 + 1 }; }").is_unsafe());
    }

    #[test]
    fn unsafe_behind_cfg_counts_because_cfg_is_not_evaluated() {
        assert!(s("#[cfg(target_os = \"nonexistent\")] fn f() { unsafe {} }").is_unsafe());
        assert!(s("#[cfg(any())] mod m { pub fn f() { unsafe {} } }").is_unsafe());
    }

    #[test]
    fn raw_symbol_attributes_everywhere_count() {
        let t = s("struct S; impl S { #[no_mangle] pub extern \"C\" fn evil() {} }");
        assert_eq!(t.symbol_attrs.len(), 1, "{t:?}");
        assert!(s("#[export_name = \"x\"] static X: u8 = 0;").is_unsafe());
        assert!(s("#[link_section = \".x\"] static X: u8 = 0;").is_unsafe());
        assert!(s("#[cfg_attr(all(), no_mangle)] pub extern \"C\" fn f() {}").is_unsafe());
        assert!(s("#![allow(unused)] #[unsafe(no_mangle)] pub extern \"C\" fn f() {}").is_unsafe());
        assert!(s("macro_rules! m { () => { #[no_mangle] pub extern \"C\" fn f() {} }; }").is_unsafe());
        // the same words outside an attribute are ordinary identifiers
        assert!(!s("fn no_mangle() {} fn export_name() {} fn link_section() {}").is_unsafe());
    }

    #[test]
    fn a_file_that_does_not_lex_is_an_error_not_a_pass() {
        assert!(scan_source("fn f( { \"unterminated").is_err());
    }

    #[test]
    fn lock_checksums_reads_name_version_checksum() {
        let t = "[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nchecksum = \"ab12\"\n\n[[package]]\nname = \"b\"\nversion = \"2.0.0\"\n";
        let m = lock_checksums(t);
        assert_eq!(m.get(&("a".into(), "1.0.0".into())).map(String::as_str), Some("ab12"));
        assert!(!m.contains_key(&("b".into(), "2.0.0".into())));
    }

    #[test]
    fn graph_audit_finds_unsafe_in_a_dependency_and_skips_proc_macro_deps_and_build_deps() {
        let base = std::env::temp_dir().join(format!("oxi-audit-graph-{}", std::process::id()));
        let mk = |name: &str, src: &str| {
            let d = base.join(name);
            fs::create_dir_all(d.join("src")).unwrap();
            fs::write(d.join("src/lib.rs"), src).unwrap();
            fs::write(d.join("build.rs"), "fn main() { unsafe {} }").unwrap();
            d.join("Cargo.toml").to_string_lossy().to_string()
        };
        let (root, dep, pm, bdep) = (mk("root", "pub fn f() {}"), mk("dep", "pub fn g(p: *const u8) -> u8 { unsafe { *p } }"), mk("pm", "pub fn h() {}"), mk("bdep", "unsafe fn z() {}"));
        let pkg = |id: &str, mp: &str, kind: &str| serde_json::json!({"id": id, "name": id, "version": "0.1.0", "source": null, "manifest_path": mp, "targets": [{"kind": [kind]}]});
        let meta = serde_json::json!({
            "packages": [pkg("root", &root, "lib"), pkg("dep", &dep, "lib"), pkg("pm", &pm, "proc-macro"), pkg("bdep", &bdep, "lib")],
            "resolve": {"root": "root", "nodes": [
                {"id": "root", "deps": [
                    {"pkg": "dep", "dep_kinds": [{"kind": null}]},
                    {"pkg": "pm", "dep_kinds": [{"kind": null}]},
                    {"pkg": "bdep", "dep_kinds": [{"kind": "build"}]}]},
                {"id": "dep", "deps": []},
                {"id": "pm", "deps": [{"pkg": "bdep", "dep_kinds": [{"kind": null}]}]},
                {"id": "bdep", "deps": []}]},
        });
        let g = audit_graph(&meta, "root", &HashMap::new(), None);
        let names: Vec<&str> = g.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["dep", "pm", "root"], "build-dep and the proc-macro's deps do not link: {names:?}");
        let by = |n: &str| g.iter().find(|p| p.name == n).unwrap();
        assert_eq!(by("dep").uses_unsafe, Tri::Yes, "the build.rs of a package is not scanned, its src is");
        assert_eq!(by("root").uses_unsafe, Tri::No);
        assert_eq!(unsafe_names(&g.iter().collect::<Vec<_>>()), ["dep"]);
        let _ = fs::remove_dir_all(&base);
    }
}
