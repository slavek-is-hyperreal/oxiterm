//! The recorder of the `ir2_diff` differential harness (stage 8.IR2, slice S1; spec 10.1). Only compiled with the
//! `ir2-diff` Cargo feature, and only active when the environment variable `OXI_IR2_DIFF_DIR` names a directory.
//!
//! Every call of [`crate::compile_with_stats`] appends one line `key <TAB> result` to `rec-<pid>.tsv` in that
//! directory. The key identifies *what was compiled*: a hash of the module with every declared type and every
//! non-exported function renamed by position (generated names carry counters) and of the options that influence
//! the output. The result is the length and a 128-bit hash of the final linked Wasm, or `ERR` and the diagnostic
//! codes. Two runs of the same test suites on two compilers are then compared with `scripts/ir2-diff-compare.py`
//! (or any `sort | join`): the same key must give the same result.
use crate::{CompileOptions, Diagnostics, Output};
use oxiscript_ir::{print_module, Module};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write;

fn fnv(data: &[u8], seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn h128(data: &[u8]) -> String {
    format!("{:016x}{:016x}", fnv(data, 1), fnv(data, 2))
}

/// The module with positional names (types `T<i>`, non-exported functions `F<i>`), printed.
fn canonical_text(m: &Module) -> String {
    let mut c = m.clone();
    let types: HashMap<String, String> = m.types.iter().enumerate().map(|(i, t)| (t.name.clone(), format!("T{i}"))).collect();
    let funcs: HashMap<String, String> = m
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.export)
        .map(|(i, f)| (f.name.clone(), format!("F{i}")))
        .collect();
    c.rename_symbols(&types, &funcs);
    let t = print_module(&c);
    // the text header is the format version, not part of what was compiled
    match t.split_once('\n') {
        Some((first, rest)) if first.starts_with("oxiir ") => rest.to_string(),
        _ => t,
    }
}

fn options_text(o: &CompileOptions) -> String {
    let ifaces: Vec<String> = o.interfaces.iter().map(oxiscript_abi::idl::Interface::import_module).collect();
    let custom = o.custom_runtime.as_ref().map(|c| (h128(&c.wasm), c.exports.len()));
    format!(
        "ifaces={ifaces:?} needs={:?} raw_mem={} user_bridge={} runtime={:?} validate={} raw_exports={} target={:?} debug_rt={} opt={} crates={:?} custom={custom:?} limits={:?} fuel={} reuse={}",
        o.needs,
        o.verify.allow_raw_memory,
        o.verify.allow_user_bridge,
        o.runtime,
        o.validate_output,
        o.allow_raw_exports,
        o.target,
        o.debug_runtime,
        o.opt,
        o.rust_crates,
        o.limits,
        o.instrument_fuel,
        o.reuse_locals
    )
}

/// Append one record. Does nothing unless `OXI_IR2_DIFF_DIR` is set; never panics.
pub(crate) fn record(m: &Module, o: &CompileOptions, r: &Result<Output, Diagnostics>) {
    let Some(dir) = std::env::var_os("OXI_IR2_DIFF_DIR") else { return };
    let key = h128(format!("{}\n{}", options_text(o), canonical_text(m)).as_bytes());
    let res = match r {
        Ok(out) => format!("{}:{}", out.wasm.len(), h128(&out.wasm)),
        Err(d) => format!("ERR:{}", d.0.iter().map(|x| x.code).collect::<Vec<_>>().join(",")),
    };
    let path = std::path::Path::new(&dir).join(format!("rec-{}.tsv", std::process::id()));
    // the test thread's name says which test compiled it; one `write_all` of a whole line (O_APPEND) so that lines of
    // concurrent test threads never interleave
    let who = std::thread::current().name().unwrap_or("?").to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{key}\t{res}\t{who}\n").as_bytes());
    }
}

/// Append what the byte peephole did to one function body (`peep-<pid>.tsv`, one line per function):
/// `name rounds cap_hit ir_rewrites tmp_rewrites cross_d coupled bc_multi why declined v1_cap` (why: 0 placed, 1 decisions do not describe the rewrite, 2 nothing to place, 3 a decision could not be carried out, 4 bytes differ). Does nothing unless `OXI_IR2_DIFF_DIR` is set.
pub(crate) fn peephole(name: &str, st: &crate::peephole::Stats, why: u8, v1_cap: bool) {
    let Some(dir) = std::env::var_os("OXI_IR2_DIFF_DIR") else { return };
    let path = std::path::Path::new(&dir).join(format!("peep-{}.tsv", std::process::id()));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(
            format!("{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", st.rounds, u8::from(st.cap_hit), st.ir, st.tmp, st.cross_d, u8::from(st.coupled()), st.bc_multi, why, st.declined, u8::from(v1_cap)).as_bytes(),
        );
    }
}

/// A function whose placed emission did not end at v1's bytes (`mm-<pid>.tsv`).
pub(crate) fn mismatch(name: &str) {
    let Some(dir) = std::env::var_os("OXI_IR2_DIFF_DIR") else { return };
    let path = std::path::Path::new(&dir).join(format!("mm-{}.tsv", std::process::id()));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{name}\n").as_bytes());
    }
}

/// The operators of a body, one per line, for the diagnosis of a function (`dump-<tag>-<name>.txt`).
pub(crate) fn dump(name: &str, tag: &str, code: &[u8]) {
    use wasmparser::{BinaryReader, OperatorsReader};
    let Some(dir) = std::env::var_os("OXI_IR2_DIFF_DUMP") else { return };
    let mut r = OperatorsReader::new(BinaryReader::new(code, 0));
    let mut out = String::new();
    while !r.eof() {
        match r.read() {
            Ok(op) => {
                let _ = writeln!(out, "{op:?}");
            }
            Err(e) => {
                let _ = writeln!(out, "<{e}>");
                break;
            }
        }
    }
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("dump-{tag}-{safe}.txt")), out);
}

/// Why a placed emission was not used (`why-<pid>.tsv`).
pub(crate) fn why(name: &str, why: &str) {
    let Some(dir) = std::env::var_os("OXI_IR2_DIFF_DIR") else { return };
    let path = std::path::Path::new(&dir).join(format!("why-{}.tsv", std::process::id()));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{name}\t{why}\n").as_bytes());
    }
}
