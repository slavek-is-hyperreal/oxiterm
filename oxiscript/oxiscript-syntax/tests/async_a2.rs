//! 8.4 A2: the syntax of the async effect: `async function`, `await`, `defer`, `select`, `s.spawn`, `isolate`.
mod common;
use common::*;
use oxiscript_syntax::*;

fn fmt(src: &str) -> String {
    format(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

/// Parses without diagnostics, formats to exactly `src` and formats again to the same text.
fn round_trip(src: &str) {
    let (_, d) = parse_module(src);
    assert!(d.is_empty(), "{src}: {d:#?}");
    let out = fmt(src);
    assert_eq!(out, src, "not in format form");
    assert_eq!(fmt(&out), out);
    // the shape survives formatting
    assert_eq!(shape(&parse_module(src).0), shape(&parse_module(&out).0));
}

#[test]
fn async_function_forms() {
    round_trip("async function f(): i32 {\n  return 1;\n}\n");
    round_trip("export async function f(): i32 {\n  return 1;\n}\n");
    round_trip("@host\nexport async function f(n: i32): void {}\n");
    round_trip("class C {\n  async run(n: i32): i32 {\n    return n;\n  }\n  mutating async step(): void {}\n}\n");
    round_trip("interface Source {\n  async next(): Result<u8[], i32>;\n  size(): i32;\n}\n");
    let (m, _) = parse_module("class C { async run(): void {} }\ninterface I { async next(): i32; }\n");
    let ItemKind::Record(r) = &m.items[0].kind else { panic!() };
    let MemberKind::Method(f) = &r.members[0].kind else { panic!() };
    assert!(f.mods.is_async);
    let ItemKind::Interface(i) = &m.items[1].kind else { panic!() };
    assert!(i.methods[0].mods.is_async);
}

#[test]
fn async_arrows_and_function_types() {
    round_trip("const f = async (x: i32): i32 => x;\n");
    round_trip("const g = async (s: Scope): i32 => {\n  return 1;\n};\n");
    // a bare parameter is printed with parentheses, like for a plain arrow
    assert_eq!(fmt("const h = async x => x;\n"), "const h = async (x) => x;\n");
    round_trip("const h = async (x) => x;\n");
    round_trip("function run(f: async (s: Scope) => i32): void {}\n");
    round_trip("function run(f: (s: Scope) => i32): void {}\n");
    let e = init_sx("async (x: i32): i32 => x");
    assert!(e.starts_with("(arrow"), "{e}");
    let (m, _) = parse_module("const f = async (x: i32): i32 => x;\n");
    let ItemKind::Var(v) = &m.items[0].kind else { panic!() };
    let ExprKind::Arrow(a) = &v.init.as_ref().unwrap().kind else { panic!() };
    assert!(a.is_async);
}

#[test]
fn async_not_followed_by_an_arrow_is_a_syntax_error() {
    assert_eq!(codes("const f = async (x);\n"), vec!["OXS-E0001"]);
    // `async` as a name is still reserved
    assert_eq!(codes("const async: i32 = 1;\n"), vec!["OXS-E0900"]);
    assert_eq!(codes("function f(async: i32): void {}\n"), vec!["OXS-E0900"]);
}

#[test]
fn await_expression_and_try() {
    assert_eq!(init_sx("await p"), "(await p)");
    // `await e?` is `(await e)?`
    assert_eq!(init_sx("await p?"), "(try (await p))");
    // `await (e?)` keeps the other reading
    assert_eq!(init_sx("await (p?)"), "(await (paren (try p)))");
    assert_eq!(init_sx("await f(x)?"), "(try (await (call f x)))");
    assert_eq!(init_sx("Ok(await x?)"), "(call Ok (try (await x)))");
    assert_eq!(init_sx("await await p"), "(await (await p))");
    assert_eq!(init_sx("await a.b(c)"), "(await (call (. a b) c))");
    assert_eq!(init_sx("await net.recv(a, b)?"), "(try (await (call (. net recv) a b)))");
    round_trip("async function f(p: Pending<i32>): Result<i32, i32> {\n  const a = await p?;\n  const b = await (p?);\n  await p;\n  return Ok(await q()?);\n}\n");
    round_trip("async function f(): i32 {\n  return await c;\n}\n");
}

#[test]
fn await_in_odd_positions_does_not_crash() {
    for src in ["const x = await;\n", "const x = await ;\n", "const x = f(await);\n", "const x = await.y;\n"] {
        assert!(codes(src).contains(&"OXS-E0900"), "{src}: {:?}", codes(src));
    }
}

#[test]
fn spawn_is_a_member_name_only() {
    assert_eq!(init_sx("s.spawn(p)"), "(call (. s spawn) p)");
    assert_eq!(init_sx("s?.spawn(p)"), "(call (?. s spawn) p)");
    round_trip("async function f(s: Scope): void {\n  const t = s.spawn(g());\n}\n");
    // everywhere else the word stays reserved
    assert_eq!(codes("const spawn = 1;\n"), vec!["OXS-E0900"]);
    assert_eq!(codes("function f(): void { spawn g(); }\n"), vec!["OXS-E0900"]);
    assert_eq!(codes("struct S { spawn: i32; }\n"), vec!["OXS-E0900"]);
    // other reserved words after `.` are still reported
    assert_eq!(codes("const x = s.yield;\n"), vec!["OXS-E0900"]);
}

#[test]
fn defer_statement() {
    round_trip("function f(): void {\n  defer {\n    cleanup();\n  }\n  work();\n}\n");
    // other uses stay reserved
    assert_eq!(codes("function f(): void { defer g(); }\n"), vec!["OXS-E0900"]);
    assert_eq!(codes("const defer = 1;\n"), vec!["OXS-E0900"]);
    assert!(codes("function f(): void { defer: for (;;) { break defer; } }\n").contains(&"OXS-E0900"));
}

#[test]
fn select_statement() {
    round_trip(
        "async function f(rx: Rx, timer: Timer): void {\n  select {\n    case m = await rx.recv():\n      handle(m);\n    case _ = await timer.sleep_async(1000u32):\n      log.write(3, \"timeout\");\n  }\n}\n",
    );
    // `select` stays an ordinary name elsewhere
    assert_eq!(codes("const select = 1;\nfunction f(): i32 { return select; }\n"), Vec::<&str>::new());
    // an arm needs `await`
    assert!(codes("function f(): void { select { case v = g(): h(v); } }\n").contains(&"OXS-E0001"));
    assert!(codes("function f(): void { select {} }\n").contains(&"OXS-E0001"));
    // anything but `case` inside is an error and recovers
    assert!(codes("function f(): void { select { default: h(); } }\n").contains(&"OXS-E0001"));
    let (m, d) = parse_module("function f(): void { select { case a = await x: y(); case _ = await z: } }\n");
    assert!(d.is_empty(), "{d:?}");
    let ItemKind::Fn(f) = &m.items[0].kind else { panic!() };
    let StmtKind::Select(s) = &f.body.as_ref().unwrap().stmts[0].kind else { panic!() };
    assert_eq!(s.arms.len(), 2);
    assert!(matches!(s.arms[1].binding.kind, PatternKind::Wildcard));
}

#[test]
fn isolate_prefix_operator() {
    assert_eq!(init_sx("isolate producer(tx, 100)"), "(isolate (call producer tx 100))");
    round_trip("async function f(n: Network): void {\n  const p = n.spawn(isolate producer(ch.tx, 100));\n}\n");
    assert!(codes("const x = isolate 1;\n").contains(&"OXS-E0001"));
    assert_eq!(codes("const isolate = 1;\n"), vec!["OXS-E0900"]);
}

#[test]
fn the_three_gate_examples_of_the_spec_parse_and_round_trip() {
    let spec = std::fs::read_to_string(format!("{}/../../docs/stages/8.4a/async-spec.md", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut blocks = Vec::new();
    let mut cur: Option<String> = None;
    for l in spec.lines() {
        if let Some(c) = cur.as_mut() {
            if l.starts_with("```") {
                blocks.push(cur.take().unwrap());
            } else {
                c.push_str(l);
                c.push('\n');
            }
        } else if l.trim() == "```oxs-future" || l.trim() == "```oxs" {
            cur = Some(String::new());
        }
    }
    // whole modules only (the fragments of section 6 and 13.3 are statements)
    let modules: Vec<&String> = blocks.iter().filter(|b| b.contains("import {") || b.contains("function ")).collect();
    assert!(modules.len() >= 3, "{}", modules.len());
    for b in modules {
        let (_, d) = parse_module(b);
        assert!(d.is_empty(), "{b}\n{d:#?}");
        let out = fmt(b);
        assert_eq!(fmt(&out), out, "{b}");
    }
}

#[test]
fn uses_async_finds_every_form() {
    let yes = [
        "async function f(): void {}\n",
        "class C { async m(): void {} }\n",
        "interface I { async m(): void; }\n",
        "const f = async (x: i32): i32 => x;\n",
        "function g(f: async (x: i32) => i32): void {}\n",
        "async function f(): i32 { return await g(); }\n",
        "function f(): void { defer { g(); } }\n",
        "async function f(): void { select { case _ = await g(): h(); } }\n",
        "function f(): void { const p = isolate g(1); }\n",
    ];
    for s in yes {
        let (m, _) = parse_module(s);
        assert!(uses_async(&m), "{s}");
    }
    let no = [
        "function f(): i32 { return 1; }\n",
        "function f(scope: i32, select: i32): i32 { return scope + select; }\n",
        "const f = (x: i32): i32 => x;\n",
    ];
    for s in no {
        let (m, _) = parse_module(s);
        assert!(!uses_async(&m), "{s}");
    }
}
