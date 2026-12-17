#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S6: the Ownership level and callbacks passed to the linked bridge (`oxi:rt` `oxb_*`). The bridge's
//! `OxiFn` borrows the closure for the call (it never releases it), unlike a host import, which keeps it (`ir.md` 4):
//! a function that forwards its borrowed `fn` parameter to a bridge export is correct and must be accepted; an import that
//! really consumes (a scheduler import, a host import) is still checked as consuming.
use oxiscript_ir::*;

const HDR: &str = "oxiir 2\nmodule \"t\"\n";
const BRIDGE: &str = "import @visit = \"oxi:rt\" \"oxb_regex_compiled_regex_visit_matches\" (i32, str, fn(str, i32) -> bool) -> i32\n";

fn strict(m: &Module) -> Vec<VerifyError> {
    verify_with(m, VerifyOptions { level: VerifyLevel::OwnershipStrict, ..VerifyOptions::default() })
}

#[test]
fn a_borrowed_fn_parameter_forwarded_to_a_bridge_export_is_accepted() {
    let src = format!("{HDR}{BRIDGE}\nfunc @f(%h: i32, %t: str, %cb: fn(str, i32) -> bool) -> i32 {{\nentry:\n  %n: i32 = call @visit(%h, %t, %cb)\n  ret %n\n}}\n");
    let m = parse_module(&src).unwrap();
    assert_eq!(strict(&m), vec![], "{src}");
}

#[test]
fn an_owned_fn_given_to_a_bridge_export_must_still_be_released() {
    // the bridge borrows: the caller's own reference is its to release, so a missing `release` is a leak
    let leak = format!("{HDR}{BRIDGE}\nfunc @f(%h: i32, %t: str, %cb: own fn(str, i32) -> bool) -> i32 {{\nentry:\n  %n: i32 = call @visit(%h, %t, %cb)\n  ret %n\n}}\n");
    let m = parse_module(&leak).unwrap();
    assert!(strict(&m).iter().any(|e| e.rule == "O-1" && e.msg.contains("leak")), "{:?}", strict(&m));
    let ok = leak.replace("  ret %n", "  release %cb\n  ret %n");
    assert_eq!(strict(&parse_module(&ok).unwrap()), vec![], "{ok}");
}

#[test]
fn an_import_that_consumes_its_fn_argument_is_still_caught() {
    // the scheduler import keeps the closure: passing a borrowed one is a count error (mutation of the accepted case)
    let src = format!(
        "{HDR}import @spawn = \"oxi:rt\" \"oxi_sched_spawn\" (fn() -> i32, fn() -> void) -> u64\n\nfunc @f(%a: fn() -> i32, %b: fn() -> void) -> void {{\nentry:\n  %id: u64 = call @spawn(%a, %b)\n  ret\n}}\n"
    );
    let m = parse_module(&src).unwrap();
    let e = strict(&m);
    assert!(e.iter().any(|e| e.rule == "O-1" && e.msg.contains("consumed at count 0")), "{e:?}");
}
