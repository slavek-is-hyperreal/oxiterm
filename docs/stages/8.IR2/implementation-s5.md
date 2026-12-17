# 8.IR2 slice S5 "Facts core": what was done

Stage [8.IR2](spec.md) (OxiIR v2, owner decision D-65), slice S5, implemented against the accepted specification r14, on top of S4 ([implementation-s4.md](implementation-s4.md)). Branch `ir2-s5` (S4 plus `dev`). Author: Claude Sonnet 5.5 (implementation); review and the BAD ACTOR round are the lead's. **S5 is the first slice of the stage that changes what runs** (spec 10.2, "Optimisation"): results, trap kinds, log lines and leak counts are identical, fuel is never higher, the Wasm is not byte-identical.

## 0. Read this first: where S5 differs from the spec

1. **J1 does not see through `not`.** The lowering emits `x !== null` as `not(is_null x)` followed by a `br_if` (`expr.rs` `binary`), and F-2 (spec 8.6) accepts a `br_if` whose condition is a `cmp` or an `is_null`. The producer therefore covers `?.`, `?.method()`, `??`, `switch` on `null` and every other shape that branches directly on `is_null`, and not the `if (x !== null)` statement. The sites it leaves are counted (`FactStats::unopt_via_not`, section 3.1): **DECISION FOR THE LEAD** (section 7, item 1).
2. **Integer facts are produced only in `#check_facts` builds.** Nothing consumes them before S7 (`InBounds`, F-9), so in production they would be compile time and no gain (PG-8 has 0.02 of margin). `FactOptions::PRODUCTION` = `NonNull` only; `FactOptions::CHECK` = every kind, each followed by an `assert.fact`. The verifier accepts both (the mutation tests and the check builds exercise the integer rules).
3. **The J1b producer exists and finds nothing in the corpus** (`params_refined` 0): the arguments of a join are the plain values, not the refined ones, and a loop-carried value needs S7's `add` rule. The verifier side of J1b (fact-set subtyping, constants, dominance of the fact operands) is complete and tested.
4. **Not accepted until S7, by an explicit rule**: derived facts and `InBounds` (F-4), array facts on block parameters (F-6), F-9. Their rejection has tests.
5. **Producers run after the reference-count optimiser, at opt 1 only** (`oxiscript_lower::Options::facts`, `oxiscript_ir::facts::produce`, called by the driver after `opt::optimize`). Opt 0 stays exactly what the lowering emitted. The lowering splits `async` before `opt` in this tree, so every function the producers see is split-form (spec 6.0).
6. **The backend reads the fact off the operand's type** (F-7) in `erase_caps`, the step that already runs before layout: an `unopt` whose operand's type carries `NonNull` becomes the plain `opt` alias (`get; set`), a `refine` result is replaced by its operand everywhere and the instruction is dropped (no code, no local), and `renumber` closes the numbering. There is no side table.
7. **`unopt` rewrite instead of a new op.** After erasure the null-test-free unwrapping is `Op::Opt` (same code as `unopt` without the test); no `Op` variant was added.

## 1. What S5 contains

| Spec item (row S5) | Where | State |
|---|---|---|
| `refine` (split form only) accepted by the verifier | `verify.rs`: `check_refine`, `edge_guard`, `guard_gives`, `const_satisfies`; the operand-type closure of `inst` uses `base()`; `check_args`/`ret` use `is_subtype_of` | done |
| `fact_operands` accessors and `renumber` over value types | `build::renumber` rewrites `Op::fact_operands_mut` and the facts inside every `f.values[*].ty`; `Ty::map_ref_names` visits `Refined`; `Terminator::targets_mut` | done |
| producers J0/J1/J1b | `oxiscript-ir/src/facts.rs`: J1 `NonNull` (production), J1 integer comparison facts (check builds), J1b (`refine_params`); J0 is accepted by the verifier (a constant satisfies an integer fact with a constant operand) | done (J0 has no producer: it is `refine` of a constant, which no pass has a reason to write) |
| F-rules in the verifier | F-1, F-2 (`check_refine`), F-4 carry-over only (J3 a), F-6 for block parameters, F-7 (`erase.rs`), V-TYPE-3 (`check_args`) | done; F-9 and the derivations of J3 (b)-(d) are S7 |
| backends omit `unopt` null tests on `NonNull` | `oxiscript-wasm/src/erase.rs` (`erase_facts`), both pipelines | done |
| `#check_facts` and `assert.fact` | module attribute, `FactOptions::CHECK` (`OXI_FACTS=check`), `func.rs` `Op::AssertFact` (traps `assert`) | done |
| ownership model: `refine` aliases (O-6) | `ownership.rs` (`Model::with_drops` alias list), exemption of functions with `refine`/`assert.fact` removed from `Model` and `ownership_ext::is_exempt` | done |
| mutation tests for every F-rule | `oxiscript-ir/tests/ir2_s5.rs` | done |

## 2. Rules and how they are checked

| Rule | Check (verifier unless noted) | Mutation test (`oxiscript-ir/tests/ir2_s5.rs`) |
|---|---|---|
| F-1 | every fact of a `refine` has one justification: J0 (a constant satisfying an integer fact with a constant operand), J1 (an edge guard, F-2) or carry-over of a fact the operand's type carries (J3 a) | `f1_a_fact_without_a_justification_is_rejected` (no guard; a refine that claims `ge(0)` the operand does not carry; the wrong polarity; a comparison about other values; a stronger fact than the comparison gives), `j0_...` (a constant that does not satisfy) |
| F-2 | the `refine` is in a block with exactly one predecessor *edge* (a `br_if` with both targets in the block is two edges), that edge the `then` or `els` of a `br_if` on an `is_null` or an integer `cmp` of the refined value, and the fact follows from the comparison on that edge (the negation on the `els` edge, the mirror for the right operand, weaker facts implied, a constant named by the other side) | `f2_...` (two predecessors; both edges of a `br_if`; a `br` edge) and the accepted forms in `j1_accepts_...` |
| F-4 | derived facts: only carry-over exists; `InBounds` and the other derivations arrive with S7 and are refused with F-4 | `f4_derived_facts_arrive_with_slice_s7` |
| F-6 | integer facts and `NonNull` never become stale; array facts on a block parameter are refused until S7's per-loop resize check | `j1b_...` (the `inbounds` parameter) |
| F-7 | a backend relies only on the facts the operand's type carries at the use; no side table | `oxiscript-wasm/tests/ir2_s5_facts.rs` (`f7_...`: a refine next to an `unopt` of the plain value changes nothing) |
| J1b / V-TYPE-3 | an argument is accepted for a refined block parameter if its type is a subtype (`Ty::is_subtype_of`: the same base, a superset of the facts) or a constant that satisfies the facts; the fact operands are defined strictly before the block | `j1b_a_block_parameter_is_justified_by_every_incoming_argument` (a plain argument; an argument with weaker facts; a constant that satisfies / does not; a fact about a value of the block itself) |
| V-TYPE-2 | a refined type is the type of a `refine` result or of a block parameter of a block other than the entry | `tests/ir2_s1.rs` (the refined-block-parameter case was a V-TYPE-2 rejection in S1 and is a V-TYPE-3 rejection or an acceptance now; the only edited assertion of S1) |
| renumber | `build::renumber` rewrites the fact operands of `refine`/`assert.fact` and of every value type | `renumber_rewrites_fact_operands_in_ops_and_in_value_types`, `a_stale_fact_operand_is_an_error_not_a_panic` |
| O-6 | `Model::with_drops` makes a `refine` result an alias of its operand (the count is per root, like `opt`/`unopt`); `assert.fact` is a borrow | `o6_a_refine_aliases_...`, `o6_releasing_through_the_refined_name_...` (a leak and a double release through the refined name are found), and the harness's ownership pass over the compiler's output (3.3) |
| F-9 | not in S5 (S7) | |

A refined value is accepted wherever its base type is: the operand-type closure of `Verifier::inst` reads `base()`, `check_args`, branch arguments and `ret` use `is_subtype_of`; exact type equality remains for the result of a `refine` (V-OP-REFINE) and for `assert.fact`.

## 3. The gate, shown

Base for every comparison: the S5 head before the slice (S4 plus `dev`, `8005054`), a detached worktree, removed afterwards; both trees built with the same flags, debug (the harness) or release (OxiPerf, native), `CARGO_INCREMENTAL=0`.

TBD
