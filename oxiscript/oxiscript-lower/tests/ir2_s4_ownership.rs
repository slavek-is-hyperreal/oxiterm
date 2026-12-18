#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S4: the Ownership level on lowered programs. The v1 model must accept every non-exempt function
//! of the compiler's output at opt 0 and opt 1 (SG-3), and the extended checks (O-1 on every use, O-2, O-4, V-ATTR-3)
//! are reported: this test lists what they say about the lowering shapes the spec names (L-1 and the two patterns fixed
//! beforehand) so that the S4 report is reproducible.
mod common;
use oxiscript_ir::ownership_ext::ownership_report;
use oxiscript_lower::{compile_source_output, Options};

fn report(name: &str, src: &str, l1: bool) -> (usize, Vec<String>) {
    let mut ext = Vec::new();
    let mut model = 0;
    for opt in [0u8, 1] {
        let o = Options { opt_level: opt, flags: oxiscript_lower::LowerFlags { l1, ..Default::default() }, ..Options::default() };
        let out = compile_source_output(src, &[], &o).unwrap_or_else(|e| panic!("{name}: {e}"));
        let rep = ownership_report(&out.module);
        assert!(rep.errors.is_empty(), "{name} opt{opt}: the model rejects the output: {:#?}", rep.errors);
        model += rep.checked;
        ext.extend(rep.extended.iter().map(|e| format!("opt{opt} {e}")));
    }
    (model, ext)
}

const SHAPES: &[(&str, &str)] = &[
    (
        "recursive_nested_write",
        "struct N { c: N | null; v: i32; }\nstruct B { n: N; }\nexport function f(b: B): void { if (b.n.c !== null) { b.n.c.v = 1; } }\nexport function main(): void { const b: B = { n: { c: null, v: 0 } }; f(b); }\n",
    ),
    (
        "index_of_call_result",
        "struct S { xs: i32[]; }\nfunction make(): S { return { xs: [1, 2, 3] }; }\nexport function g(): i32 { const arr: i32[] = [1, 2, 3]; return make().xs[arr.length - 1]; }\nexport function main(): void { const r = g(); }\n",
    ),
    (
        "derived_equals",
        "struct P implements Eq { name: string; xs: i32[]; }\nexport function g(): bool { const a: P = { name: \"a\", xs: [1] }; const b: P = { name: \"a\", xs: [1] }; return a === b; }\nexport function main(): void { const r = g(); }\n",
    ),
    (
        "class_chain",
        "class A { n: string; constructor(n: string) { this.n = n; } }\nclass B { a: A; constructor(a: A) { this.a = a; } }\nexport function g(): i32 { const b = new B(new A(\"x\")); return b.a.n.byteLength; }\nexport function main(): void { const r = g(); }\n",
    ),
    (
        // BA-IR2-06: at opt 0 the index lowering retains the base around the index computation, and the release (the
        // function holds three counts then) used to end the protection of the borrowed array under O-2
        "ba_ir2_06_index_with_a_retained_base",
        "class L { v: i32; constructor(v: i32) { this.v = v; } }
class W { l: L; ls: L[]; constructor(l: L) { this.l = l; this.ls = []; } }
class P { w: W | null; ws: W[]; constructor() { this.w = null; this.ws = []; } }
class C {
  v: i32; c: C | null; cs: C[]; w: W | null; f: (() => i32) | null; u: U | null;
  constructor(v: i32) { this.v = v; this.c = null; this.cs = []; this.w = null; this.f = null; this.u = null; }
}
type U = { kind: \"c\"; c: C } | { kind: \"l\"; l: L; us: U[] };
function popWs(p: P): i32 { const x = p.ws.pop(); if (x !== null) { return x.l.v; } return 0; }
@host export function f(n: i32): i32 {
  let s = 0;
  let l0 = new L(1); let l1 = new L(2); let w0 = new W(l0); let w1 = new W(l1); let p0 = new P();
  for (let it = 0; it < n; it++) {
    if (p0.ws.length > 0) { const t217 = p0.ws[p0.ws.length - 1].l; s = s + popWs(p0) + t217.v; }
    if (p0.ws.length > 0) { const t520 = p0.ws[0]; p0.ws = []; s = s + t520.l.v; }
    p0 = new P();
  }
  return s;
}
",
    ),
];

#[test]
fn lowering_shapes_under_the_ownership_level() {
    for (name, src) in SHAPES {
        let (checked, ext) = report(name, src, true);
        assert!(checked > 0);
        // S6: with L-1 no shape is reported any more, the recursive nested write included
        assert!(ext.is_empty(), "{name}: {ext:#?}");
    }
}

/// The reference arm of L-1 (`flags.l1 = false`, the pre-S6 lowering): the recursive nested write is the one shape the
/// extended checks reject, O-2 in the function `f` only; the Ownership verifier is mandatory now, so the compiler
/// refuses the program (`OXS-E0702`). This is what S6's lowering change repairs.
#[test]
fn recursive_nested_write_without_l1_is_the_o2_shape() {
    // The strict level is on in debug builds, tests of debug builds and with OXI_OWNERSHIP; a release build without the
    // variable compiles at the Core level (S6 lead decision 2), so there is nothing to refuse there.
    if oxiscript_lower::ownership_level() != oxiscript_ir::VerifyLevel::OwnershipStrict {
        eprintln!("skipped: Ownership level is not strict in this build (release without OXI_OWNERSHIP)");
        return;
    }
    let (_, src) = SHAPES[0];
    let o = Options { flags: oxiscript_lower::LowerFlags { l1: false, ..Default::default() }, ..Options::default() };
    let e = compile_source_output(src, &[], &o).err().expect("the pre-S6 lowering is refused by the mandatory Ownership verifier").to_string();
    assert!(e.contains("OXS-E0702") && e.lines().all(|l| l.contains("[O-2]") && l.contains("@f.")), "{e}");
}
