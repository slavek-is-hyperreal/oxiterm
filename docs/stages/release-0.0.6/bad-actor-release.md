# BAD ACTOR round for the release (OxiScript 0.0.6 candidate, OxiUI 0.7.3)

Date: 2026-12-05. Reviewer: Claude (Opus), branch `ba-release-006` = `origin/dev` + `oxiperf-remote` (merged with `--no-ff`).
Scope: everything since `oxiscript-v0.0.5` plus the `oxiperf-remote` branch (OxiPerf on test machines, IEEE doubles on 32-bit x86,
wasmi portable dispatch on 32-bit x86). Every component already had its own round (see `bad-actor-rounds.md`); this round attacked
what the single-component rounds could not see: interactions between features merged in parallel, the native float fix as a
whole, regressions of the 2026-12-04 security fixes after later merges, and the release mechanics. Time box about 2.5 hours.

Commits: `7d599f5` (REL-01, CHANGELOG, security doc), `951069b` and `fd1c652` (REL-02), `b8f63ff` (report, REL-05 docs). Gate: run 47574657260 at `fd1c652`, green (the first run, 47573915343, failed on clippy 1.100 `map_unwrap_or` in the new test).

## Findings

| Id | Severity | Area | Input | Fix | Test |
|---|---|---|---|---|---|
| REL-01 | medium | D-57 x laws (`oxi test`) | a struct with a hand-written `equals` that pushes to a module-level array; `law l(x: i32) { const e: Evil = { x: x }; e === e }`, also through a generic `same<T extends Eq<T>>(a, b) { return a === b; }`, through derived `equals()`/`hash()` of a struct, array, nullable, union variant or generic argument holding it, and `A === B` in a global initialiser whose `equals` reads a later global | `===`/`!==` and the derived `equals()`/`hash()` now record the user `equals`/`hash` they run (walking fields, elements, variants and generic arguments) as calls; `===` on a type parameter is an unknown callee, like `x.equals(y)` through a bound already was. The law purity check (`OXS-E0125`) and the initialisation-order check (`OXS-E0123`) see them. Derived equality over plain data stays pure. | `oxiscript-check` `tests/bad_actor_laws.rs` `rel01_*` (5 tests; 4 fail without the fix) |
| REL-02 | medium (local DoS of `oxi test`) | laws generator x type DAGs (the NEON-10 shape) | `struct S{i} implements Eq { a: S{i-1}; b: S{i-1}; }` for i = 1..24 and `law big(x: S24) { x === x }`: `oxi check` takes 0.03 s, `oxi test` built 2^n value nodes per attempt (up to 2000 attempts) before discarding the oversized input: n = 14 4.7 s, n = 16 19 s with `--cases 3`, n = 24 hours, larger n out of memory; after that fix alone, n = 20 still took 4.7 s and n = 40 hung in the lowering (below); now n = 20 takes 0.13 s | the host-side generator works within a node budget (4096 value nodes per argument list; the encoded arguments must fit 4096 bytes anyway): it computes the smallest size of every law type (fixpoint over the type table) and spends the rest on array elements, `Some` and larger union variants; a law whose smallest input is larger is skipped at once with `OXS-L0003` and a distinct skip reason. Two more 2^n walks over the same DAG were in the laws lowering: the supported-type check (`check_supported`, now memoised per type) and the parameter type name (`show_ty`, now capped at about 1 KiB; `type T{i} = Pair<T{i-1}, T{i-1}>` printed 2^n characters) | `oxiscript-cli` `tests/test_cmd.rs` `ba_rel02_exponential_parameter_type_is_skipped_quickly` (S40 and a 24-level generic alias chain skipped in about a second, a fitting S8 + union law still passes) |
| REL-03 | high (release mechanics, not fixed: owner decision) | versioning | `scripts/oxiscript-version.sh` on this branch | none: the rule (`docs/oxiscript/VERSIONING.md`) gives **0.0.8 with `carry=1110`** (17 775 changed source lines since `oxiscript-v0.0.5`, +3), not 0.0.6; `--owner-release` also gives 0.0.8 (it keeps a bump of at least the counted steps). A tag `oxiscript-v0.0.6` is not producible by the documented rule; the lead and the owner choose the name (0.0.8 by the rule, or an owner decision recorded in VERSIONING.md and the tag message) before tagging. The manifests are still 0.0.5 (bump pending, lead). | — |
| REL-04 | low (docs) | release notes | CHANGELOG `Unreleased` | it did not mention the 2026-12-04 security fixes (including the operator-visible `/ws` Origin check and `OXITERM_ALLOWED_ORIGINS`), NEON-10 (`OXS-E0705`) or the media clip; added, fixed items only, with a pointer to `docs/security/fixed-2026-12-04.md`, which gained the NEON-10 row | — |
| REL-05 | low (docs) | native floats, D-48 | `docs/oxiscript/contracts.md` item 9 promised float determinism without the 32-bit x86 native caveat | one sentence: native builds on 32-bit x86 are IEEE only with SSE2, flags chosen from the `oxi` binary's architecture and the build machine's `/proc/cpuinfo` (build where it runs; never `-m32` or a cross compiler), the no-SSE2 fallback is not fully IEEE; the stale `run-on-host.sh` header (wrapper no longer needed) corrected | — |
| REL-06 | info | D-57 x `std/array` x laws | `equals(xs, ys)` from `std/array` in a law | `OXS-E0125`, by design (`T extends Eq<T>` calls through a bound): a law cannot compare arrays with it; write a concrete loop helper. Worth a line in the laws docs later. | — |
| REL-07 | info | float equality | `equals([NaN], [NaN])` (`std/array`, `f64.equals` is SameValueZero) is `true`; a derived `struct S implements Eq { v: f64[] }` gives `S === S` `false` (IEEE), and a derived `.equals()` on a struct with a `NaN` field is `false` while `f64.equals(NaN)` is `true`. Each is documented, but they disagree in practice. | — | — |

## What held

* D-57 x laws: struct, union, generic (`Box<P>`, `Pair<A, B>`), recursive (`List<T>`, `Tree<T>` with arrays and nullables) and nested
  (`List<List<string>>`) derived `===`/`hash` inside laws and at run time, across several monomorphisations of the same generic type;
  `NaN` fields fail reflexivity as documented and shrink.
* `std/collections` `Map`/`Set` keyed by derived `HashEq` structs, unions, nested generic structs, `std/date` `Date`; `std/regex` `Match`
  (hand-written `HashEq`) `===`; `std/json` `equals` and `stringify` round trip. `Captures` is a class, so `===` is identity (not attacked further).
* NEON-10 x D-57: the memoised substitution, matching and subtyping caches are keyed by interned type handles (per call in the checker,
  per concrete type in lowering), so no result leaks between monomorphisations. The cumulative 5 M step budget is far from legitimate
  programs: a program importing every `std` module used about 6 000 steps, the `std-preview` drivers 75 to 2 900.
* `std/array` after the hand merge: `insertAt`/`removeAt`, the three laws, `clone` and `equals` read end to end; all `std` laws pass.
* Native floats: `-ffp-contract=off` stays in `cc_flags` and in the OxiPerf `c-gcc` build; the float flags are part of the native cache key;
  `float_flags()` is empty on every non-x86 architecture (64-bit x86 and ARM unchanged). On 32-bit x86 every binary that links wasmi
  (`oxi`, `oxiperf`, `oxiterm-server`, `oxiterm-cli`) gets `portable-dispatch` through feature unification (`cargo tree --target i686-unknown-linux-gnu`).
* Security fixes of 2026-12-04: the later diffs to the server, renderer, core and web (media clip `b4f1cd4`, `46a08fc`, TCSS colour `feb1000`)
  were re-read for regressions; the fixes' code paths are still in place and the new clip tail is validated on the client (finite, non-negative numbers).
* Release checks: `scripts/check-no-local-paths.sh` ok; `node scripts/check-wasm-bundles.mjs` ok (11 files); `oxi explain` knows
  `OXS-E0117`, `E0129`, `E0705`, `L0001`..`L0003`; the `std/*` lists in `AGENTS.md` and `llms.txt` match the exported functions
  (methods and constants are summarised, not listed).

## Not covered

* The site build (`node sites/build.mjs && node sites/check.mjs`): `sites/.build` is missing in this worktree, so it was not run (needs the bundles).
* Behaviour on a real 32-bit x86 machine: the IEEE flags and wasmi portable dispatch were verified only by the author on the Eee PC;
  `float_steps_are_ieee_double_not_x87` passes trivially on the 64-bit CI runners. A CPU without SSE2 was not available (an `i686` Rust build of `oxi` needs SSE2 anyway).
* `float_flags()` keys on the `oxi` binary's architecture and the build machine's CPU, not the C compiler's target: documented (REL-05), not changed.
* Security: no new attacks on the server, SSH or Spotify example beyond the regression re-read; the playground, OxiUI page scripts and
  the browser local mode were not run.
* `std/csv`, `std/encoding`, `std/random`, `std/regex`, `std/json`, `std/js` internals (each had its own round); OxiPerf result files and the `oxiperf-remote` shell scripts beyond the float flags.
* The REL-02 test would hang rather than fail if the bug came back; only the CI job timeout would catch it.
