# awfy_deltablue: Are We Fast Yet DeltaBlue

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. **The upstream file is not committed** (its licence is not verified): run `bench/oxiperf/drivers/fetch_restricted_upstream.sh` first (the workflow does). There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 2000` in the `server` profile, `5` for `--quick` (chain/projection test size (upstream innerBenchmarkLoop)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_deltablue: port of the Are We Fast Yet DeltaBlue (upstream deltablue.js, pinned in upstream/PIN,
fetched at run time, not committed: see PIN). run(n) = AWFY's innerBenchmarkLoop(n): chainTest(n) then
projectionTest(n), whose own checks decide the result. Checksum 1 = every check passed, 0 = one failed.
Deviations (see the suite README):
 * no `extends`, no interface-typed values: AbstractConstraint/BinaryConstraint/UnaryConstraint/
   EditConstraint/StayConstraint/EqualityConstraint/ScaleConstraint are ONE class Constraint with a `kind`
   and a `switch` in every method; unary constraints keep their output in `v1`; the unused variable slots hold
   a shared sentinel Variable instead of null; direction is 0 (null), 1 (forward), 2 (backward).
 * som's Vector is ported (generic, without `remove`: `===` is not defined on a type parameter, so removing a
   constraint is a function over Vector<Constraint>); Plan is a Vector<Constraint> plus a function.
 * som's IdentityDictionary is ported keyed by Sym (identity `===` on the concrete class); resize is omitted
   (8 entries never exceed the 16 buckets).
 * the lambdas upstream passes to forEach/inputsDo/inputsHasOne/constraintsConsuming are written as loops.
 * `throw` becomes the Planner's `failed` flag; unused propagateFrom is omitted; Vector.sort is ported with a
   real swap (upstream's swap throws "Not Implemented"; the benchmark never sorts more than one element).
 * variable values are f64, as JavaScript numbers.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.

## Licence and takedown

The upstream JavaScript of this benchmark carries no licence header; it points to terms of the original author (Mario Wolczko) that we could not retrieve. The upstream file is therefore **not** committed (it is fetched at measurement time, checked by SHA-256). The OxiScript translation in `main.oxs` is kept in the repository by the owner's decision (2026-12-02), as a benchmark port for research and comparison. **If you hold rights to the original and object to this translation, please open an issue in this repository's issue tracker on GitHub; it will be removed promptly.**
