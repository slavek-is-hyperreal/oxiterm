//! `OxiScript` playground: the compiler compiled to wasm32 for the website.
//!
//! The pure functions ([`check_json`], [`format_json`], [`apply_fix_json`], [`explain_json`],
//! [`hosts_json`]) work on native targets too (tests, CI). The `#[wasm_bindgen]` wrappers are
//! one-liners over them. All results are JSON strings (one boundary type, no struct glue).
//!
//! Offsets: the compiler counts UTF-8 bytes, a browser `<textarea>` counts UTF-16 code units.
//! Every range returned here is UTF-16 (`start`/`end`) plus 1-based line/column. Fixes are
//! applied in Rust ([`apply_fix_json`]), never by the page, so byte offsets never leave this crate.
//!
//! # Compile + run (feature `run`, module `run`)
//! `run_json(src, fuel)` compiles with `oxiscript-lower` and runs the module in `oxiscript-runtime`
//! (wasmi, compiled into this wasm), so the browser worker and `oxi run` execute programs the same way
//! with the same fuel limits. The page runs it in a Web Worker and terminates the worker on timeout.
#![deny(unsafe_code)]

use oxiscript_abi::codes;
use oxiscript_abi::idl::{self, Interface};
use oxiscript_abi::sanitize::sanitize_terminal;
use oxiscript_check::{check_source, CheckOptions};
use oxiscript_syntax::{apply_edits, Diagnostic, FileId, LineIndex, TextEdit};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[cfg(feature = "run")]
pub mod run;

/// Most source bytes the playground accepts (the page also caps its textarea).
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

pub(crate) fn host_interfaces() -> Vec<Interface> {
    let mut v = idl::parse(idl::EXAMPLE_LOG_IDL).unwrap_or_default();
    v.extend(idl::parse(idl::EXAMPLE_STATE_IDL).unwrap_or_default());
    v.extend(idl::parse(idl::UI_IDL).unwrap_or_default());
    v.extend(idl::parse(idl::STORAGE_IDL).unwrap_or_default());
    v.extend(idl::parse(idl::HTTP_IDL).unwrap_or_default());
    v.extend(idl::parse(idl::CANVAS_IDL).unwrap_or_default());
    v
}

/// The playground's operator config for linked Rust crates (8.N slice 2): off unless the embedding Rust program
/// calls `configure_rust` once at start-up. It is deliberately not a `wasm_bindgen` export and never read from
/// the source being checked, so a playground page cannot grant itself `rust:` crates, and the main attribute
/// `@rust(...)` does not count here.
static RUST_POLICY: std::sync::OnceLock<oxiscript_check::RustPolicy> = std::sync::OnceLock::new();

/// Allow the named Rust crates (`regex`, ...) in this process's playground. Returns false when already configured.
pub fn configure_rust(crates: &[&str]) -> bool {
    RUST_POLICY.set(oxiscript_check::RustPolicy::allow(crates.iter().copied())).is_ok()
}

/// Default ceiling on compiled `.wasm` module size in the playground (8 MiB, D-61).
pub const DEFAULT_MAX_MODULE_BYTES: usize = 8 << 20;

static MAX_MODULE_BYTES: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();

/// Configure the playground's module size limit (`None` disables the limit; default `Some(8 << 20)`).
/// Returns `false` when already configured. Deliberately not a `wasm_bindgen` export (operator-only).
pub fn configure_max_module_bytes(limit: Option<usize>) -> bool {
    MAX_MODULE_BYTES.set(limit).is_ok()
}

#[cfg(feature = "run")]
pub(crate) fn default_max_module_bytes() -> Option<usize> {
    *MAX_MODULE_BYTES.get().unwrap_or(&Some(DEFAULT_MAX_MODULE_BYTES))
}

pub(crate) fn rust_policy() -> oxiscript_check::RustPolicy {
    RUST_POLICY.get().cloned().unwrap_or_else(|| oxiscript_check::RustPolicy {
        deny_reason: Some("the playground does not link Rust crates unless its operator allows it".to_string()),
        ..Default::default()
    })
}

const INLINE_RUST_UNAVAILABLE: &str =
    "inline `rust` blocks are not available in the playground or course (there is no `rustc` in the browser)";

fn options() -> CheckOptions {
    CheckOptions {
        hosts: host_interfaces(),
        rust: rust_policy(),
        inline_rust_unavailable_reason: Some(INLINE_RUST_UNAVAILABLE.to_string()),
        isolates: Vec::new(),
    }
}

/// Byte offset -> UTF-16 offset.
pub(crate) fn utf16_at(src: &str, byte: usize) -> usize {
    let mut b = byte.min(src.len());
    while !src.is_char_boundary(b) {
        b -= 1;
    }
    src[..b].encode_utf16().count()
}

fn too_big(src: &str) -> Option<Value> {
    (src.len() > MAX_SOURCE_BYTES).then(|| {
        json!({ "ok": false, "diagnostics": [{
            "code": "", "kind": "too_large", "severity": "error", "title": "Source too large",
            "message": format!("the playground accepts at most {MAX_SOURCE_BYTES} bytes"),
            "start": 0, "end": 0, "line": 1, "col": 1, "endLine": 1, "endCol": 1, "fixes": [] }] })
    })
}

/// The diagnostics of the entry module (the prelude module is dropped).
fn entry_diagnostics(src: &str) -> Vec<Diagnostic> {
    let checked = check_source(src, &options());
    checked
        .diagnostics
        .into_iter()
        .filter(|d| d.span.file == FileId(0))
        .collect()
}

fn diag_json(src: &str, li: &LineIndex, d: &Diagnostic) -> Value {
    let def = codes::lookup(d.code);
    let severity = match &def {
        Some(c) => match c.severity {
            codes::Severity::Error => "error",
            codes::Severity::Warning => "warning",
            codes::Severity::Note => "note",
            codes::Severity::Internal => "internal",
        },
        None if d.is_error() => "error",
        None => "warning",
    };
    let lo = d.span.lo as usize;
    let hi = (d.span.hi as usize).max(lo);
    let (line, col) = li.line_col(src, d.span.lo);
    let (end_line, end_col) = li.line_col(src, d.span.hi.max(d.span.lo));
    let fixes: Vec<Value> = d
        .fixes
        .iter()
        .map(|f| {
            let edits: Vec<Value> = f
                .edits
                .iter()
                .map(|e| {
                    json!({ "start": utf16_at(src, e.span.lo as usize),
                            "end": utf16_at(src, e.span.hi as usize), "text": e.replacement })
                })
                .collect();
            json!({ "title": sanitize_terminal(&f.title), "edits": edits })
        })
        .collect();
    json!({
        "code": d.code,
        "severity": severity,
        "title": def.as_ref().map_or_else(String::new, |c| sanitize_terminal(&c.title)),
        "message": sanitize_terminal(&d.message),
        "start": utf16_at(src, lo), "end": utf16_at(src, hi),
        "line": line, "col": col, "endLine": end_line, "endCol": end_col,
        "fixes": fixes,
    })
}

/// Type-check `src` against the built-in `log` and `state` host interfaces.
/// `{ "ok": bool, "diagnostics": [ { code, severity, title, message, start, end, line, col,
/// endLine, endCol, fixes: [ { title, edits: [ { start, end, text } ] } ] } ] }`.
/// `ok` is true when there is no error (warnings allowed).
pub fn check_json(src: &str) -> String {
    if let Some(v) = too_big(src) {
        return v.to_string();
    }
    let li = LineIndex::new(src);
    let diags = entry_diagnostics(src);
    let ok = !diags.iter().any(Diagnostic::is_error);
    let list: Vec<Value> = diags.iter().map(|d| diag_json(src, &li, d)).collect();
    json!({ "ok": ok, "diagnostics": list }).to_string()
}

/// Canonical formatting: `{ "ok": true, "text": "..." }` or `{ "ok": false, "diagnostics": [...] }`.
pub fn format_json(src: &str) -> String {
    if let Some(v) = too_big(src) {
        return v.to_string();
    }
    match oxiscript_syntax::format(src) {
        Ok(text) => json!({ "ok": true, "text": text }).to_string(),
        Err(e) => {
            let li = LineIndex::new(src);
            let list: Vec<Value> = e
                .diagnostics
                .iter()
                .map(|d| diag_json(src, &li, d))
                .collect();
            json!({ "ok": false, "diagnostics": list }).to_string()
        }
    }
}

/// What the page believes it is fixing: the diagnostic code, its UTF-16 range and the fix title,
/// all taken from the last [`check_json`] result. [`apply_fix_json`] refuses to apply anything that
/// no longer matches (the text changed since that check).
pub struct FixExpect<'a> {
    /// Reason code of the diagnostic, e.g. `OXS-E0005`.
    pub code: &'a str,
    /// UTF-16 start of the diagnostic.
    pub start: f64,
    /// UTF-16 end of the diagnostic.
    pub end: f64,
    /// Title of the fix.
    pub title: &'a str,
}

/// A JS number that is a finite, non-negative integer below `len` (rejects NaN, infinities,
/// fractions, negatives, `1e300`, `2**53`).
fn index_in_range(x: f64, len: usize) -> Option<usize> {
    // `len` is tiny (diagnostics are capped), so the cast to f64 is exact.
    #[allow(clippy::cast_precision_loss)]
    let ok = x.is_finite() && x >= 0.0 && x.fract() == 0.0 && x < len as f64;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    ok.then_some(x as usize)
}

fn fix_error(kind: &str, msg: &str) -> String {
    json!({ "ok": false, "kind": kind, "error": msg }).to_string()
}

/// Apply fix `fix` of diagnostic `diag` (indices into the list [`check_json`] returned for the same
/// `src`): `{ "ok": true, "text": new source }` or `{ "ok": false, "kind": ..., "error": "..." }`.
///
/// The source is re-checked and the indexed diagnostic must still match `expect` (code, UTF-16
/// span, fix title); otherwise the answer is `kind: "stale"` and nothing is applied. Indices must be
/// finite non-negative integers in range (`kind: "range"` otherwise).
pub fn apply_fix_json(src: &str, diag: f64, fix: f64, expect: &FixExpect) -> String {
    if src.len() > MAX_SOURCE_BYTES {
        return fix_error("too_large", "source too large");
    }
    let diags = entry_diagnostics(src);
    let Some(di) = index_in_range(diag, diags.len()) else {
        return fix_error("range", "no such fix (stale fix, re-check)");
    };
    let d = &diags[di];
    let Some(fi) = index_in_range(fix, d.fixes.len()) else {
        return fix_error("range", "no such fix (stale fix, re-check)");
    };
    let f = &d.fixes[fi];
    let lo = d.span.lo as usize;
    let hi = (d.span.hi as usize).max(lo);
    let (s, e) = (utf16_at(src, lo), utf16_at(src, hi));
    let same_span = index_in_range(expect.start, usize::MAX) == Some(s)
        && index_in_range(expect.end, usize::MAX) == Some(e);
    if d.code != expect.code || !same_span || f.title != expect.title {
        return fix_error("stale", "stale fix, re-check");
    }
    let edits: Vec<TextEdit> = f.edits.clone();
    match apply_edits(src, &edits) {
        Some(text) => json!({ "ok": true, "text": text }).to_string(),
        None => fix_error("inapplicable", "the fix does not apply to this source"),
    }
}

/// The registry entry of a reason code, or `{ "ok": false }`.
pub fn explain_json(code: &str) -> String {
    match codes::lookup(code) {
        Some(c) => json!({
            "ok": true, "code": c.code, "title": c.title, "message": c.message,
            "severity": format!("{:?}", c.severity).to_lowercase(),
            "phase": c.phase, "fix": c.fix,
        })
        .to_string(),
        None => json!({ "ok": false }).to_string(),
    }
}

/// The host interfaces the playground checks against (their IDL source text).
pub fn hosts_json() -> String {
    json!({ "log": idl::EXAMPLE_LOG_IDL, "state": idl::EXAMPLE_STATE_IDL }).to_string()
}

/// Number of reason codes in the registry.
pub fn registry_size() -> usize {
    codes::seed().len()
}

/// `check(src) -> JSON` (see [`check_json`]).
#[wasm_bindgen]
pub fn check(src: &str) -> String {
    check_json(src)
}
/// `format(src) -> JSON` (see [`format_json`]).
#[wasm_bindgen]
pub fn format(src: &str) -> String {
    format_json(src)
}
/// `apply_fix(src, diag, fix, code, start, end, title) -> JSON` (see [`apply_fix_json`]).
/// The indices are JS numbers (`f64`) on purpose: validation happens in Rust, wasm-bindgen's
/// integer glue would silently turn NaN or 1e300 into 0.
#[wasm_bindgen]
pub fn apply_fix(
    src: &str,
    diag: f64,
    fix: f64,
    code: &str,
    start: f64,
    end: f64,
    title: &str,
) -> String {
    apply_fix_json(
        src,
        diag,
        fix,
        &FixExpect {
            code,
            start,
            end,
            title,
        },
    )
}
/// `explain(code) -> JSON` (see [`explain_json`]).
/// Compile and run `src` with at most `fuel` instructions; JSON, see `run::run_json`.
#[cfg(feature = "run")]
#[wasm_bindgen]
pub fn run(src: &str, fuel: f64) -> String {
    run::run_json(src, if fuel >= 1.0 { fuel as u64 } else { run::DEFAULT_FUEL })
}

/// Compile and run `src` with a canvas (`host:canvas@1`); JSON, see `run::canvas_start_json`. A program that
/// registers a frame callback keeps a session alive: drive it with `canvas_step`, read `canvas_pixels`.
#[cfg(feature = "run")]
#[wasm_bindgen]
pub fn canvas_start(src: &str, fuel: f64, width: u32, height: u32) -> String {
    run::canvas_start_json(src, if fuel >= 1.0 { fuel as u64 } else { run::DEFAULT_FUEL }, (width, height))
}

/// Delivers up to `n` frames to the live canvas session; JSON, see `run::canvas_step_json`.
#[cfg(feature = "run")]
#[wasm_bindgen]
pub fn canvas_step(n: u32) -> String {
    run::canvas_step_json(n)
}

/// The live canvas as RGBA bytes (empty without a session).
#[cfg(feature = "run")]
#[wasm_bindgen]
pub fn canvas_pixels() -> Vec<u8> {
    run::canvas_pixels()
}

/// Ends the canvas session.
#[cfg(feature = "run")]
#[wasm_bindgen]
pub fn canvas_stop() {
    run::canvas_stop();
}

#[wasm_bindgen]
pub fn explain(code: &str) -> String {
    explain_json(code)
}
/// `hosts() -> JSON` (see [`hosts_json`]).
#[wasm_bindgen]
pub fn hosts() -> String {
    hosts_json()
}
/// Number of reason codes in the registry.
#[wasm_bindgen]
pub fn registry_count() -> usize {
    registry_size()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn good_program_is_ok() {
        let src = "import { Log } from \"host:log\";\nexport function main(log: Log): void {\n  log.write(2, \"hi\");\n}\n";
        let v = parse(&check_json(src));
        assert_eq!(v["ok"], true, "{v}");
    }

    #[test]
    fn error_has_registry_title_and_utf16_range() {
        // a multi-byte char before the error makes UTF-8 and UTF-16 offsets differ
        let src = "// za\u{17c}\u{f3}\u{142}\u{107}\nconst x: i32 = \"a\";\n";
        let v = parse(&check_json(src));
        assert_eq!(v["ok"], false, "{v}");
        let d = &v["diagnostics"][0];
        assert!(d["code"].as_str().unwrap().starts_with("OXS-E"));
        assert_ne!(d["title"].as_str().unwrap(), "");
        let start = d["start"].as_u64().unwrap() as usize;
        let units: Vec<u16> = src.encode_utf16().collect();
        let tail = String::from_utf16(&units[start..]).unwrap();
        assert!(
            tail.starts_with('"'),
            "range points at the literal, got {tail:?}"
        );
        assert_eq!(d["line"], 2);
    }

    #[test]
    fn fix_is_applied_in_rust() {
        let src = "const a: i32 = 1;\nconst b: bool = a == 1;\n";
        let v = parse(&check_json(src));
        let (di, d) = v["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .find(|(_, d)| !d["fixes"].as_array().unwrap().is_empty())
            .expect("== has a fix");
        assert_eq!(d["code"], "OXS-E0005");
        let exp = FixExpect {
            code: "OXS-E0005",
            start: d["start"].as_f64().unwrap(),
            end: d["end"].as_f64().unwrap(),
            title: d["fixes"][0]["title"].as_str().unwrap(),
        };
        #[allow(clippy::cast_precision_loss)]
        let r = parse(&apply_fix_json(src, di as f64, 0.0, &exp));
        assert_eq!(r["ok"], true, "{r}");
        assert!(r["text"].as_str().unwrap().contains("==="));
        assert!(apply_fix_json(src, 99.0, 0.0, &exp).contains("\"ok\":false"));
        for bad in [
            f64::NAN,
            f64::INFINITY,
            -1.0,
            0.5,
            1e300,
            9_007_199_254_740_992.0,
        ] {
            let r = parse(&apply_fix_json(src, bad, 0.0, &exp));
            assert_eq!(r["ok"], false, "diag {bad}: {r}");
            let r = parse(&apply_fix_json(src, 0.0, bad, &exp));
            assert_eq!(r["ok"], false, "fix {bad}: {r}");
        }
    }

    #[test]
    fn format_roundtrip_and_errors() {
        let r = parse(&format_json("export   function f( ):void{return;}"));
        assert_eq!(r["ok"], true, "{r}");
        assert!(r["text"].as_str().unwrap().contains("function f()"));
        let e = parse(&format_json("function {"));
        assert_eq!(e["ok"], false);
    }

    #[test]
    fn explain_known_and_unknown() {
        assert_eq!(parse(&explain_json("OXS-E0005"))["ok"], true);
        assert_eq!(parse(&explain_json("OXS-E9999"))["ok"], false);
        assert!(registry_size() > 50);
    }

    #[test]
    fn oversize_source_is_refused() {
        let big = "a".repeat(MAX_SOURCE_BYTES + 1);
        assert_eq!(parse(&check_json(&big))["ok"], false);
    }

    #[test]
    fn std_modules_resolve_and_run_in_playground() {
        let src = r#"
import { Log } from "host:log";
import { sqrt, sin, PI } from "std/math";
import { trim, toUpperAscii, toFixed } from "std/string";
import { sortI32, join } from "std/array";
import { unwrapOr } from "std/result";
import { Map } from "std/collections";

export function main(log: Log): void {
  const s = toUpperAscii(trim("  oxi  "));
  const xs = sortI32([3, 1, 2]);
  const m = new Map<string, i32>();
  m.set(s, xs[0] + xs[2]);
  const v = unwrapOr(Ok<i32, string>(m.getOr(s, 0)), 0);
  const parts = [s, toFixed(sqrt(9.0) + sin(PI * 0.5), 1)];
  log.write(2, `${join(parts, ":")}=${v}`);
}
"#;
        let v = parse(&check_json(src));
        assert_eq!(v["ok"], true, "{v}");
        let bad = parse(&check_json("import { x } from \"std/unknown\";\n"));
        assert_eq!(bad["ok"], false, "{bad}");
        assert_eq!(bad["diagnostics"][0]["code"], "OXS-E0302");
        #[cfg(feature = "run")]
        {
            let r = parse(&run::run_json(src, run::DEFAULT_FUEL));
            assert_eq!(r["ok"], true, "{r}");
            assert!(r["stop"].is_null(), "{r}");
            assert_eq!(r["lines"][0]["msg"], "OXI:4.0=4");
        }
    }

    #[test]
    fn hostile_inputs_do_not_panic() {
        for s in [
            "",
            "\u{feff}",
            "\0",
            "let",
            "\"unterminated",
            "/*",
            "((((((((((",
            "\u{1d518}\u{1d52b}",
            "export function main(): void {",
        ] {
            let _ = check_json(s);
            let _ = format_json(s);
            let _ = apply_fix_json(
                s,
                0.0,
                0.0,
                &FixExpect {
                    code: "",
                    start: 0.0,
                    end: 0.0,
                    title: "",
                },
            );
        }
    }
}
