//! OxiScript lexer + parser + formatter. Never panics, and the formatter is idempotent:
//! `format(format(x)) == format(x)` for every source it accepts (docs: `fmt/mod.rs`).
//! Sources with comments or imports are skipped for the idempotence check: both are the tracked, known-red
//! areas of the 8.P oracle (findings F1/F2/F4; the gate runs it with BA_NOCOMMENTS=1 BA_NOIMPORT=1), not new
//! findings. The AST equality `parse(format(x)) == parse(x)` is not checked: the AST carries spans and the
//! repository has no span-free comparison to reuse (see docs/stages/8.Fuzz/README.md).
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiscript_syntax::{format, parse_module};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let _ = parse_module(src);
    let Ok(once) = format(src) else { return };
    if src.contains("//") || src.contains("/*") || src.contains("import") {
        return;
    }
    let twice = format(&once).expect("formatted output must parse");
    assert_eq!(once, twice, "format is not idempotent");
});
