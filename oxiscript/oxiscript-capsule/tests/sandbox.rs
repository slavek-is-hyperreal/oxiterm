//! The capsule host: canonical ABI both ways, limits, failure isolation, restart, and the rule that a
//! capsule only reaches what it was given. Modules are hand-written WAT (no C compiler needed).
use oxiscript_capsule::abi::Val;
use oxiscript_capsule::{CallError, Capsule, CapsuleLimits, CapsuleSpec, FailKind};

const CALC_WIT: &str = "interface calc { add: func(a: s32, b: s32) -> s32; bump: func() -> s32; shout: func(s: string) -> string; \
    boom: func(); spin: func(); hog: func() -> s32; sum: func(b: list<u8>) -> u32; evens: func() -> list<s32>; }";

const CALC: &str = r#"
(module
  (memory (export "memory") 2)
  (data (i32.const 64) "\01\00\00\00\02\00\00\00\03\00\00\00")
  (global $heap (mut i32) (i32.const 4096))
  (global $counter (mut i32) (i32.const 0))
  (func $realloc (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (local $p i32)
    (local.set $p (i32.and (i32.add (global.get $heap) (i32.sub (local.get 2) (i32.const 1))) (i32.sub (i32.const 0) (local.get 2))))
    (global.set $heap (i32.add (local.get $p) (local.get 3)))
    (local.get $p))
  (func (export "add") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))
  (func (export "bump") (result i32)
    (global.set $counter (i32.add (global.get $counter) (i32.const 1)))
    (global.get $counter))
  (func (export "shout") (param $p i32) (param $n i32) (result i32)
    (local $d i32)
    (local.set $d (call $realloc (i32.const 0) (i32.const 0) (i32.const 1) (i32.add (local.get $n) (i32.const 1))))
    (memory.copy (local.get $d) (local.get $p) (local.get $n))
    (i32.store8 (i32.add (local.get $d) (local.get $n)) (i32.const 33))
    (i32.store (i32.const 16) (local.get $d))
    (i32.store (i32.const 20) (i32.add (local.get $n) (i32.const 1)))
    (i32.const 16))
  (func (export "boom") (unreachable))
  (func (export "spin") (loop $l (br $l)))
  (func (export "hog") (result i32)
    (loop $l
      (if (i32.ne (memory.grow (i32.const 16)) (i32.const -1)) (then (br $l))))
    (unreachable))
  (func (export "sum") (param $p i32) (param $n i32) (result i32)
    (local $i i32) (local $s i32)
    (loop $l
      (if (i32.lt_u (local.get $i) (local.get $n))
        (then
          (local.set $s (i32.add (local.get $s) (i32.load8_u (i32.add (local.get $p) (local.get $i)))))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $l))))
    (local.get $s))
  (func (export "evens") (result i32)
    (i32.store (i32.const 16) (i32.const 64))
    (i32.store (i32.const 20) (i32.const 3))
    (i32.const 16)))
"#;

fn limits() -> CapsuleLimits {
    CapsuleLimits { fuel: 2_000_000, memory_mib: 1, time_ms: 2_000, max_payload: 4096 }
}

fn load_with(wat_src: &str, wit: &str, l: CapsuleLimits, needs: &[&str]) -> Result<Capsule, String> {
    let wasm = wat::parse_str(wat_src).unwrap();
    let needs: Vec<String> = needs.iter().map(|s| (*s).to_string()).collect();
    Capsule::load(&CapsuleSpec { name: "t", wasm: &wasm, wit, limits: l, needs: &needs }).map_err(|e| e.0)
}

fn calc() -> Capsule {
    load_with(CALC, CALC_WIT, limits(), &[]).unwrap()
}

fn idx(c: &Capsule, name: &str) -> usize {
    c.wit().exports.iter().position(|f| f.name == name).unwrap()
}

fn call(c: &mut Capsule, name: &str, args: &[Val]) -> Result<Val, CallError> {
    let i = idx(c, name);
    c.call_vals(i, args)
}

fn failed(r: Result<Val, CallError>) -> (FailKind, String) {
    match r {
        Err(CallError::Failed(f)) => (f.kind, f.message),
        other => panic!("expected a capsule failure, got {other:?}"),
    }
}

#[test]
fn scalars_strings_and_lists_cross_the_boundary() {
    let mut c = calc();
    assert_eq!(call(&mut c, "add", &[Val::Int(40), Val::Int(2)]).unwrap(), Val::Int(42));
    assert_eq!(call(&mut c, "add", &[Val::Int(-5), Val::Int(2)]).unwrap(), Val::Int(-3));
    assert_eq!(call(&mut c, "shout", &[Val::Str("héllo".into())]).unwrap(), Val::Str("héllo!".into()));
    assert_eq!(call(&mut c, "shout", &[Val::Str(String::new())]).unwrap(), Val::Str("!".into()));
    let bytes = Val::List((1..=10).map(Val::Int).collect());
    assert_eq!(call(&mut c, "sum", &[bytes]).unwrap(), Val::Int(55));
    assert_eq!(call(&mut c, "evens", &[]).unwrap(), Val::List(vec![Val::Int(1), Val::Int(2), Val::Int(3)]));
    // a value outside the WIT type's range is the caller's error, not a capsule failure
    assert!(matches!(call(&mut c, "add", &[Val::Int(1 << 40), Val::Int(0)]), Err(CallError::BadCall(m)) if m.contains("range")));
    assert!(matches!(call(&mut c, "add", &[Val::Str("x".into()), Val::Int(0)]), Err(CallError::BadCall(_))));
    assert!(c.is_running());
}

const VARIANTS_WIT: &str = "interface v { record point { x: s32, y: s32 } variant num { int(s64), real(f64), none } \
    half: func(o: option<s32>) -> option<s32>; ident: func(n: num) -> num; manhattan: func(p: point) -> s32; }";

const VARIANTS: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "half") (param i32 i32) (result i32)
    (if (i32.eqz (local.get 0))
      (then (i32.store8 (i32.const 32) (i32.const 0)))
      (else
        (i32.store8 (i32.const 32) (i32.const 1))
        (i32.store (i32.const 36) (i32.div_s (local.get 1) (i32.const 2)))))
    (i32.const 32))
  (func (export "ident") (param i32 i64) (result i32)
    (i32.store8 (i32.const 48) (local.get 0))
    (i64.store (i32.const 56) (local.get 1))
    (i32.const 48))
  (func (export "manhattan") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1))))
"#;

#[test]
fn records_options_and_variants_use_the_canonical_layout() {
    let mut c = load_with(VARIANTS, VARIANTS_WIT, limits(), &[]).unwrap();
    let some = |n: i128| Val::Variant(1, Some(Box::new(Val::Int(n))));
    assert_eq!(call(&mut c, "half", &[some(-9)]).unwrap(), some(-4));
    assert_eq!(call(&mut c, "half", &[Val::Variant(0, None)]).unwrap(), Val::Variant(0, None));
    // f64 travels through the joined i64 slot of the variant and comes back bit for bit
    let real = Val::Variant(1, Some(Box::new(Val::F64(-0.1))));
    assert_eq!(call(&mut c, "ident", std::slice::from_ref(&real)).unwrap(), real);
    let int = Val::Variant(0, Some(Box::new(Val::Int(i64::MIN.into()))));
    assert_eq!(call(&mut c, "ident", std::slice::from_ref(&int)).unwrap(), int);
    assert_eq!(call(&mut c, "ident", &[Val::Variant(2, None)]).unwrap(), Val::Variant(2, None));
    assert_eq!(call(&mut c, "manhattan", &[Val::Record(vec![Val::Int(3), Val::Int(-8)])]).unwrap(), Val::Int(-5));
}

#[test]
fn a_trap_stays_inside_the_capsule_and_restart_gives_a_fresh_one() {
    let mut c = calc();
    assert_eq!(call(&mut c, "bump", &[]).unwrap(), Val::Int(1));
    assert_eq!(call(&mut c, "bump", &[]).unwrap(), Val::Int(2));
    let (kind, msg) = failed(call(&mut c, "boom", &[]));
    assert_eq!(kind, FailKind::Trap);
    assert!(msg.contains("unreachable"), "{msg}");
    assert!(!c.is_running());
    // every call is refused until the program restarts the capsule
    assert_eq!(failed(call(&mut c, "add", &[Val::Int(1), Val::Int(1)])).0, FailKind::NotRunning);
    c.restart().unwrap();
    assert!(c.is_running());
    assert_eq!(c.restarts(), 1);
    // new memory and globals: the counter starts again
    assert_eq!(call(&mut c, "bump", &[]).unwrap(), Val::Int(1));
}

#[test]
fn fuel_memory_and_time_are_the_capsules_own_limits() {
    let mut c = load_with(CALC, CALC_WIT, CapsuleLimits { fuel: 50_000, ..limits() }, &[]).unwrap();
    let (kind, _) = failed(call(&mut c, "spin", &[]));
    assert_eq!(kind, FailKind::OutOfFuel);
    assert!(c.last_fuel_used() >= 49_000 && c.last_fuel_used() <= 50_000, "{}", c.last_fuel_used());
    c.restart().unwrap();
    // a cheap call still fits the same budget
    assert_eq!(call(&mut c, "add", &[Val::Int(1), Val::Int(2)]).unwrap(), Val::Int(3));
    assert!(c.last_fuel_used() < 1000);

    let mut c = calc();
    let (kind, msg) = failed(call(&mut c, "hog", &[]));
    assert_eq!(kind, FailKind::OutOfMemory, "{msg}");

    // lots of fuel, a short wall clock: the time limit stops the loop
    let l = CapsuleLimits { fuel: CapsuleLimits::MAX_FUEL, time_ms: 100, ..limits() };
    let mut c = load_with(CALC, CALC_WIT, l, &[]).unwrap();
    let t = std::time::Instant::now();
    let (kind, _) = failed(call(&mut c, "spin", &[]));
    assert_eq!(kind, FailKind::TimeLimit);
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn two_capsules_from_one_module_share_nothing() {
    let mut a = calc();
    let mut b = calc();
    assert_eq!(call(&mut a, "bump", &[]).unwrap(), Val::Int(1));
    assert_eq!(call(&mut a, "bump", &[]).unwrap(), Val::Int(2));
    assert_eq!(call(&mut b, "bump", &[]).unwrap(), Val::Int(1));
    let _ = failed(call(&mut a, "boom", &[]));
    // b is untouched by a's failure
    assert!(b.is_running());
    assert_eq!(call(&mut b, "bump", &[]).unwrap(), Val::Int(2));
}

#[test]
fn a_capsule_reaches_only_the_capabilities_it_was_given() {
    let fs = r#"(module (import "host:fs@1" "open" (func (param i32) (result i32))) (memory (export "memory") 1)
        (func (export "go") (result i32) (call 0 (i32.const 0))))"#;
    let e = load_with(fs, "interface i { go: func() -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("host:fs@1") && e.contains("not given"), "{e}");
    // even with `log` granted, host:fs stays out
    let e = load_with(fs, "interface i { go: func() -> s32; }", limits(), &["log"]).unwrap_err();
    assert!(e.contains("host:fs@1"), "{e}");
    // an unknown grant is refused when the capsule is built
    let e = load_with(CALC, CALC_WIT, limits(), &["fs"]).unwrap_err();
    assert!(e.contains("only `log`"), "{e}");

    let log = r#"(module (import "oxi:capsule/log" "write" (func (param i32 i32 i32))) (memory (export "memory") 1)
        (data (i32.const 8) "hello from inside\1b[31m")
        (func (export "go") (result i32) (call 0 (i32.const 2) (i32.const 8) (i32.const 21)) (i32.const 7)))"#;
    let e = load_with(log, "interface i { go: func() -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("not given") && e.contains("needs"), "{e}");
    let mut c = load_with(log, "interface i { go: func() -> s32; }", limits(), &["log"]).unwrap();
    assert_eq!(call(&mut c, "go", &[]).unwrap(), Val::Int(7));
    let lines = c.take_log();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("hello from inside"), "{lines:?}");
    assert!(!lines[0].contains('\u{1b}'), "terminal control bytes must be neutralised: {lines:?}");
}

#[test]
fn an_abusive_module_is_a_failure_not_a_host_problem() {
    // a result string pointing outside memory, one with invalid UTF-8, a misaligned list, an allocator that lies
    let wit = "interface i { out-of-bounds: func() -> string; bad-utf8: func() -> string; misaligned: func() -> list<s32>; \
               echo: func(s: string) -> string; huge-list: func() -> list<u64>; bad-bool: func() -> bool; }";
    let m = r#"(module
        (memory (export "memory") 1)
        (data (i32.const 100) "\ff\fe")
        (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 70000))
        (func (export "out-of-bounds") (result i32) (i32.store (i32.const 16) (i32.const 65000)) (i32.store (i32.const 20) (i32.const 5000)) (i32.const 16))
        (func (export "bad-utf8") (result i32) (i32.store (i32.const 16) (i32.const 100)) (i32.store (i32.const 20) (i32.const 2)) (i32.const 16))
        (func (export "misaligned") (result i32) (i32.store (i32.const 16) (i32.const 101)) (i32.store (i32.const 20) (i32.const 2)) (i32.const 16))
        (func (export "echo") (param i32 i32) (result i32) (i32.const 0))
        (func (export "huge-list") (result i32) (i32.store (i32.const 16) (i32.const 8)) (i32.store (i32.const 20) (i32.const 0x7fffffff)) (i32.const 16))
        (func (export "bad-bool") (result i32) (i32.const 7)))"#;
    for (name, args, needle) in [
        ("out-of-bounds", vec![], "outside"),
        ("bad-utf8", vec![], "UTF-8"),
        ("misaligned", vec![], "aligned"),
        ("echo", vec![Val::Str("x".into())], "cabi_realloc"),
        ("huge-list", vec![], "memory"),
        ("bad-bool", vec![], "bool"),
    ] {
        let mut c = load_with(m, wit, limits(), &[]).unwrap();
        let (kind, msg) = failed(call(&mut c, name, &args));
        assert_eq!(kind, FailKind::Abi, "{name}: {msg}");
        assert!(msg.contains(needle), "{name}: {msg}");
        assert!(!c.is_running());
    }
}

#[test]
fn load_checks_the_module_against_the_wit_file() {
    // a missing export, a wrong signature, a missing allocator, a bad module, a bad limit
    let e = load_with(CALC, "interface i { nope: func(); }", limits(), &[]).unwrap_err();
    assert!(e.contains("does not export `nope`"), "{e}");
    let e = load_with(CALC, "interface i { add: func(a: s64, b: s32) -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("core type"), "{e}");
    let no_alloc = r#"(module (memory (export "memory") 1) (func (export "f") (param i32 i32) (result i32) (i32.const 0)))"#;
    let e = load_with(no_alloc, "interface i { f: func(s: string) -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("cabi_realloc"), "{e}");
    let no_mem = r#"(module (func (export "f") (result i32) (i32.const 0)))"#;
    let e = load_with(no_mem, "interface i { f: func() -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("memory"), "{e}");
    let e = Capsule::load(&CapsuleSpec { name: "t", wasm: b"not wasm", wit: CALC_WIT, limits: limits(), needs: &[] }).map(|_| ()).unwrap_err();
    assert!(e.0.contains("not a valid core Wasm module"), "{e}");
    let e = load_with(CALC, CALC_WIT, CapsuleLimits { fuel: 0, ..limits() }, &[]).unwrap_err();
    assert!(e.contains("limits out of range"), "{e}");
    // a module that declares more memory than its limit
    let big = r#"(module (memory (export "memory") 64) (func (export "f") (result i32) (i32.const 0)))"#;
    let e = load_with(big, "interface i { f: func() -> s32; }", limits(), &[]).unwrap_err();
    assert!(e.contains("memory"), "{e}");
    // a start function would run code before any limit applies to a call: refused
    let start = r#"(module (memory (export "memory") 1) (func $s (loop $l (br $l))) (start $s) (func (export "f") (result i32) (i32.const 0)))"#;
    assert!(load_with(start, "interface i { f: func() -> s32; }", limits(), &[]).is_err());
}

#[test]
fn the_wire_calls_check_their_arguments() {
    use oxiscript_capsule::wire;
    let mut c = calc();
    let i = idx(&c, "add");
    let mut args = Vec::new();
    for v in [40i32, 2] {
        args.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(c.call(i, &args).unwrap(), 42i32.to_le_bytes());
    // malformed bytes, trailing data, an unknown function and a payload over the limit: the caller's fault, the capsule keeps running
    for bad in [&args[..7], &[args.clone(), vec![0]].concat()[..]] {
        assert!(matches!(c.call(i, bad), Err(CallError::BadCall(_))));
    }
    assert!(matches!(c.call(99, &args), Err(CallError::BadCall(_))));
    let s = idx(&c, "shout");
    let mut big = 5000u32.to_le_bytes().to_vec();
    big.extend(vec![b'a'; 5000]);
    assert!(matches!(c.call(s, &big), Err(CallError::BadCall(m)) if m.contains("limit")));
    assert!(c.is_running());
    // a string that claims more bytes than it has
    assert!(matches!(c.call(s, &[255, 255, 255, 127, b'x']), Err(CallError::BadCall(_))));
    // round trip through the wire codec
    let wit = c.wit().clone();
    let f = &wit.exports[s];
    let mut arg = Vec::new();
    wire::encode(&wit, &f.params[0].1, &Val::Str("ok".into()), &mut arg).unwrap();
    let out = c.call(s, &arg).unwrap();
    assert_eq!(wire::decode(&wit, f.result.as_ref().unwrap(), &out).unwrap(), Val::Str("ok!".into()));
}
