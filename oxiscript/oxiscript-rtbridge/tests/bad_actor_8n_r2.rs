//! BAD ACTOR round 2, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1-r2.md`).
//! Differential native vs blob over hostile inputs, and the allocator glue at exact counts.
//! Needs `OXB_WASM=<oxiscript_rtbridge.wasm built with --features miniz,regex,json,selftest>`;
//! skipped without it. `probe_*` = held; a FAILING test is a finding.
#![cfg(all(feature = "miniz", feature = "regex", feature = "json"))]
#![allow(clippy::all, clippy::pedantic)]

use oxiscript_rtbridge::{json, miniz, rx, NONE};
use wasmi::{Engine, Instance, Linker, Memory, Module, Store, Val};

struct Guest {
    store: Store<()>,
    inst: Instance,
    mem: Memory,
}

impl Guest {
    fn load() -> Option<Guest> {
        let path = std::env::var("OXB_WASM").ok()?;
        let bytes = std::fs::read(path).expect("read blob");
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).expect("module");
        let mut store = Store::new(&engine, ());
        let mut linker = <Linker<()>>::new(&engine);
        linker.func_wrap("oxi:rt", "oxi_set_trap", |_k: i32| {}).unwrap();
        let inst = linker.instantiate_and_start(&mut store, &module).expect("instantiate");
        let mem = inst.get_memory(&store, "memory").expect("memory");
        Some(Guest { store, inst, mem })
    }
    fn call(&mut self, name: &str, args: &[Val]) -> Result<i32, wasmi::Error> {
        let f = self.inst.get_func(&self.store, name).unwrap();
        let mut out = [Val::I32(0)];
        f.call(&mut self.store, args, &mut out)?;
        Ok(out[0].i32().unwrap())
    }
    fn alloc(&mut self, data: &[u8]) -> (i32, i32) {
        if data.is_empty() {
            return (0, 0);
        }
        let p = self.call("oxi_alloc_bytes", &[Val::I32(data.len() as i32)]).unwrap();
        self.mem.write(&mut self.store, p as u32 as usize, data).unwrap();
        (p, data.len() as i32)
    }
    fn free(&mut self, (p, l): (i32, i32)) {
        if l > 0 {
            let f = self.inst.get_func(&self.store, "oxi_free_bytes").unwrap();
            f.call(&mut self.store, &[Val::I32(p), Val::I32(l)], &mut []).unwrap();
        }
    }
    /// Decodes the result protocol: `Ok(Some(bytes))`, `Ok(None)` (NONE), `Err(message)`.
    fn result(&mut self, r: i32) -> Result<Option<Vec<u8>>, String> {
        if r == NONE {
            return Ok(None);
        }
        let n = if r >= 0 { r } else { -(r + 1) };
        let buf = self.alloc(&vec![0u8; n as usize]);
        let got = self.call("oxb_take", &[Val::I32(buf.0), Val::I32(n)]).unwrap();
        assert_eq!(got, n);
        let mut out = vec![0u8; n as usize];
        self.mem.read(&self.store, buf.0 as u32 as usize, &mut out).unwrap();
        self.free(buf);
        if r >= 0 {
            Ok(Some(out))
        } else {
            Err(String::from_utf8(out).unwrap())
        }
    }
    fn str_call(&mut self, name: &str, args: &[&[u8]], extra: Option<i32>) -> Result<Option<Vec<u8>>, String> {
        let mut vals = Vec::new();
        let mut bufs = Vec::new();
        for a in args {
            let b = self.alloc(a);
            bufs.push(b);
            vals.push(Val::I32(b.0));
            vals.push(Val::I32(b.1));
        }
        if let Some(x) = extra {
            vals.push(Val::I32(x));
        }
        let r = self.call(name, &vals).expect("bridge call trapped");
        let out = self.result(r);
        for b in bufs {
            self.free(b);
        }
        out
    }
}

fn opt(r: Result<Option<String>, String>) -> Result<Option<Vec<u8>>, String> {
    r.map(|o| o.map(String::into_bytes))
}

/// Same inputs through the native functions and through the blob: same bytes, same error text.
#[test]
fn probe_bridge2_blob_matches_native_on_hostile_inputs() {
    let Some(mut g) = Guest::load() else {
        eprintln!("OXB_WASM not set: skipped");
        return;
    };
    let mut bad = Vec::new();
    let rx_cases: &[(&str, &str, &str)] = &[
        ("", "", "x"),
        ("", "abc", "-"),
        ("(?-u)\\xff", "abc", "x"),
        ("\\p{Greek}+", "abc \u{3b1}\u{3b2}\u{3b3} d", "[$0]"),
        ("(?i)stra\u{df}e", "STRASSE stra\u{df}e", "<$0>"),
        ("\\bé\\b", "é ée", "E"),
        ("(?P<y>\\d{4})-(?P<m>\\d\\d)", "2026-11 1999-01", "${m}/${y}"),
        ("a{0}", "aaa", "b"),
        ("(a|b)*c", &"ab".repeat(3000), "x"),
        ("[[:alpha:]&&[a-c]]+", "abcdef", "_"),
        ("$", "line\nline", "$$"),
        ("(?m)^", "a\nb\n", ">"),
        ("x*", "\u{1F600}\u{1F600}", "-"),
        ("(", "x", "y"),
        ("a{4294967296}", "a", "y"),
        ("\\", "x", "y"),
        ("[z-a]", "x", "y"),
        ("(?<n>a)(?<n>b)", "ab", "y"),
        ("\\w{100}", "x", "y"),
    ];
    for (p, t, r) in rx_cases {
        let w = g.str_call("oxb_regex_replace_all", &[p.as_bytes(), t.as_bytes(), r.as_bytes()], None);
        let n = opt(rx::replace_all(p, t, r).map(Some));
        if w != n {
            bad.push(format!("replace_all({p:?}): blob {w:?} native {n:?}"));
        }
        let w = g.str_call("oxb_regex_find", &[p.as_bytes(), t.as_bytes()], None);
        let n = opt(rx::find(p, t));
        if w != n {
            bad.push(format!("find({p:?}): blob {w:?} native {n:?}"));
        }
    }
    let docs: &[&str] = &[
        "0",
        "-0",
        "-0.0",
        "1e-400",
        "123456789012345678901234567890",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775809",
        "0.1",
        "1.7976931348623157e308",
        "5e-324",
        "\"\\u0000\\ud83d\\ude00\"",
        "\"\\udc00\"",
        "{\"a\":1,\"a\":2}",
        "[1,2,]",
        "{\"\":{\"\":[]}}",
        " \t\n[ ] ",
        "\u{feff}[]",
        "\"\u{7f}\"",
        "\"\u{1}\"",
    ];
    for d in docs {
        let w = g.str_call("oxb_json_pretty", &[d.as_bytes()], None);
        let n = opt(json::pretty(d).map(Some));
        if w != n {
            bad.push(format!("pretty({d:?}): blob {w:?} native {n:?}"));
        }
        for ptr in ["", "/", "/0", "/a", "/~", "/~2"] {
            let w = g.str_call("oxb_json_get", &[d.as_bytes(), ptr.as_bytes()], None);
            let n = opt(json::get(d, ptr));
            if w != n {
                bad.push(format!("get({d:?}, {ptr:?}): blob {w:?} native {n:?}"));
            }
        }
    }
    let datas: Vec<Vec<u8>> = vec![vec![], vec![0], (0..=255u8).collect(), vec![0xAA; 70_000], (0..50_000u32).map(|x| (x.wrapping_mul(2654435761) >> 24) as u8).collect()];
    for d in &datas {
        for lvl in [-1, 0, 1, 6, 9, 10, 11, i32::MAX] {
            let w = g.str_call("oxb_miniz_deflate", &[d], Some(lvl));
            let n = Ok(Some(miniz::deflate(d, lvl)));
            if w != n {
                bad.push(format!("deflate(len {}, {lvl}) differs", d.len()));
            }
            let w = g.str_call("oxb_miniz_zlib_compress", &[d], Some(lvl));
            let n = Ok(Some(miniz::zlib_compress(d, lvl)));
            if w != n {
                bad.push(format!("zlib_compress(len {}, {lvl}) differs", d.len()));
            }
        }
        let z = miniz::zlib_compress(d, 6);
        for max in [i32::MIN, -1, 0, 1, d.len() as i32 - 1, d.len() as i32, i32::MAX] {
            let w = g.str_call("oxb_miniz_zlib_decompress", &[&z], Some(max));
            let n = miniz::zlib_decompress(&z, max).map(Some);
            if w != n {
                bad.push(format!("zlib_decompress(len {}, max {max}): blob {:?} native {:?}", d.len(), w.as_ref().map(|o| o.as_ref().map(Vec::len)), n.as_ref().map(|o| o.as_ref().map(Vec::len))));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The allocator probe returns the number of checks that passed; the existing test only asserts `> 0`.
/// Every check must pass: 3 rounds x (9 alignments x 8 sizes x 2 checks + 200 vectors).
#[test]
fn probe_bridge2_selftest_alloc_passes_every_check() {
    let Some(mut g) = Guest::load() else {
        eprintln!("OXB_WASM not set: skipped");
        return;
    };
    for rounds in [1, 3, 7] {
        let got = g.call("oxb_selftest_alloc", &[Val::I32(rounds)]).expect("selftest trapped");
        assert_eq!(got, rounds * (9 * 8 * 2 + 200), "rounds {rounds}");
    }
}

/// Known-attacks 3.12: a `(ptr, len)` that does not lie in linear memory (only reachable from
/// hand-written IR, never from source) is an engine bounds trap inside the module, never a host
/// fault; the instance stays a trapped Wasm instance.
#[test]
fn probe_bridge2_out_of_memory_ranges_trap_in_the_sandbox() {
    let Some(mut g) = Guest::load() else {
        eprintln!("OXB_WASM not set: skipped");
        return;
    };
    let pages = g.mem.size(&g.store) as u32;
    let end = pages * 65536;
    for (p, l) in [(0xFFFF_FFF0u32, 100u32), (0xFFFF_FFFF, 2), (end - 1, 2), (end, 1)] {
        let r = g.call("oxb_json_validate", &[Val::I32(p as i32), Val::I32(l as i32)]);
        assert!(r.is_err(), "json_validate({p:#x}, {l}) = {r:?}");
        let mut g2 = Guest::load().unwrap();
        let r = g2.call("oxb_regex_is_match", &[Val::I32(p as i32), Val::I32(l as i32), Val::I32(0), Val::I32(0)]);
        assert!(r.is_err(), "regex_is_match({p:#x}, {l}) = {r:?}");
        g = Guest::load().unwrap();
    }
}
