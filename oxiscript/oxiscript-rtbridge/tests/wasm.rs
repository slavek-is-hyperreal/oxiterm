//! Runs the built blob under wasmi and compares with the native functions.
//! Needs `OXB_WASM=<path to oxiscript_rtbridge.wasm>` built with
//! `--features miniz,regex,json,selftest`; without it the tests are skipped.
//! Run with `cargo test --release` (wasmi in a debug build overflows its stack on this blob).
#![cfg(all(feature = "miniz", feature = "regex", feature = "json"))]

use oxiscript_rtbridge::{json, miniz, rx, NONE};
use wasmi::{Engine, Instance, Linker, Memory, Module, Store, TypedFunc, Val};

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
        linker
            .func_wrap("oxi:rt", "oxi_set_trap", |_k: i32| {})
            .unwrap();
        let inst = linker
            .instantiate_and_start(&mut store, &module)
            .expect("instantiate");
        let mem = inst.get_memory(&store, "memory").expect("memory");
        Some(Guest { store, inst, mem })
    }
    fn alloc(&mut self, data: &[u8]) -> (u32, u32) {
        if data.is_empty() {
            return (0, 0);
        }
        let f: TypedFunc<u32, u32> = self
            .inst
            .get_typed_func(&self.store, "oxi_alloc_bytes")
            .unwrap();
        let p = f.call(&mut self.store, data.len() as u32).unwrap();
        self.mem.write(&mut self.store, p as usize, data).unwrap();
        (p, data.len() as u32)
    }
    fn take(&mut self, r: i32) -> Vec<u8> {
        let n = if r >= 0 { r as u32 } else { (-(r + 1)) as u32 };
        let (p, _) = self.alloc(&vec![0u8; n as usize]);
        let t: TypedFunc<(u32, u32), i32> =
            self.inst.get_typed_func(&self.store, "oxb_take").unwrap();
        t.call(&mut self.store, (p, n)).unwrap();
        let mut out = vec![0u8; n as usize];
        self.mem.read(&self.store, p as usize, &mut out).unwrap();
        out
    }
    fn call(&mut self, name: &str, args: &[Val]) -> i32 {
        let f = self.inst.get_func(&self.store, name).unwrap();
        let mut out = [Val::I32(0)];
        f.call(&mut self.store, args, &mut out).unwrap();
        out[0].i32().unwrap()
    }
}

fn i(v: u32) -> Val {
    Val::I32(v as i32)
}

#[test]
fn wasm_matches_native() {
    // wasmi in a debug build recurses deeply while compiling a ~1 MB blob.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(matches_native)
        .unwrap()
        .join()
        .unwrap();
}

fn matches_native() {
    let Some(mut g) = Guest::load() else {
        eprintln!("OXB_WASM not set: skipped");
        return;
    };
    let data: Vec<u8> = (0..30000u32).map(|x| (x % 97) as u8).collect();
    let (p, l) = g.alloc(&data);
    let r = g.call("oxb_miniz_zlib_compress", &[i(p), i(l), Val::I32(6)]);
    let z = g.take(r);
    assert_eq!(z, miniz::zlib_compress(&data, 6));
    let (zp, zl) = g.alloc(&z);
    let r = g.call(
        "oxb_miniz_zlib_decompress",
        &[i(zp), i(zl), Val::I32(1 << 20)],
    );
    assert_eq!(g.take(r), data);
    let r = g.call("oxb_miniz_zlib_decompress", &[i(zp), i(zl), Val::I32(10)]);
    assert!(r < 0);
    assert!(String::from_utf8(g.take(r)).unwrap().contains("failed"));

    let (pp, pl) = g.alloc(br"(\w+)@(\w+)");
    let (tp, tl) = g.alloc(b"a@b c@d");
    let (rp, rl) = g.alloc(b"$2:$1");
    let r = g.call(
        "oxb_regex_replace_all",
        &[i(pp), i(pl), i(tp), i(tl), i(rp), i(rl)],
    );
    assert_eq!(
        g.take(r),
        rx::replace_all(r"(\w+)@(\w+)", "a@b c@d", "$2:$1")
            .unwrap()
            .into_bytes()
    );
    let (bp, bl) = g.alloc(b"(");
    let r = g.call("oxb_regex_is_match", &[i(bp), i(bl), i(tp), i(tl)]);
    assert!(r < 0);
    g.take(r);
    let (ap, al) = g.alloc(br"^\d+$");
    let (xp, xl) = g.alloc(b"123");
    assert_eq!(
        g.call("oxb_regex_is_match", &[i(ap), i(al), i(xp), i(xl)]),
        1
    );
    let (np, nl) = g.alloc(b"x");
    assert_eq!(
        g.call("oxb_regex_find", &[i(np), i(nl), i(xp), i(xl)]),
        NONE
    );

    let doc = r#"{"b":1,"a":[10,{"k":"v"}]}"#;
    let (dp, dl) = g.alloc(doc.as_bytes());
    let r = g.call("oxb_json_pretty", &[i(dp), i(dl)]);
    assert_eq!(g.take(r), json::pretty(doc).unwrap().into_bytes());
    let (qp, ql) = g.alloc(b"/a/1/k");
    let r = g.call("oxb_json_get", &[i(dp), i(dl), i(qp), i(ql)]);
    assert_eq!(g.take(r), b"\"v\"");
    let (mp, ml) = g.alloc(b"/zz");
    assert_eq!(g.call("oxb_json_get", &[i(dp), i(dl), i(mp), i(ml)]), NONE);
    let (cp, cl) = g.alloc(b"{");
    assert!(g.call("oxb_json_validate", &[i(cp), i(cl)]) < 0);

    assert!(g.call("oxb_selftest_alloc", &[Val::I32(3)]) > 0);
}

#[test]
fn wasm_panic_traps() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(panic_traps)
        .unwrap()
        .join()
        .unwrap();
}

fn panic_traps() {
    let Some(mut g) = Guest::load() else { return };
    let f = g.inst.get_func(&g.store, "oxb_selftest_panic").unwrap();
    let mut out = [Val::I32(0)];
    assert!(f.call(&mut g.store, &[Val::I32(0)], &mut out).is_err());
}
