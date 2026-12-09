//! Stage 8.N part 3a: `VerifyOptions::allow_user_bridge` and `check_rt_import_with`.

use oxiscript_ir::{parse_module, verify, verify_with, VerifyOptions};

#[test]
fn user_bridge_imports_require_allow_user_bridge_flag() {
    let ir = r#"module test {
  import @u("oxi:rt", "oxb_u_1234abcd") : fn(str) -> i32;
  import @tk("oxi:rt", "oxb_take_i64") : fn() -> i64;
  fn @main() -> () {
    bb0():
      ret;
  }
}
"#;
    let m = parse_module(ir).expect("valid IR");
    let errs_default = verify(&m);
    assert_eq!(errs_default.len(), 2, "expected default verify to reject both: {errs_default:#?}");

    let errs_allowed = verify_with(
        &m,
        VerifyOptions {
            allow_user_bridge: true,
            ..VerifyOptions::default()
        },
    );
    assert_eq!(errs_allowed, [], "allow_user_bridge=true must permit valid user-bridge imports");
}

#[test]
fn invalid_user_bridge_signatures_are_refused_even_when_enabled() {
    let bad_ir = r#"module test {
  import @u("oxi:rt", "oxb_u_bad") : fn(ptr) -> str;
  fn @main() -> () {
    bb0():
      ret;
  }
}
"#;
    let m = parse_module(bad_ir).expect("valid IR");
    let errs = verify_with(
        &m,
        VerifyOptions {
            allow_user_bridge: true,
            ..VerifyOptions::default()
        },
    );
    assert!(!errs.is_empty(), "invalid user bridge signature must be rejected");
}
