#![allow(clippy::doc_markdown)]
//! Stage 8.Lim (D-44) in the playground: it never grants more than its own caps and never unlimited
//! fuel; a program that asks for more gets a message ("limits_refused"), not an out-of-fuel trap.
use oxiscript_playground::run::{run_json, DEFAULT_FUEL};
use serde_json::Value;

fn run(src: &str, fuel: u64) -> Value {
    serde_json::from_str(&run_json(src, fuel)).unwrap()
}
fn prog(attr: &str, body: &str) -> String {
    format!("import {{ Log }} from \"host:log\";\n\n{attr}\nexport function main(log: Log): void {{\n{body}\n}}\n")
}
const HELLO: &str = "  log.write(2, \"hello\");";
const SPIN: &str = "  let i: i64 = 0;\n  while (true) {\n    i = i +% 1;\n  }";

#[test]
fn a_request_above_the_cap_gets_a_message_not_out_of_fuel() {
    let v = run(&prog("@limits(fuel: 50000000)", SPIN), DEFAULT_FUEL);
    assert_eq!(v["ok"], true);
    assert_eq!(v["stop"]["reason"], "limits_refused", "{v}");
    assert_eq!(v["stop"]["code"], "OXS-E0432");
    let d = v["stop"]["detail"].as_str().unwrap();
    assert!(d.contains("fuel 50000000") && d.contains("at most 10000000"), "{d}");
    assert_eq!(v["lines"].as_array().unwrap().len(), 0, "nothing ran");
    // the same program without the request runs into out_of_fuel as before
    let v = run(&prog("", SPIN), DEFAULT_FUEL);
    assert_eq!(v["stop"]["reason"], "out_of_fuel");
}

#[test]
fn unlimited_is_never_granted_in_the_playground() {
    for attr in ["@limits(fuel: \"unlimited\")", "@limits(fuel: 1)\n@limits(fuel: 2)"] {
        let v = run(&prog(attr, SPIN), DEFAULT_FUEL);
        // the duplicate is a compile error; the unlimited request is refused
        if v["ok"] == true {
            assert_eq!(v["stop"]["reason"], "limits_refused", "{v}");
            assert!(v["stop"]["detail"].as_str().unwrap().contains("unlimited"), "{v}");
        }
    }
}

#[test]
fn memory_above_the_cap_is_refused_and_below_it_is_granted() {
    let v = run(&prog("@limits(memory: 64)", HELLO), DEFAULT_FUEL);
    assert_eq!(v["stop"]["reason"], "limits_refused", "{v}");
    let v = run(&prog("@limits(fuel: 100000, memory: 2)", HELLO), DEFAULT_FUEL);
    assert!(v["stop"].is_null(), "{v}");
    assert_eq!(v["lines"][0]["msg"], "hello");
}

#[test]
fn the_cap_is_the_fuel_the_page_passes() {
    // a page that raises its own budget raises what a program may request, never more
    let v = run(&prog("@limits(fuel: 50000000)", HELLO), 100_000_000);
    assert!(v["stop"].is_null(), "{v}");
    let v = run(&prog("@limits(fuel: 150000000)", HELLO), 100_000_000);
    assert_eq!(v["stop"]["reason"], "limits_refused", "{v}");
}

#[test]
fn a_program_without_a_request_is_unchanged() {
    let v = run(&prog("", HELLO), DEFAULT_FUEL);
    assert!(v["stop"].is_null());
    assert_eq!(v["lines"][0]["msg"], "hello");
}

#[test]
fn max_memory_lowers_the_default_for_a_program_without_a_request_too() {
    use oxiscript_playground::run::{compile, run_wasm_cfg, RunConfig, PLAYGROUND_TARGET};
    // the program asks for nothing and builds a ~1.6 MB array
    let src = prog("", "  let a: i32[] = [];\n  let i = 0;\n  while (i < 400000) {\n    a.push(i);\n    i = i + 1;\n  }\n  log.write(2, \"done\");");
    let wasm = compile(&src).unwrap();
    // control: with the default 16 MiB (and the same ample fuel) it finishes
    let ctl = run_wasm_cfg(&wasm, &RunConfig::new(DEFAULT_FUEL * 10, PLAYGROUND_TARGET));
    assert!(ctl.stop.is_none() && ctl.lines.iter().any(|l| l.msg == "done"), "control: {:?}", ctl.stop);
    // under an operator maximum of 1 MiB it stops for memory, not for fuel
    let mut cfg = RunConfig::new(DEFAULT_FUEL * 10, PLAYGROUND_TARGET);
    cfg.max_memory_mib = Some(1);
    let r = run_wasm_cfg(&wasm, &cfg);
    let reason = r.stop.as_ref().map(|s| s.reason);
    assert!(matches!(reason, Some("out_of_memory" | "memory_bounds")), "expected a memory stop, got {reason:?}");
    assert!(!r.lines.iter().any(|l| l.msg == "done"));
}

#[test]
fn a_plain_program_still_loads_under_a_one_mib_operator_maximum() {
    use oxiscript_playground::run::{compile, run_wasm_cfg, RunConfig, PLAYGROUND_TARGET};
    let wasm = compile(&prog("", HELLO)).unwrap();
    let mut cfg = RunConfig::new(DEFAULT_FUEL, PLAYGROUND_TARGET);
    cfg.max_memory_mib = Some(1);
    let r = run_wasm_cfg(&wasm, &cfg);
    assert!(r.stop.is_none(), "{:?}", r.stop);
    assert_eq!(r.lines[0].msg, "hello");
}
