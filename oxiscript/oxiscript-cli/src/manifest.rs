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
    /// `[capsules]`: sealed Wasm modules the program may call (stage 8.Capsule). Declaring one is the conscious
    /// opt-in (like `[rust]`): a program that imports `host:capsule_<name>` without it is refused (`OXS-E0440`).
    pub capsules: Vec<CapsuleDecl>,
    /// `[runtime] choice_log = false` turns the recording of explicit choices off (stage 8.4, AS-61). `None` = the
    /// default (on). Only a network of isolates (`host:iso`) has choices to record.
    pub choice_log: Option<bool>,
    /// `[isolates] entries = ["handleConn"]`: exported functions of the entry module that are isolate entries, the
    /// same as `@isolate_entry` on them (stage 8.4, D-64). Empty when the table is absent.
    pub isolates: Vec<String>,
    /// `[limits.connection]`: what every child isolate (one per connection in a server) may use; a request that
    /// the operator's own limits can lower (stage 8.4 G3, D-64). `None` = children run under the program's request
    /// like the root does.
    pub connection: Option<ConnectionLimits>,
}

/// `[limits.connection]` of `oxi.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionLimits {
    /// Instructions per guest call of a child.
    pub fuel: Option<u64>,
    /// MiB of memory of a child.
    pub memory_mib: Option<u32>,
    /// Milliseconds a child may spend running (inside its turns; waiting for the network is not running).
    pub time_ms: Option<u64>,
}

/// One `[capsules] name = { wasm = "...", wit = "...", limits = { ... }, needs = [...] }` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapsuleDecl {
    pub name: String,
    /// Project-relative path of the core Wasm module.
    pub wasm: String,
    /// Project-relative path of the WIT file that describes its exports.
    pub wit: String,
    /// The capsule's own limits; `None` = the capsule default.
    pub fuel: Option<u64>,
    pub memory_mib: Option<u32>,
    pub time_ms: Option<u64>,
    pub payload: Option<u32>,
    /// Capabilities handed to the capsule (this slice: only `log`).
    pub needs: Vec<String>,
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
    for k in t.keys().filter(|k| !matches!(k.as_str(), "package" | "rust" | "limits" | "capsules" | "runtime" | "isolates")) {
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
    let (limits, connection) = match t.get("limits") {
        None => (None, None),
        Some(v) => {
            let mut table = v.as_table().ok_or("OXS-E0430: `limits` must be a table: [limits]")?.clone();
            let conn = table.remove("connection");
            (parse_table(&table)?, conn.map(|c| parse_connection(&c)).transpose()?)
        }
    };
    let capsules = match t.get("capsules") {
        None => Vec::new(),
        Some(v) => parse_capsules(v.as_table().ok_or("OXS-E0441: `capsules` must be a table: [capsules]")?)?,
    };
    let mut isolates: Vec<String> = Vec::new();
    if let Some(i) = t.get("isolates") {
        let i = i.as_table().ok_or("[isolates] must be a table: [isolates] entries = [\"handleConn\"]")?;
        if let Some(k) = i.keys().find(|k| k.as_str() != "entries") {
            return Err(format!("[isolates] unknown key `{k}` (known: entries)"));
        }
        if let Some(v) = i.get("entries") {
            for x in v.as_array().ok_or("[isolates] `entries` must be an array of strings")? {
                let n = x.as_str().ok_or("[isolates] `entries` must be an array of strings")?;
                if n.is_empty() || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || n.as_bytes()[0].is_ascii_digit() {
                    return Err(format!("[isolates] entry {n:?} is not a function name (letters, digits and `_`)"));
                }
                if isolates.iter().any(|e| e == n) {
                    return Err(format!("[isolates] entry `{n}` is listed twice"));
                }
                isolates.push(n.to_string());
            }
        }
    }
    let mut choice_log = None;
    if let Some(r) = t.get("runtime") {
        let r = r.as_table().ok_or("[runtime] must be a table")?;
        for k in r.keys().filter(|k| k.as_str() != "choice_log") {
            note(format!("{MANIFEST}: unknown key `{k}` in [runtime] is ignored (known: choice_log)"));
        }
        if let Some(v) = r.get("choice_log") {
            choice_log = Some(v.as_bool().ok_or("[runtime] `choice_log` must be a boolean")?);
        }
    }
    Ok(Manifest {
        connection,
        isolates,
        choice_log,
        capsules,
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

/// `[limits.connection]`: `fuel`, `memory` (MiB) with the rules of `[limits]`, and `time_ms`. Never `"unlimited"`
/// fuel: a child that may run for ever is what the limit is there to prevent.
fn parse_connection(v: &toml::Value) -> Result<ConnectionLimits, String> {
    let t = v.as_table().ok_or("OXS-E0430: `[limits.connection]` must be a table")?;
    let mut rest = toml::Table::new();
    let mut time_ms = None;
    for (k, x) in t {
        match k.as_str() {
            "fuel" | "memory" => {
                rest.insert(k.clone(), x.clone());
            }
            "time_ms" => match x.as_integer() {
                Some(n) if (1..=86_400_000).contains(&n) => time_ms = Some(n as u64),
                _ => return Err("OXS-E0430: [limits.connection]: `time_ms` must be a whole number of milliseconds from 1 to 86400000".to_string()),
            },
            other => return Err(format!("OXS-E0430: [limits.connection]: unknown key `{other}` (known: fuel, memory, time_ms)")),
        }
    }
    let r = parse_table(&rest).map_err(|e| e.replace("[limits]:", "[limits.connection]:"))?.unwrap_or_default();
    if matches!(r.fuel, Some(oxiscript_abi::limits::FuelRequest::Unlimited)) {
        return Err("OXS-E0430: [limits.connection]: `fuel` cannot be \"unlimited\" (a connection isolate is the thing the limit protects the server from)".to_string());
    }
    let fuel = match r.fuel {
        Some(oxiscript_abi::limits::FuelRequest::Finite(n)) => Some(n),
        _ => None,
    };
    Ok(ConnectionLimits { fuel, memory_mib: r.memory_mib, time_ms })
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


/// A project-relative path with the given extension: no absolute path, no `..`, no backslash or NUL.
fn capsule_path(cap: &str, key: &str, v: &toml::Value, ext: &str) -> Result<String, String> {
    let p = v.as_str().ok_or(format!("OXS-E0441: [capsules.{cap}] `{key}` must be a string"))?;
    let p = p.strip_prefix("./").unwrap_or(p);
    let bad = p.is_empty() || p.len() > 256 || p.starts_with('/') || p.contains('\\') || p.contains('\0') || p.split('/').any(|c| c.is_empty() || c == ".." || c == ".") || !p.ends_with(ext);
    if bad {
        return Err(format!("OXS-E0441: [capsules.{cap}] `{key}` = {p:?} must be a relative path inside the project ending in `{ext}` (no `..`, no absolute path)"));
    }
    Ok(p.to_string())
}

/// `[capsules]`: strict, like `[limits]`. Unknown keys, wrong types, out-of-range limits and bad names are errors.
fn parse_capsules(t: &toml::Table) -> Result<Vec<CapsuleDecl>, String> {
    let mut out = Vec::new();
    if t.len() > 16 {
        return Err("OXS-E0441: at most 16 capsules per project".into());
    }
    for (name, v) in t {
        let valid = (1..=32).contains(&name.len())
            && name.as_bytes()[0].is_ascii_lowercase()
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return Err(format!("OXS-E0441: capsule name {name:?} must be lower-case letters, digits and `_`, starting with a letter (at most 32)"));
        }
        let e = v.as_table().ok_or(format!("OXS-E0441: [capsules] `{name}` must be a table: {name} = {{ wasm = \"...\", wit = \"...\" }}"))?;
        if let Some(k) = e.keys().find(|k| !matches!(k.as_str(), "wasm" | "wit" | "limits" | "needs")) {
            return Err(format!("OXS-E0441: [capsules.{name}] unknown key `{k}` (known: wasm, wit, limits, needs)"));
        }
        let wasm = capsule_path(name, "wasm", e.get("wasm").ok_or(format!("OXS-E0441: [capsules.{name}] needs `wasm`"))?, ".wasm")?;
        let wit = capsule_path(name, "wit", e.get("wit").ok_or(format!("OXS-E0441: [capsules.{name}] needs `wit`"))?, ".wit")?;
        let mut d = CapsuleDecl { name: name.clone(), wasm, wit, fuel: None, memory_mib: None, time_ms: None, payload: None, needs: Vec::new() };
        if let Some(l) = e.get("limits") {
            let l = l.as_table().ok_or(format!("OXS-E0441: [capsules.{name}] `limits` must be a table"))?;
            for (k, v) in l {
                let n = v.as_integer().filter(|n| *n > 0).ok_or(format!("OXS-E0441: [capsules.{name}.limits] `{k}` must be a positive whole number"))?;
                let n = u64::try_from(n).unwrap_or(0);
                match k.as_str() {
                    "fuel" => d.fuel = Some(n),
                    "memory" => d.memory_mib = Some(u32::try_from(n).map_err(|_| format!("OXS-E0441: [capsules.{name}.limits] `memory` is too large"))?),
                    "time_ms" => d.time_ms = Some(n),
                    "payload" => d.payload = Some(u32::try_from(n).map_err(|_| format!("OXS-E0441: [capsules.{name}.limits] `payload` is too large"))?),
                    other => return Err(format!("OXS-E0441: [capsules.{name}.limits] unknown key `{other}` (known: fuel, memory (MiB), time_ms, payload (bytes))")),
                }
            }
        }
        if let Some(n) = e.get("needs") {
            for x in n.as_array().ok_or(format!("OXS-E0441: [capsules.{name}] `needs` must be an array of strings"))? {
                let s = x.as_str().ok_or(format!("OXS-E0441: [capsules.{name}] `needs` must be an array of strings"))?;
                if s != "log" {
                    return Err(format!("OXS-E0441: [capsules.{name}] `needs` entry {s:?} is not available (this slice can grant a capsule only \"log\")"));
                }
                if !d.needs.iter().any(|x| x == s) {
                    d.needs.push(s.to_string());
                }
            }
        }
        out.push(d);
    }
    Ok(out)
}
