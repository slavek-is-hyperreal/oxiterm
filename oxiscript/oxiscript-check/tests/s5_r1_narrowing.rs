//! 8.S5 round R1, AWFY findings F-3 and F-4: null narrowing survives a field write through the narrowed
//! variable (in a closure or a loop) but never survives a write that can really change what the variable is.
mod common;
use common::*;

const OK: &str = include_str!("../../oxiscript-lower/tests/fixtures/s5_r1/narrow_ok.oxs");

const DECLS: &str = "class P { v: i32 = 0; d: i32[] = [0, 0]; }\nstruct Inner { v: i32; }\nstruct S { inner: Inner | null; n: i32; }\n";

fn with(body: &str) -> String {
    format!("{DECLS}{body}")
}

#[test]
fn f3_f4_accepted_programs() {
    assert_ok(OK);
    // the exact repros of the findings
    assert_ok(&with(
        "function c(p: P | null): i32 {\n  const f = (q: P | null): i32 => {\n    if (q === null) {\n      return 0;\n    }\n    q.v = 1;\n    return q.v;\n  };\n  return f(p);\n}",
    ));
    assert_ok(&with(
        "class D { count: i32 = 0; }\nfunction l(work: P | null, data: D): i32 {\n  if (work === null) {\n    return 0;\n  }\n  work.v = 0;\n  for (let i = 0; i < 2; i++) {\n    data.count += 1;\n    work.d[i] = data.count;\n  }\n  return work.v;\n}",
    ));
}

#[test]
fn narrowing_dies_when_the_variable_is_rebound() {
    run_cases(&[
        (
            "closure_rebinds_variable",
            "class P { v: i32 = 0; }\nfunction a(p: P | null): i32 {\n  let q: P | null = p;\n  if (q === null) {\n    return 0;\n  }\n  const f = (): void => {\n    q = null;\n  };\n  f();\n  return q.v; //! E0105\n}",
        ),
        (
            "loop_rebinds_variable",
            "class P { v: i32 = 0; }\nfunction b(p: P | null): i32 {\n  let w: P | null = p;\n  if (w === null) {\n    return 0;\n  }\n  for (let i = 0; i < 2; i++) {\n    w = null;\n  }\n  return w.v; //! E0105\n}",
        ),
        (
            "while_rebinds_variable_after_use",
            "class P { v: i32 = 0; }\nfunction b(p: P | null): i32 {\n  let w: P | null = p;\n  let n = 0;\n  while (w !== null && n < 3) {\n    n += w.v;\n    w = null;\n  }\n  return w.v; //! E0105\n}",
        ),
    ]);
}

#[test]
fn narrowing_of_a_struct_field_dies_when_the_field_is_written() {
    run_cases(&[
        (
            "loop_writes_narrowed_field",
            &with("function c(s: S): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  for (let i = 0; i < 2; i++) {\n    s.inner = null;\n  }\n  return s.inner.v; //! E0105\n}"),
        ),
        (
            "closure_called_writes_narrowed_field",
            &with("function d(s: S): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  const f = (): void => {\n    s.inner = null;\n  };\n  f();\n  return s.inner.v; //! E0105\n}"),
        ),
        (
            "loop_copies_other_struct_field",
            &with("function e(s: S, t: S): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  for (let i = 0; i < 2; i++) {\n    s.inner = t.inner;\n  }\n  return s.inner.v; //! E0105\n}"),
        ),
        // the closure is created while the fact holds, the write happens after it, in the enclosing function
        (
            "write_after_closure_creation",
            &with("function g(s: S): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  const f = (): i32 => s.inner.v; //! E0105\n  s.inner = null;\n  return f();\n}"),
        ),
        (
            "write_in_other_branch_after_closure_creation",
            &with("function h(s: S, c: bool): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  const f = (): i32 => s.inner.v; //! E0105\n  if (c) {\n    s.inner = null;\n  }\n  return f();\n}"),
        ),
        (
            "mutating_call_after_closure_creation",
            "struct Inner { v: i32; }\nstruct S {\n  inner: Inner | null;\n  mutating clear(): void {\n    this.inner = null;\n  }\n}\nfunction m(s: S): i32 {\n  if (s.inner === null) {\n    return 0;\n  }\n  const f = (): i32 => s.inner.v; //! E0105\n  s.clear();\n  return f();\n}",
        ),
    ]);
}

#[test]
fn a_field_write_of_another_name_keeps_the_narrowing() {
    assert_ok(&with(
        "function k(p: P | null, s: S): i32 {\n  if (p === null) {\n    return 0;\n  }\n  const f = (): void => {\n    s.n = 1;\n  };\n  f();\n  p.v = s.n;\n  return p.v;\n}",
    ));
}

/// F-2 is fixed in the lowering; the definite-assignment rule the lowering relies on is unchanged.
#[test]
fn uninit_assigned_only_in_a_loop_is_still_rejected() {
    run_cases(&[(
        "loop_only",
        "class B { n: i32 = 0; }\nfunction f(n: i32): B {\n  let last: B;\n  for (let i = 0; i < n; i++) {\n    last = new B();\n  }\n  return last; //! E0118\n}",
    )]);
}
