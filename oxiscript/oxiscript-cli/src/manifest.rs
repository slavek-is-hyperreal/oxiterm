//! `oxi.toml` parsing: self-contained (only `toml` and `oxiscript_abi`) so the coverage-guided fuzz target
//! (`fuzz/`, 8.Fuzz) can include this file by path without the rest of the CLI.

use oxiscript_abi::limits::{LimitsRequest, RawValue};
use std::sync::Mutex;

pub const MANIFEST: &str = "oxi.toml";

/// Parsed `oxi.toml` (only what the tools need today).
#[derive(Debug, Clone, Default)]
#[allow(dead_code)] // `version` is not read yet
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// `host:` interfaces `main` receives, in parameter order (`host:log@1`).
    pub needs: Vec<String>,
    /// Optional default compilation target (`[package] target = "web"`); `--target` overrides it.
    pub target: Option<oxiscript_abi::target::Target>,
    /// Rust crates the program may link (`[rust] crates = ["regex", "./crates/geom"]`): the conscious opt-in
    /// (8.N slice 2). Import specs without the `rust:` prefix; empty when the table is absent.
    pub rust_crates: Vec<String>,
    /// Local crates (`[rust] allow_unsafe_link = ["./crates/x"]`) that may link into the module although they (or a
    /// dependency) contain `unsafe`: the explicit choice 8.Capsule asks for. Each entry must also be in `crates`.
    pub allow_unsafe_link: Vec<String>,
    /// `[limits]`: the resource request of the project (stage 8.Lim). A request, never a grant.
    pub limits: Option<oxiscript_abi::limits::LimitsRequest>,
}

/// Keys `[package]` understands (`edition` is accepted for the templates, not yet used).
const KNOWN_PACKAGE_KEYS: &[&str] = &["name", "version", "edition", "needs", "target"];

pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let t: toml::Table = text.parse().map_err(|e| format!("{e}"))?;
    let pkg = t
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or("missing [package] table")?;
    // Unknown keys are ignored but reported (a wrong-case `Target` must not pass silently).
    for k in t.keys().filter(|k| !matches!(k.as_str(), "package" | "rust" | "limits")) {
        note(format!("{MANIFEST}: unknown table `[{k}]` is ignored"));
    }
    for k in pkg.keys().filter(|k| !KNOWN_PACKAGE_KEYS.contains(&k.as_str())) {
        note(format!(
            "{MANIFEST}: unknown key `{k}` in [package] is ignored (known: {})",
            KNOWN_PACKAGE_KEYS.join(", ")
        ));
    }
    let get = |k: &str| -> Result<String, String> {
        pkg.get(k)
            .and_then(toml::Value::as_str)
            .map(str::to_string)
            .ok_or(format!("[package] needs a string `{k}`"))
    };
    let mut needs = Vec::new();
    if let Some(v) = pkg.get("needs") {
        let arr = v.as_array().ok_or("[package] `needs` must be an array of strings")?;
        for x in arr {
            needs.push(
                x.as_str()
                    .ok_or("`needs` must be an array of strings")?
                    .to_string(),
            );
        }
    }
    let target = match pkg.get("target") {
        None => None,
        Some(v) => {
            let s = v.as_str().ok_or("[package] `target` must be a string")?;
            Some(oxiscript_abi::target::Target::parse(s).ok_or(format!("[package] `target` is `{s}`, expected device, web or server"))?)
        }
    };
    let mut rust_crates = Vec::new();
    if let Some(r) = t.get("rust") {
        let r = r.as_table().ok_or("[rust] must be a table")?;
        for k in r.keys().filter(|k| !matches!(k.as_str(), "crates" | "inline" | "allow_unsafe_link")) {
            note(format!("{MANIFEST}: unknown key `{k}` in [rust] is ignored (known: crates, inline, allow_unsafe_link)"));
        }
        if let Some(v) = r.get("inline") {
            let allow = v.as_bool().ok_or("[rust] `inline` must be a boolean")?;
            if allow && !rust_crates.iter().any(|e| e == "inline") {
                rust_crates.push("inline".to_string());
            }
        }
        if let Some(v) = r.get("crates") {
            for x in v.as_array().ok_or("[rust] `crates` must be an array of strings")? {
                let c = x.as_str().ok_or("[rust] `crates` must be an array of strings")?;
                let c = c.strip_prefix("rust:").unwrap_or(c);
                if c.is_empty() || c.len() > 128 || !c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/')) {
                    return Err(format!("[rust] `crates` entry {c:?} is not a crate name (letters, digits, _ - . /)"));
                }
                if !rust_crates.iter().any(|e| e == c) {
                    rust_crates.push(c.to_string());
                }
            }
        }
    }
    let mut allow_unsafe_link = Vec::new();
    if let Some(v) = t.get("rust").and_then(|r| r.get("allow_unsafe_link")) {
        for x in v.as_array().ok_or("[rust] `allow_unsafe_link` must be an array of strings")? {
            let c = x.as_str().ok_or("[rust] `allow_unsafe_link` must be an array of strings")?;
            let c = c.strip_prefix("rust:").unwrap_or(c);
            if !c.starts_with("./") {
                return Err(format!("[rust] `allow_unsafe_link` entry {c:?} must name a local crate (`./crates/<name>`); the bundled crates are vetted and need no choice"));
            }
            if !rust_crates.iter().any(|e| e == c) {
                return Err(format!("[rust] `allow_unsafe_link` entry {c:?} is not in `crates`: opt the crate in first"));
            }
            if !allow_unsafe_link.iter().any(|e| e == c) {
                allow_unsafe_link.push(c.to_string());
            }
        }
    }
    let limits = match t.get("limits") {
        None => None,
        Some(v) => parse_table(v.as_table().ok_or("OXS-E0430: `limits` must be a table: [limits]")?)?,
    };
    Ok(Manifest {
        limits,
        name: get("name")?,
        version: get("version")?,
        needs,
        target,
        rust_crates,
        allow_unsafe_link,
    })
}

static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Tell the user (stderr, once) and remember for the JSON `notes` field that something was skipped
/// or replaced. Notes never change the exit code.
pub fn note(msg: String) {
    let msg = oxiscript_abi::sanitize::sanitize_terminal(&msg);
    let mut n = NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !n.contains(&msg) {
        {
            use std::io::Write;
            let _ = writeln!(std::io::stderr().lock(), "note: {msg}");
        }
        n.push(msg);
    }
}

/// Forget the collected notes (the fuzz target calls it after every input: the list is process-global and
/// would otherwise grow without bound).
#[allow(dead_code)]
pub fn clear_notes() {
    NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

/// Notes collected so far (for the JSON report).
pub fn notes() -> Vec<String> {
    NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// `[limits]` of `oxi.toml` into a request. Strict: unknown keys, wrong types, zero, negative and
/// oversized values are errors (`OXS-E0430`), never silently ignored.
pub fn parse_table(t: &toml::Table) -> Result<Option<LimitsRequest>, String> {
    let mut r = LimitsRequest::default();
    for (k, v) in t {
        let raw = match v {
            toml::Value::Integer(i) if *i < 0 => RawValue::Negative,
            toml::Value::Integer(i) => RawValue::Int(u64::try_from(*i).ok()),
            toml::Value::String(s) => RawValue::Str(s.clone()),
            toml::Value::Float(_) => RawValue::Other("a float"),
            toml::Value::Boolean(_) => RawValue::Other("a boolean"),
            toml::Value::Datetime(_) => RawValue::Other("a date"),
            toml::Value::Array(_) => RawValue::Other("an array"),
            toml::Value::Table(_) => RawValue::Other("a table"),
        };
        r.set_manifest_key(k, &raw).map_err(|e| format!("OXS-E0430: [limits]: {e}"))?;
    }
    r.validate().map_err(|e| format!("OXS-E0430: [limits]: {e}"))?;
    Ok(Some(r).filter(|r| !r.is_empty()))
}

