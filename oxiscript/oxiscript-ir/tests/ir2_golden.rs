#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 S1 (SG-8): reading `oxiir 1` gives the same module as before the slice.
//!
//! `OXI_IR2_GOLDEN_OUT=<file>` writes, for every `.oxir` golden of the repository, a hash of `{:?}` of the parsed
//! module; `OXI_IR2_GOLDEN_BASE=<file>` compares against such a file written by the compiler before the slice.
//! Without either variable the test only checks that every golden parses and round-trips through the printer.
use oxiscript_ir::{parse_module, print_module};

fn fnv(data: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn goldens() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut v = Vec::new();
    for d in ["oxiscript-ir/tests/programs", "oxiscript-lower/tests/golden", "oxiscript-wasm/tests/golden"] {
        if let Ok(rd) = std::fs::read_dir(root.join(d)) {
            v.extend(rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "oxir")));
        }
    }
    v.sort();
    v
}

#[test]
fn every_golden_parses_and_round_trips() {
    let mut out = String::new();
    let mut n = 0;
    for p in goldens() {
        let text = std::fs::read_to_string(&p).unwrap();
        let m = parse_module(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let again = parse_module(&print_module(&m)).unwrap_or_else(|e| panic!("{}: reprint: {e}", p.display()));
        assert_eq!(m, again, "{}: parse(print(m)) != m", p.display());
        out.push_str(&format!("{}\t{:016x}\n", p.file_name().unwrap().to_string_lossy(), fnv(format!("{m:?}").as_bytes())));
        n += 1;
    }
    eprintln!("ir2_golden: {n} goldens");
    assert!(n >= 8);
    if let Ok(f) = std::env::var("OXI_IR2_GOLDEN_OUT") {
        std::fs::write(f, &out).unwrap();
    }
    if let Ok(f) = std::env::var("OXI_IR2_GOLDEN_BASE") {
        assert_eq!(std::fs::read_to_string(f).unwrap(), out, "a golden parses to a different module than before the slice");
    }
}
