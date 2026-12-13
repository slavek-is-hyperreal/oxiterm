#![allow(clippy::all, clippy::pedantic, clippy::nursery)]
//! BAD ACTOR round over the async/isolates wave (stage 8.4 + 8.2b follow-ups),
//! lowering findings. See `docs/stages/8.4/bad-actor-wave.md`.
mod common;
use common::*;
use oxiscript_runtime::Grants;
use oxiscript_wasm::RuntimeMode;

const HDR: &str = "import { Log } from \"host:log\";\n";

/// Run `main` in Linked release and Linked debug runtime (stale-object trap,
/// freed-memory poisoning); both must log `want` and end with 0 live objects.
fn run_both(body: &str, want: &[&str]) {
    let src = format!("{HDR}{body}");
    for debug in [false, true] {
        let wasm = compile_with_mode(&src, RuntimeMode::Linked, debug);
        let env = env();
        let mut rt = env
            .host
            .instantiate(&wasm, Grants::all())
            .unwrap_or_else(|e| panic!("debug={debug}: instantiate/main: {e}"));
        let got: Vec<String> = env.sink.lines().into_iter().map(|l| l.msg).collect();
        assert_eq!(got, want, "debug={debug}");
        let live = rt.deinit().unwrap_or_else(|e| panic!("debug={debug}: deinit: {e}"));
        assert_eq!(live, 0, "debug={debug}: leaked {live}");
    }
}

/// BA-W-02a: a simple index (`arr.length - 1`) evaluated its own borrowed member
/// read whose `flush_pending` released the OWNED base of the outer chain
/// (`make()`) before the outer `ArrayGet`.
#[test]
fn ba_w02a_index_member_does_not_release_outer_owned_base() {
    run_both(
        r#"
class Box { xs: string[]; constructor() { this.xs = ["first-element", "last-element"]; } }
function make(): Box { return new Box(); }
export function main(log: Log): void {
  const arr: i32[] = [1, 2];
  const s = make().xs[arr.length - 1];
  log.write(2, s);
  const t = make().xs[arr[0] - 1];
  log.write(2, t);
  const n = make().xs[make().xs.length - 1].byteLength;
  log.write(2, `${n}`);
}
"#,
        &["last-element", "first-element", "12"],
    );
}

/// BA-W-02b: derived `equals` passed an unretained `ArrayGet` load to a user
/// `equals` that can drop the element (here: it pops itself off the shared array).
#[test]
fn ba_w02b_derived_eq_retains_loads_passed_to_user_equals() {
    run_both(
        r#"
class Holder { xs: C[]; constructor() { this.xs = []; } }
class C implements Eq<C> {
  n: i32;
  h: Holder;
  tag: string;
  constructor(n: i32, h: Holder) { this.n = n; this.h = h; this.tag = `tag-${n}`; }
  equals(other: C): bool {
    this.h.xs.pop();
    return this.tag.equals(other.tag);
  }
}
struct S implements Eq { xs: C[]; }
export function main(log: Log): void {
  const h = new Holder();
  const a = new C(1, h);
  const b = new C(1, h);
  h.xs.push(a);
  const s1: S = { xs: h.xs };
  const s2: S = { xs: [b] };
  const a2 = h.xs;
  log.write(2, `${a2.length}`);
  log.write(2, `${s1 === s2}`);
}
"#,
        &["1", "true"],
    );
}

/// BA-W-02a, the spec reviewer's repro (`i32[]` field, constructor argument).
#[test]
fn ba_w02a_reviewer_repro() {
    run_both(
        r#"
class Box {
  xs: i32[];
  constructor(xs: i32[]) {
    this.xs = xs;
  }
}
function make(): Box {
  return new Box([10, 20, 30]);
}
export function main(log: Log): void {
  const arr: i32[] = [0, 0];
  const v = make().xs[arr.length - 1];
  log.write(2, `${v}`);
}
"#,
        &["20"],
    );
}

/// BA-W-02b, the spec reviewer's repro: user `equals` replaces the global that holds
/// the compared struct, freeing its array and the element in use.
#[test]
fn ba_w02b_reviewer_repro_global_reset() {
    run_both(
        r#"
class Evil {
  v: i32;
  constructor(v: i32) {
    this.v = v;
  }
  equals(o: Evil): bool {
    reset();
    return this.v === o.v;
  }
}
struct W implements Eq {
  es: Evil[];
}
let G: W = { es: [new Evil(1)] };
let H: W = { es: [new Evil(1)] };
function reset(): void {
  G = { es: [] };
}
export function main(log: Log): void {
  log.write(2, `${G === H}`);
}
"#,
        &["true"],
    );
}

/// BA-W-02b, hash side: a user `hash` that pops itself off the array the derived
/// hash is walking (the element's only owner).
#[test]
fn ba_w02b_derived_hash_retains_loads_passed_to_user_hash() {
    run_both(
        r#"
class Holder { xs: C[]; constructor() { this.xs = []; } }
class C {
  h: Holder;
  tag: string;
  constructor(n: i32, h: Holder) { this.h = h; this.tag = `tag-${n}`; }
  hash(): u64 {
    this.h.xs.pop();
    return this.tag.hash();
  }
}
struct S implements Hash { xs: C[]; }
export function main(log: Log): void {
  const h = new Holder();
  h.xs.push(new C(7, h));
  const s1: S = { xs: h.xs };
  const v = s1.hash();
  log.write(2, `${h.xs.length}:${v !== 0u64}`);
}
"#,
        &["0:true"],
    );
}
