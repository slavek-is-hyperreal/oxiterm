//! WIT subset parser: what is accepted, what is refused, and the canonical-ABI shape of the types.
use oxiscript_capsule::abi::Abi;
use oxiscript_capsule::wit::{self, parse, Ty, TypeDef};

const GOOD: &str = r#"
package local:calc@0.1.0;

/// doc comments and
// plain ones are skipped
interface ops {
    record point { x: s32, y: s32, }
    variant shape { circle(f64), rect(point), empty }
    enum color { red, green, blue }
    type id = u32;
    add: func(a: s32, b: s32) -> s32;
    describe: func(s: shape, tag: option<string>) -> result<list<u8>, string>;
    ping: func();
}
world capsule { export ops; }
"#;

#[test]
fn parses_the_documented_subset() {
    let w = parse(GOOD).unwrap();
    assert_eq!(w.package.as_deref(), Some("local:calc"));
    assert_eq!(w.types.len(), 4);
    assert_eq!(w.exports.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["add", "describe", "ping"]);
    let d = &w.exports[1];
    assert_eq!(d.params[1].1, Ty::Option(Box::new(Ty::String)));
    assert_eq!(d.result, Some(Ty::Result(Some(Box::new(Ty::List(Box::new(Ty::U8)))), Some(Box::new(Ty::String)))));
    assert!(matches!(w.def("point"), Some(TypeDef::Record(f)) if f.len() == 2));
    assert_eq!(w.exports[2].interface.as_deref(), Some("ops"));
}

#[test]
fn a_file_without_a_world_exports_every_interface_and_inline_world_functions_work() {
    let w = parse("interface a { f: func(); } interface b { g: func() -> u8; }").unwrap();
    assert_eq!(w.exports.len(), 2);
    let w = parse("world w { export h: func(x: u16) -> u16; }").unwrap();
    assert_eq!(w.exports[0].name, "h");
    assert!(w.exports[0].interface.is_none());
    // the world picks which interfaces are exported
    let w = parse("interface a { f: func(); } interface b { g: func(); } world w { export b; }").unwrap();
    assert_eq!(w.exports.len(), 1);
    assert_eq!(w.exports[0].name, "g");
}

fn msg(src: &str) -> String {
    parse(src).unwrap_err().to_string()
}

#[test]
fn unsupported_features_are_named_not_skipped() {
    for (src, needle) in [
        ("interface a { f: func(c: char); }", "char"),
        ("interface a { f: func(c: tuple<u8, u8>); }", "tuple"),
        ("interface a { flags perms { read, write } f: func(); }", "flags"),
        ("interface a { resource blob { } f: func(); }", "resource"),
        ("interface a { use b.{c}; f: func(); }", "`use`"),
        ("interface a { f: func(s: stream<u8>); }", "stream"),
        ("world w { import x: func(); export y: func(); }", "import"),
        ("interface a { f: func(l: list<u8, 4>); }", "fixed-size"),
    ] {
        let m = msg(src);
        assert!(m.contains(needle), "{src}: {m}");
    }
}

#[test]
fn malformed_input_has_a_position_and_never_panics() {
    let e = parse("interface a {\n  f: func(x: ) ;\n}").unwrap_err();
    assert_eq!((e.line, e.col), (2, 14), "{e}");
    for bad in [
        "interface a { f: func(x: u8) -> ; }",
        "interface a { record r { } f: func(); }",
        "interface a { f: func(x: Foo); }",
        "interface a { f: func(); f: func(); }",
        "interface A { f: func(); }",
        "interface a { f: func(x: u8, x: u8); }",
        "interface a { record r { a: u8, a: u8 } f: func(); }",
        "interface a { /* never closed",
        "interface a { f: func() ¤ }",
        "world w { export missing; }",
        "interface a { }",
        "",
        "interface a { variant v { } f: func(); }",
    ] {
        assert!(parse(bad).is_err(), "{bad:?} should be refused");
    }
}

#[test]
fn recursive_and_too_deep_types_are_refused() {
    assert!(msg("interface a { record r { next: option<r> } f: func(x: r); }").contains("contains itself"));
    assert!(msg("interface a { type x = y; type y = x; f: func(v: x); }").contains("contains itself"));
    let mut t = "u8".to_string();
    for _ in 0..40 {
        t = format!("list<{t}>");
    }
    assert!(msg(&format!("interface a {{ f: func(x: {t}); }}")).contains("deeper"));
}

#[test]
fn canonical_abi_sizes_flat_types_and_spilling() {
    let w = parse(
        "interface a { record p { a: u8, b: u32, c: u16 } variant v { x(u64), y(f32), z } \
         f: func(p: p, v: v, s: string, o: option<f64>, r: result<u32, string>); }",
    )
    .unwrap();
    let abi = Abi::new(&w);
    let p = Ty::Named("p".into());
    assert_eq!((abi.size(&p), abi.align(&p)), (12, 4));
    let v = Ty::Named("v".into());
    // discriminant (1) padded to the payload alignment (8), payload 8: size 16, align 8
    assert_eq!((abi.size(&v), abi.align(&v)), (16, 8));
    // variant payload join: u64 and f32 meet in i64
    assert_eq!(abi.flatten(&v).len(), 2);
    assert_eq!(abi.flatten(&Ty::String).len(), 2);
    let f = &w.exports[0];
    // p (3) + v (2) + string (2) + option<f64> (2) + result<u32,string> (3) = 12 flat slots: fits
    assert_eq!(abi.flat_params(&f.params).map(|v| v.len()), Some(12));
    // 9 strings are 18 slots: spills to a tuple in memory
    let many: Vec<(String, Ty)> = (0..9).map(|i| (format!("s{i}"), Ty::String)).collect();
    assert!(abi.flat_params(&many).is_none());
    // a result of more than one slot goes through memory
    assert!(abi.flat_result(&Ty::String).is_none());
    assert!(abi.flat_result(&Ty::U32).is_some());
    let _ = wit::MAX_DEPTH;
}
