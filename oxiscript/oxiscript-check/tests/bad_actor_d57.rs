//! BAD ACTOR round for D-57 (structural equality through `implements`): checker side.
#![allow(clippy::pedantic)]

mod common;
use common::*;

#[test]
fn hand_written_equals_with_derived_hash_is_refused() {
    // `equals` ignores `tag`, the derived `hash` would include it: equal values hash differently
    // and a `Map` or `Set` keyed by this struct loses entries (BA D57-01)
    let got = codes(
        r#"
struct K implements HashEq {
  id: i32;
  tag: string;
  equals(o: K): bool { return this.id === o.id; }
}
"#,
    );
    assert_eq!(got, vec![("OXS-E0117".to_string(), 2)], "{got:?}");
    // writing both by hand, or only `hash`, or only `equals` under `Eq`, stays fine
    assert_ok(
        r#"
struct Both implements HashEq {
  id: i32;
  tag: string;
  equals(o: Both): bool { return this.id === o.id; }
  hash(): u64 { return (this.id as u64); }
}
struct OnlyHash implements HashEq {
  id: i32;
  hash(): u64 { return (this.id as u64); }
}
struct OnlyEq implements Eq {
  id: i32;
  tag: string;
  equals(o: OnlyEq): bool { return this.id === o.id; }
}
"#,
    );
}

#[test]
fn derived_hash_refuses_floats_wherever_they_hide() {
    // nested struct, generic argument, union variant, array, nullable, array of nullable
    let src = r#"
struct Box<T extends Eq> implements Eq { v: T; }
struct HBox<T extends HashEq> implements HashEq { v: T; }
struct F implements Eq { a: f64; }
struct InStruct implements Hash { f: F; }
struct InGeneric implements Hash { b: HBox<f64>; }
type U implements HashEq = { kind: "a"; f: f32 } | { kind: "b"; n: i32 };
struct InArr implements Hash { xs: f64[]; }
struct InNull implements Hash { o: f32 | null; }
struct InArrNull implements Hash { o: (f64 | null)[]; }
export function use(m: Map<Box<f64>, i32>): void {}
"#;
    let got = show(src);
    for line in [5, 6, 7, 8, 9, 10] {
        assert!(
            got.lines().any(|l| l.starts_with("OXS-E0117") && l.contains(&format!("line {line}:")) || l.contains(&format!("line {line}:")) && l.starts_with("OXS-E0129")),
            "line {line} must be refused:\n{got}"
        );
    }
}

#[test]
fn generic_eq_needs_a_bounded_parameter_and_reports_it() {
    let got = show(
        r#"
struct Box<T> implements Eq { v: T; }
struct NoEq { n: i32; }
struct Ok<T extends Eq> implements Eq { v: T; }
export function f(a: Ok<NoEq>): bool { return true; }
"#,
    );
    assert!(got.contains("OXS-E0117"), "{got}");
    assert!(got.contains("extends Eq"), "the message must name the missing bound:\n{got}");
}
