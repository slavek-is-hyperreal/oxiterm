# D-57 structural equality through `implements`: BAD ACTOR round

Date: 2026-12-05. Attacked branch `gemini-d57-eq` (a75d407, merged dev a0857dc). Attack list: `===` and hash consistency, float refusal in `Hash` (nested, generic, union variant), generic bounds, recursion and depth, narrowed variants, nullable fields, arrays of structs, classes inside structs, mutation then comparison, `Map`/`Set` churn and leaks, hand-written `equals` next to `implements Eq`, the `OXS-E0110` fix, docs examples.

## Result

1 medium found and fixed (D57-01); everything else held. 2 low and 2 info open.

| Id | Weight | Input | Expected | Was | Fix | Test |
|---|---|---|---|---|---|---|
| D57-01 | medium | `struct K implements HashEq { id: i32; tag: string; equals(o: K): bool { return this.id === o.id; } }`, then `m.set({id:7,tag:"a"}, 1); m.has({id:7,tag:"b"})` | equal values hash equal, so `has` is `true`; or the declaration is refused | accepted; `===` was `true` but the compiler-derived `hash` covered `tag`, the hashes differed and the `Map` lost the entry (the contract "equal values hash equal" was broken by the compiler, not by the user) | `OXS-E0117`: a struct that writes `equals` by hand and implements `Hash`/`HashEq` must write `hash()` too; documented in grammar.md | `oxiscript-check/tests/bad_actor_d57.rs::hand_written_equals_with_derived_hash_is_refused` |

## Open

| Id | Weight | Observation |
|---|---|---|
| D57-02 | low | The `OXS-E0110` fix for a generic struct (`struct R<T>`) inserts `implements Eq` after the type parameters, which then fails with `OXS-E0117` ("write `<T extends Eq>`"); the fix is `maybe-incorrect`, so `--fix` never applies it unasked, but it could add the bound as a second edit. |
| D57-03 | low | D-57 says classes keep identity; a class field inside a derived `Eq` struct is refused unless the class has `equals` (then `equals` is used, while `===` on the class itself stays identity). Safe and consistent with the hash rule, but the decision text should say it. |
| D57-04 | info | Derived `equals` on a recursive type recurses like a hand-written function: a 1000-node list traps with `OXS-E0421` (call stack too deep), exactly as a hand-written `eq(a.tail, b.tail)` does. It is a clean trap, not a crash (test below). A loop for the last field of a recursive variant would lift it. |
| D57-05 | info | A class without `equals` as a field of a struct deriving `Eq` is an error (see D57-03), so `Eq` never silently compares references inside a value. |

## What was attacked and held

* `===`/`!==` on nested structs, unions, arrays, nullable fields (`Pt | null` against `Pt`, `null`, itself), narrowed variants, recursive trees (`T[]` children), floats (`NaN !== NaN` even for the same value, `-0.0 === 0.0`).
* `Hash` refused with `OXS-E0129` or `OXS-E0117` for a float in: a direct field, a nested struct, a generic argument (`HBox<f64>`), a union variant (`f32`), an array, a nullable, an array of nullables, and at instantiation (`Map<Box<f64>, i32>`). Names of the type and the field are in the message. `-0.0` against `0.0` and `NaN` can therefore never reach a hash.
* Generic `Box<T extends Eq>`: `T` without a bound and `Box<NoEq>` both fail with a message naming the missing bound; polymorphic recursion (`W<W<T>>`) ends with `OXS-E0113`, no hang.
* Same-named structs in three modules, all `HashEq`: no symbol collision (each compares and hashes by its own fields).
* Hand-written `equals`: wrong parameter, wrong result or `mutating` are `OXS-E0117`; the hand-written one wins over derivation in `===`, in `Map` lookups with a hand-written `hash`, and inside outer derived structs.
* Mutation: `let b = a; a.bump()` leaves `b` and a `Map` key untouched (value semantics), `a === b` becomes `false`.
* `Map`/`Set` churn (set, remove, reinsert, clear) with keys holding arrays, strings, nullable structs, `i8`, `u64`, enums, unions: the live count tracked by the program equals `size()`, and `deinit` reports no leak (`Prog::finish`); lost-entry coverage against an independent Rust model is also in Gemini's differential test (`d57_eq.rs`).
* The `OXS-E0110` fix edits: a struct, a union alias, a generic alias (after the type parameters), an existing `implements` list on one line and over several lines (`, Eq`), an imported struct (the edit targets the declaring file).
* Docs and llms.txt examples compile under `cargo test -p oxiscript-cli` (see verification).

## Verification

`cargo test -p oxiscript-check -p oxiscript-lower -p oxiscript-cli` green (lower also with `OXI_TARGET=web` for the D-57 files); clippy with `-D warnings`; gate run recorded in `docs/stages/bad-actor-rounds.md`.
