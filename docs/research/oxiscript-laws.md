# OxiScript laws: state of the art and a plan

Status: research note, 2026-12-02. Nothing here is decided; decisions are the owner's. Companion documents: [grammar.md](../oxiscript/grammar.md) (section 2.6), [contracts.md](../oxiscript/contracts.md), [abi.md](../oxiscript/abi.md) (reason codes), [roadmap](../roadmap/oxiscript.md) (D-11, D-15, D-32, D-48, D-49, stages 8.S4a/b/c, 8.5), [executor model spec](oxiscript-executor-model-spec.md), [SIMD/GPU design](oxiscript-simd-gpu-design.md).

How to read the evidence marks used below:

* **[S]** a source I opened in this session (link given).
* **[U]** unverified: cited from memory with a DOI or official address, not re-read in this session. Check before relying on it.
* **[P]** our proposal, estimate or hypothesis. Not a fact about the world.
* **[R]** a fact about our repository, read in this session.

Terms are explained where first used. A short glossary of the main ones:

* **Property-based testing (PBT):** instead of writing example inputs by hand, you state a property ("sorting twice equals sorting once") and the tool generates many inputs and looks for one that breaks it.
* **Shrinking:** after a failing input is found, the tool makes it smaller and simpler, so the report shows a minimal counterexample instead of a 200-element array.
* **SMT solver:** a program (Z3, cvc5) that decides logical formulas over integers, bit-vectors (fixed-width integers with wrap-around), arrays and floats. If it says "no counterexample exists", that is a proof.
* **Bounded model checking:** a program is unrolled up to a fixed number of loop iterations and handed to a solver. "No bug found" is a proof only up to that bound, unless the tool also proves that no longer run is possible.

---

## 0. Summary and recommendation

1. **What exists [R].** `law` parses and type-checks. The body must be a pure `bool` expression; `when` is a precondition. Nothing runs a law: `oxi test` does not exist, `OXS-L0001` ("counterexample found") and `OXS-L0002` ("not proven, only tested") are registered and never emitted. Ten laws already live in `std/collections.oxs` (hash/equality consistency for the primitive types) and nothing executes them, so today they are comments with syntax.
2. **Two defects in the plan, found by running the checker [R].**
   * A generic law that calls a method of its bound (`law antisym<T extends Cmp<T>>(a: T, b: T) { a.compare(b) === -b.compare(a) }`) is rejected with `OXS-E0125` ("a law cannot ... call interface-bound methods"). A concrete law calling a concrete method is accepted. D-15 and the 8.S4a gate ("an Ord-like interface finds a seeded inconsistent comparator") need exactly the rejected form.
   * `interface` bodies accept only method signatures; `law` inside an interface is a syntax error (`OXS-E0001`). D-15 ("an `interface` may declare laws") has no grammar yet.
3. **State of the art says:** the cheap, high-yield layer is property-based testing with *integrated* shrinking (Hypothesis, Hedgehog) and biased generators (special values, duplicates). It finds most bugs in practice but proves nothing. For our types, a large class of laws is **exhaustively decidable** (anything over `bool`, `u8`, `i8`, enums, small unions: at most about 2^16 cases) and a much larger class is **decidable by an SMT solver on bit-vectors** (integer laws over `i32`/`u64`, wrapping or checked). Those two are the sweet spot: cheap, real proofs, no hand-written proof language.
4. **Laws as permission to optimise (D-49 axis 4) is sound only if the evidence is strong.** GHC's `RULES` and Futhark's `reduce` both *trust* the programmer, and both document that a wrong claim silently gives wrong results [S]. We can do better because we own the checker and the test runner.
5. **Recommendation (build order, details in section 8):**
   1. Fix the checker so generic laws over bounds are allowed and purity is checked per instance; add `law` to `interface` grammar (small, unblocks D-15). 
   2. 8.S4a: `oxi test` with a **choice-sequence generator and integrated shrinking** (Hypothesis style), deterministic seeds, special-value pools, vacuity and give-up reporting, per-case fuel. Add the **exhaustive** mode for small domains in the same slice; it is nearly free and upgrades "tested" to "proved" for many std laws.
   3. Define an **evidence ladder** (tested < exhaustive < bounded-proved < proved < proof-checked) and print it in every law outcome, in the same JSON as the placement report. Only evidence at or above "proved" may change code generation (D-49). Tested evidence may only produce a report remark ("would be allowed").
   4. SMT (L3) with the 8.5 safety profile, restricted first to loop-free integer/bit-vector laws. Lean/hand proofs (L4) only after we have data on how many laws the solver cannot decide.
   5. Measure before expanding: seeded-bug detection rate (mutation score), cases per second, vacuity rate, solver success rate and time (section 8).

---

## 1. What our specification already says

| Source | Content | Consequence |
|---|---|---|
| grammar.md 2.6 [R] | `law name<T>(params) when pre { stmts; tail }`; tail is `bool`; "law bodies may call any pure function, no host capabilities"; three levels, same syntax | Syntax is frozen enough; levels are tools over the checked AST (contracts.md: "checking levels are tools over the checked AST, not language changes") |
| D-11 [R] | Level 1 tested in dev builds (QuickCheck/Hypothesis style, shrinking); level 2 SMT in the `safety` profile; level 3 written proofs only when the solver fails; unproven law in `safety` is a compile error | Our "L1..L4" below splits D-11's level 1 into tested and exhaustive, and adds bounded vs unbounded proof, so numbering differs (section 4) |
| D-15 [R] | Interface laws, checked for every type satisfying the interface as a generic bound; "a comparator or hash is checked, not trusted" | Needs the two fixes in section 0.2 |
| D-16 [R] | Bug shapes (8.S4c) | Separate; a failing law counterexample can be fed to shape generalisation later [P] |
| D-32 [R] | No external auditor now; formal tools with permissive licences; claims about standards only after own research | Evidence must be machine-readable and honest; never say "certified". Z3 (MIT) and cvc5 (BSD) fit; Why3 (LGPL) excluded |
| D-48 [R] | One budget unit on every target; same program uses exactly the same number of units on every executor | A reordered reduction must still charge the *reference* cost (section 6.3, item 4) |
| D-49 [R] | (4): "laws give the compiler permission to optimise (a law that a reduction is associative, or holds within a tolerance, allows reordering for SIMD/GPU that C may not do without -ffast-math)" | Sections 6 and 7 |
| P-5 [R] | Report with stable codes; only language-defined facts are `@expect`-assertable; "the same assertions serve as certification evidence" | Law outcomes should be entries of the same report family |
| P-9 [R] | No undefined behaviour, defined float behaviour, reproducible compiler output | The test runner itself must be deterministic: same seed, same cases, on every target |
| 8.S4a [R] | `oxi test`, inputs from parameter types, shrinking, emit L0001/L0002, interface laws for `Ord`, hash consistency; gate: seeded bugs found, seeded inconsistent comparator found | Our baseline scope |
| 8.5 [R] | SMT (Z3/cvc5), lemmas, `requires/ensures/invariant` as debug assertions, evidence package "designed to be qualifiable, never certified"; unproven law in `safety` = compile error | Where L3/L4 live |
| Executor spec [R] | Reduce is only over *named* operators (integer `+%`, `*%`, `&`, `\|`, `^`, `min`, `max`, float `reduceSum` with a fixed tree R-L0-3); `Array.reduce` with a user closure stays a sequential fold; saturating `+\|` is not associative; plain trapping `+` is never vectorised; class E (exact), C (within envelope, `wgsl`), A (`@approx(ulp: N)`); R-CLS-4: float on a class C/A executor is forbidden in `safety`; R-L0-2: a trap must be that of the lowest element index | The D-49 permission is a *future* extension: today there is no way for a user function to be a parallel reduction operator |
| abi.md / codes.rs [R] | Code class `L` is "law outcome"; class/severity pairing enforced; `L` currently accepts only `error` and `warning` | A "law proved" outcome cannot be an `L` code without extending the pairing (section 5.3) |

Facts about the repository state, checked in this session:

* Seed: only `FUZZ_SEED` (with `FUZZ_CASES`) exists, in an `oxiterm-fb` fuzz test [R]. No `OXI_FUZZ_SEED` name exists anywhere in the repository. The name is a proposal in section 5.2.
* The ten std laws compare e.g. `!(a === b) || (a.equals(b) && a.hash() === b.hash())` over two random `i32`: with uniform random 32-bit inputs the left side `a === b` is almost never true, so the law is almost always vacuously true. The float laws pass trivially unless NaN, `-0.0`, infinities are generated. This is the main generator risk and drives section 5.1.

---

## 2. State of the art, grouped by what we need

### 2.1 Property-based testing (PBT)

**Classics.** QuickCheck (Claessen and Hughes, ICFP 2000) introduced random generation from types, with `Arbitrary` instances and separate `shrink` functions [U: https://doi.org/10.1145/351240.351266]. Its weakness is that shrinking is written by hand and may produce values the generator would never produce, which then fail for the wrong reason (a broken invariant, not the bug).

**Integrated shrinking.** Two designs remove the separate shrinker:

* *Hedgehog* generates a **tree** of values: the root is the generated value, the children are its shrinks, evaluated lazily. Shrinks obey the generator's invariants by construction [S: [Hedgehog README](https://hackage.haskell.org/package/hedgehog-1.1/candidate/src/README.md), [Haskell-Cafe description](https://mail.haskell.org/pipermail/haskell-cafe/2018-June/129271.html)]. A known limit is that bind (dependent generation) shrinks poorly in the tree model; the `falsify` library exists to address that [S: [falsify docs](https://hackage.haskell.org/package/falsify-0.2.0/docs/falsify.txt)].
* *Hypothesis* shrinks the **sequence of random choices** the generator made, not the value. Any shrunk example is one the generator could have produced, so every generator gets a shrinker for free. The ECOOP 2020 paper by MacIver and Donaldson describes the reducer, reports that it works well, and also reports a scaling problem whose cause is not settled [S: [paper](https://www.doc.ic.ac.uk/~afd/papers/2020/ECOOP_Hypothesis.pdf), DOI 10.4230/LIPIcs.ECOOP.2020.13, [Hypothesis guide: strategies that shrink](https://github.com/HypothesisWorks/hypothesis/blob/master/guides/strategies-that-shrink.rst)].

Test-case reduction as a field starts with delta debugging (Zeller and Hildebrandt, IEEE TSE 2002) [U: https://doi.org/10.1109/32.988498], which Hypothesis' reducer and C-Reduce-style tools build on. Rust's `proptest` follows the value-tree line [U: https://proptest-rs.github.io/proptest/]; `fast-check` (JavaScript) [U: https://fast-check.dev/] and `PropEr` (Erlang) [U: https://proper-testing.github.io/] are the other mature members. I did not compare their internals in this session.

**Guided generation.** Pure random generation rarely reaches interesting inputs. Three families fix that:

* *Coverage-guided PBT:* FuzzChick instruments the program and keeps and mutates inputs that reach new control-flow branches; hand-tuned generators can still be faster, but need insight and effort [S: [OOPSLA 2019, Lampropoulos, Hicks, Pierce](https://www.cs.umd.edu/~mwh/papers/fuzzchick.pdf)]. Zest (JQF) turns a random generator into a deterministic function of a byte sequence and mutates the bytes with coverage feedback; the paper reports 1.03x to 2.81x more branches covered in the semantic-analysis stage than baselines and 10 new bugs [S: [Semantic Fuzzing with Zest, ISSTA 2019](https://arxiv.org/abs/1812.00078)]. That "generator as a function of a byte string" is the same idea as Hypothesis' choice sequence, and it is what lets one engine do both PBT and fuzzing.
* *Targeted PBT:* the user (or the tool) supplies a numeric "how close to failing" score and the search hill-climbs on it (Löscher and Sagonas, ISSTA 2017) [U: https://doi.org/10.1145/3092703.3092711]; Hypothesis exposes the same idea as `target()` [U: https://hypothesis.readthedocs.io/].
* *Enumerative testing:* SmallCheck tests **all** values up to a size bound [U: https://doi.org/10.1145/1411286.1411292]; Feat gives random access into the enumeration, so one definition serves random and exhaustive testing, and the paper reports properties Feat can falsify that SmallCheck cannot [S: [Feat paper](https://www.cs.tufts.edu/~nr/cs257/archive/jonas-duregard/feat.pdf), via search summary]; LeanCheck is a simpler tiers-of-sizes variant using more memory [S: [LeanCheck FAQ](https://hackage.haskell.org/package/leancheck-0.9.4/docs/doc/faq.md)].

**What we take.** The Hypothesis/Zest design, one engine where a generator is a deterministic function of a choice sequence: it gives shrinking for free, exact replay, and a future coverage-guided mode (8.S4c and the BAD ACTOR fuzzers can reuse it). Enumeration for small domains is a different strategy of the *same* generator (section 4.2).

### 2.2 Algebraic laws on interfaces

* *Haskell:* type classes (Eq, Ord, Monoid) carry documented laws that the compiler does not check. Libraries check them by testing: `quickcheck-classes` bundles law sets per class [U: https://hackage.haskell.org/package/quickcheck-classes]. *Scala:* Typelevel's Discipline packages laws as reusable rule sets that any instance test imports [U: https://github.com/typelevel/discipline]. The pattern is the same: **a law set is a library value, instantiated per type**.
* *Rust:* `Ord` documents what an implementation must satisfy (the `<` operator is a strict weak order, a total order when `==` is mathematical equality; exactly one of `a<b`, `a==b`, `a>b`; transitive) and says that violating this is a *logic error* with unspecified behaviour but never undefined behaviour [S: [std::cmp::Ord](https://doc.rust-lang.org/std/cmp/trait.Ord.html)]. `Hash` documents `k1 == k2 -> hash(k1) == hash(k2)` and that `HashMap` relies on it [S: [std::hash::Hash](https://doc.rust-lang.org/std/hash/trait.Hash.html)]. The compiler checks none of this. These two statements are exactly D-15's `Ord` and hash laws, so our interface laws would be the *machine-checked version of a contract that Rust only documents*.

**What we take.** Laws attached to the interface (D-15), instantiated per instance, plus a std "law library" for `Eq`, `Hash`, `Ord`, and the reduction-related ones in section 6. Float caveats are mandatory: IEEE comparison is not a total order because of NaN; our own `equals` already chose SameValueZero (std.md) and `std/collections.oxs` states laws for it.

### 2.3 From tests to proofs

* *Bounded model checking.* CBMC unrolls loops to a bound and decides the result with a SAT/SMT solver on bit-precise integers [U: https://doi.org/10.1007/978-3-540-24730-2_15]. Kani brings this to Rust: harnesses (which look like tests with symbolic inputs) are compiled from MIR to CBMC; the 2026 paper adds function and loop contracts to go beyond bounded checking [S: [Kani: A Model Checker for Rust, arXiv 2607.01504](https://arxiv.org/abs/2607.01504), as reported by search; I did not read the PDF]. The relevant point for us is the **UX**: a Kani harness is "a test with symbolic inputs", which is almost exactly what a `law` is.
* *SMT-based deductive verifiers.* Dafny (Boogie then Z3) [S: [Leino, arXiv 1412.4395](https://arxiv.org/pdf/1412.4395), [Microsoft Research page](https://www.microsoft.com/en-us/research/project/dafny-a-language-and-program-verifier-for-functional-correctness/)]; Verus (Rust, SMT, proofs written in Rust, modes separating spec from code) [S: [Verus, OOPSLA 2023](https://arxiv.org/pdf/2303.05491.pdf), DOI 10.1145/3586037]; Prusti (Rust, built on the Viper verification infrastructure, specifications as attributes) [U: https://www.pm.inf.ethz.ch/research/prusti.html]; Creusot (Rust to Why3) [U: https://doi.org/10.1007/978-3-031-17244-1_6]; Liquid Haskell/Liquid Types (refinement types checked by SMT) [U: https://doi.org/10.1145/1375581.1375602]; F* and Why3 [U, not read]. The Kani paper says Verus needs proof code where Kani needs only contracts and harnesses [S, same Kani result]. Annotation burden is the main cost reported everywhere.
* *Proof assistants.* Lean 4 is a proof assistant and programming language [U: https://doi.org/10.1007/978-3-030-79876-5_37, believed CADE-28 2021, not CAV]. Realistic only as a last resort and for an export path, not as a user-facing step [P].
* *Solver engine.* Z3 [U: https://doi.org/10.1007/978-3-540-78800-3_24] and cvc5 support the SMT-LIB bit-vector and floating-point theories. A bit-vector formula for `a +% b === b +% a` over 64-bit integers is a classic easy instance for a solver; non-linear multiplication of wide integers (`a * (b + c) === a*b + a*c` at 64 bits) can be slow [P, general experience, not measured by us].

**What decides what, for our language [P].** Our semantics help a lot: integers are fixed-width with defined behaviour (trap on overflow, `+%`/`+|` defined), no exceptions, no undefined behaviour, floats are IEEE binary32/64 without FMA and without host libm (std.md), laws are pure by construction (8.T, `OXS-E0125`). Reference-counted heap and `class` identity are the hard part: laws over classes and mutation are outside any first solver fragment.

| Law class | Example | Decidable by | Notes |
|---|---|---|---|
| Finite small domain | `u8`/`bool`/enum params, any pure body | exhaustive enumeration (at most about 2^16 cases) | a real proof, no solver |
| Straight-line integer/bit-vector, no loops, no arrays | `add_commutes`, `clamp(clamp(x))===clamp(x)`, Q16 multiply properties | SMT bit-vectors | trap conditions become explicit side goals ("overflow trap" is part of the formula) |
| Bounded loops or arrays up to length k | `sorted_stays_sorted` for `i32[]` | bounded model checking (proof only up to k) | must be reported as "proved up to k", not "proved" |
| Unbounded structural recursion/loops | sorting any length | needs invariants or induction | L4 territory |
| Floats | `a + b === b + a`, exactness of `reduceSum` against reference | SMT floating-point theory (bit-precise, decidable) | can be slow; hypothesis [P]: only useful for small kernels |
| Heap, class identity, aliasing, mutation | counter classes | none in our first fragment | laws must stay pure anyway (E0125) |

### 2.4 Laws as permission to optimise

* **GHC `RULES`.** A rule rewrites one expression into another. GHC does not check that the two sides are equal: rules are what the programmer *knows* to be true, they are oriented (left to right), there is no guarantee about the order or whether they fire, and the user guide documents debugging flags to see what fired [S: [GHC user guide, rewrite rules](https://ghc.gitlab.haskell.org/ghc/doc/users_guide/exts/rewrite_rules.html), [wiki: Using rules](https://wiki.haskell.org/GHC/Using_Rule)]. Lesson: **a trusted law that is false silently miscompiles**, and optimisation results depend on firing order.
* **Futhark.** `reduce f ne xs` requires `f` associative with neutral element `ne`; if not, "the return value is unspecified" and the compiler cannot detect it [S: [Futhark: scan and reduce](https://www.futhark-lang.org/examples/scan-reduce.html), [prelude soacs](https://hackage.haskell.org/package/futhark-0.25.33/src/prelude/soacs.fut)]. Same lesson, deliberately accepted for a data-parallel language. Accelerate and Thrust make the same requirement [U].
* **Halide.** Separates *what* is computed from *schedule* (how it is ordered and parallelised); a bad schedule changes speed, never the result, except that reductions use explicit "this update is associative" machinery [U: https://doi.org/10.1145/2491956.2462176, [paper PDF](https://people.csail.mit.edu/jrk/halide-pldi13.pdf)]. Our `@place` is the same separation (D-49).
* **Equality saturation.** egg stores many equivalent programs in an e-graph and picks the cheapest [S: [egg, POPL 2021, DOI 10.1145/3434304](https://arxiv.org/abs/2004.03082v3)]; egglog merges it with Datalog [S: [PLDI 2023, arXiv 2304.04332](https://arxiv.org/abs/2304.04332)]. Rewrite rules are only as good as their soundness, and rule *inference with validation* exists (Ruler, OOPSLA 2021) [U]. The roadmap already lists egglog as a candidate for 8.3 and 8.S4c. For us: a law is a *candidate rewrite rule*, and the evidence ladder is the soundness certificate.
* **Floating point.** Float addition is not associative, so a parallel tree changes rounding. Options: (1) fix one canonical tree (our R-L0-3 `reduceSum`) so the result is deterministic across executors; (2) compensated summation (Kahan, CACM 1965) reduces error but is not order-independent [U: https://doi.org/10.1145/363707.363723]; (3) **reproducible** summation: Demmel and Nguyen's algorithms give a bit-identical result regardless of order, at some extra cost per element (ARITH 2013; the later ReproBLAS report quotes about 7n float additions with a 6-word accumulator) [S: [Demmel, Nguyen ARITH 2013 (listing)](https://researchr.org/publication/DemmelN13), [ReproBLAS tech report](https://www2.eecs.berkeley.edu/Pubs/TechRpts/2015/EECS-2015-229.html)]. Option (3) is the principled answer to "reorder floats but keep D-48/P-9 determinism"; option (1) is what we already have.

**What we take.** Never trust a law for code generation unless its evidence says so; keep the *named operator* route (already built) for floats; use laws to extend permission to *user-defined combine functions over exact types*; keep the permission explicit and visible in the report, as D-49 wants.

### 2.5 Safety and certification

* **Contracts as a language feature.** Eiffel's Design by Contract (preconditions, postconditions, class invariants) [U: https://doi.org/10.1109/2.161279]; Ada 2012 aspects (`Pre`, `Post`, `Type_Invariant`) and SPARK, which proves them with SMT-based tools [U: https://docs.adacore.com/spark2014-docs/html/ug/]; ACSL for C in Frama-C [U: https://frama-c.com/html/acsl.html]. Our `requires`/`ensures`/`invariant` are reserved words with a `contracts` field in the AST [R]; a `law` is the property *across inputs*, a contract is the property *at a call site*. They share the same expression language and the same checking levels, so the same machinery serves both.
* **Evidence.** Standards (DO-178C and its formal-methods supplement, IEC 61508) accept test or proof as verification evidence depending on the level. I did not re-read them here [U]; D-32 already forbids claims about standards before our own research (Q-SAFE-2). What we can state without a standard: each law outcome should record *what was shown* (n cases, seed, domain exhausted, solver name and version, unwinding bound), so a reviewer can judge it.
* **How good are the laws themselves?** A law that is too weak protects nothing (Bend 2 lesson recorded in D-11). **Mutation testing** measures this: inject small bugs (change `<` to `<=`, drop a branch) and count how many the tests catch; the survey is Jia and Harman, IEEE TSE 2011 [U: https://doi.org/10.1109/TSE.2010.62, [PDF copy](https://mutationtesting.uni.lu/survey.pdf)]. Google reports a deployed system that generates about one mutant per line and shows it in code review, with 75% of surfaced mutants judged useful in a study cited by a Facebook paper [S: [Practical Mutation Testing at Scale, arXiv 2102.11378](https://arxiv.org/pdf/2102.11378v1), [Facebook study](https://arxiv.org/pdf/2010.13464)]. For us, mutation score of the *law set* is the honest answer to "do the laws specify enough?" (section 8).

### 2.6 AI-assisted laws

* LLMs can turn comments into postconditions: nl2postcond reports specifications that catch 70 historical Defects4J bugs and defines metrics for correctness and discriminating power [S: [Endres et al., FSE 2024, arXiv 2310.01831](https://arxiv.org/abs/2310.01831v2)].
* LLM-written property-based tests: early work proposed metrics for validity, soundness and property coverage [S: [arXiv 2307.04346](https://arxiv.org/pdf/2307.04346)]; later papers study agentic PBT, property-guided code generation (reported 23.1% to 37.3% relative pass@1 gains over test-driven baselines), LLM extraction of properties from documentation for cyber-physical systems, and whether LLM-generated PBTs find edge cases better than example tests (hybrid is best) [S: [2506.18315](https://arxiv.org/abs/2506.18315v1), [2505.23549](https://arxiv.org/abs/2505.23549v1), [2510.25297](https://arxiv.org/abs/2510.25297v1), [2610.34487, reported by search; date not checked](https://arxiv.org/pdf/2610.34487)]. All from search summaries; I did not read the papers.
* Pattern across them: an LLM proposes; **an execution oracle and a shrunk counterexample decide**. A property the LLM proposes can be wrong (too strong or too weak); the tool must run it, and mutation score is the tie-breaker [P, my synthesis].

**How our design feeds this [P].** Stable codes (`OXS-L*`), a JSON counterexample with the shrunk inputs and replay string, and `oxi explain` text are exactly the "tool feedback" loops those papers rely on. The existing `oxi mcp` plan already lists `test_laws` (roadmap, DevKit stage). Add: a "propose laws" prompt template per function that lists the checker's type, effect summary and nearby laws, and a rule that AI-proposed laws are accepted only if they (a) pass L1 over a fixed budget, (b) are non-vacuous (section 5.1), and (c) kill at least one mutant that the existing laws did not.

---

## 3. Design constraints that come from OxiScript itself

1. **Determinism (P-9, D-48).** The runner must produce the same cases for the same seed on every target, so the PRNG algorithm is fixed in the spec (a small generator such as SplitMix64 or xoshiro is enough [P]; choose and freeze one, with test vectors).
2. **Fuel.** A law calling a looping function must not hang `oxi test`. Each case runs with a fuel budget (the same units as D-48); exhaustion is its own outcome ("inconclusive"), never "pass".
3. **Traps are results.** A trap inside a law (overflow, bounds) is a failing case, reported with the trap kind. This is a feature: laws check the absence of overflow in a domain, e.g. `a + b` under a `when`.
4. **Purity.** 8.T already rejects host capabilities, module-level state, mutation of arrays/objects [R]. The remaining hole is the interface call (section 5.4).
5. **Types.** Integers do not mix; NaN and `-0.0` exist; strings are UTF-8 (generate multi-byte code points, not only ASCII); `struct` is a value, `class` a reference with identity `===`; unions are discriminated; `T | null` is the only absence.
6. **No `oxi test` yet.** CLI schema, JUnit/JSON output and CodeLens are in the DevKit stage; the law runner should emit through the same schema as `oxi check --json` so the VS Code extension and agents need no new parser [P].

---

## 4. Proposal: levels of law checking

D-11 names three levels. I propose refining them into an **evidence ladder** (what was actually shown), because the optimisation permission in section 6 needs to distinguish "tested" from "exhausted" from "proved".

| Evidence | Name in report | How obtained | Valid for | Cost [P estimates] |
|---|---|---|---|---|
| E1 | `tested(n, seed)` | random + biased cases, shrunk counterexample | any pure law | `n` times body cost; default n=1000, budget-capped |
| E2 | `exhausted` | every input of a finite domain | domains up to 2^16 (default) | up to 65,536 cases; seconds in the interpreter [P] |
| E3 | `bounded_proved(k)` | solver after unrolling to bound k, no counterexample | loops/arrays up to k | solver time, seconds to minutes; may time out |
| E4 | `proved` | solver, no loops or unwinding assertion proved | straight-line integer/bit-vector, small fixed structures | usually under a second for 32-bit; wide multiplies may time out [P] |
| E5 | `proof_checked` | hand/AI proof or lemma checked by the solver or by a proof assistant | anything provable | human/AI effort |

D-11's level 1 = E1 (plus E2 when finite), level 2 = E3/E4, level 3 = E5. Same syntax at every level, as D-11 requires.

### 4.1 L1 (8.S4a): property testing

Specified in section 5.

### 4.2 L2: exhaustive and bounded enumeration for small types

* Compute the **cardinality** of the parameter tuple: `bool` = 2, `u8` = 256, enum with k variants = k, union = sum of variant products, `T | null` = card(T)+1, struct = product of fields; `i32`/`f64`/`string`/arrays = unbounded for this purpose.
* If the product is at most a limit (default 65,536 [P]) and the body is pure and total-or-trapping, run all of them. Result evidence E2 `exhausted`: this is a **proof**, given deterministic execution, and costs no solver.
* For unbounded types, optionally enumerate by *size tiers* (SmallCheck/LeanCheck style: all arrays up to length 3 over a pool of 8 interesting values) as an extra phase of E1. This is stronger than random for small-structure bugs, and labelled `tested`, not `exhausted`.
* Floats: enumerate `f32` over all 2^32 values is possible but probably takes tens of minutes in the interpreter [P, not measured]; not by default; a pool of special values plus random is E1.

Why it matters: many std laws are over `bool`, small enums and `u8`-sized data; `i8`/`u8` arithmetic laws in the course (`Zero`, `Apprentice` levels) become real proofs at no solver cost.

### 4.3 L3: SMT for integer and bit laws (8.5, safety profile)

* **Fragment [P]:** pure functions over fixed-width integers, `bool`, enums, unions, structs of those; no heap mutation; loops only with a bound (then E3) or a constant trip count (E4 after unrolling); array accesses become bounds conditions; calls inlined (we already monomorphise).
* **Encoding:** translate the checked OxiIR (typed SSA, ir.md) to SMT-LIB bit-vectors. Overflow-trapping arithmetic becomes "the formula holds *and* no trap condition is reachable", so a law over `a + b` fails with a counterexample at the overflowing input rather than being silently modular. `+%` is plain bit-vector addition, `+|` an if-then-else on the overflow flag.
* **Result handling:** `unsat` for the negated law = E4 (or E3 when bounded). `sat` = counterexample, **replayed in the interpreter** to confirm (guards against encoding bugs: a solver counterexample that does not fail in the real executor is an internal error `OXS-I*`, not a user error) [P]. `unknown`/timeout = stay at E1/E2 and emit `OXS-L0002` (already worded for this).
* **Solver:** Z3 (MIT) or cvc5 (BSD), as the roadmap says. Bitwuzla is a bit-vector/float specialist that may be faster; licence and API not checked here [U].
* **Floats:** SMT-LIB FloatingPoint is bit-precise (matches our no-FMA IEEE model if the encoding uses the same rounding mode) but slow; do not promise float proofs in the first version [P].

### 4.4 L4: written proofs

D-11 level 3: hints and lemmas next to the law, checked by the solver; later perhaps export to Lean 4 [P]. Recommendation: **do not design syntax now.** Count first how many safety-profile laws fall out at E3/E4 (section 8). If the solver covers most laws that people write, L4 stays a back-door for a few.

---

## 5. Proposal: the law runner (8.S4a in detail)

### 5.1 Generators derived from our types

One rule per type, all driven by a **choice sequence** (a stream of integers from the seeded PRNG that is recorded and can be replayed and shrunk, as in Hypothesis and Zest, section 2.1):

| Type | Generation (biased) | Shrinks toward |
|---|---|---|
| `bool` | uniform | `false` |
| `iN`/`uN` | with probability about 1/4 from a pool: `0, 1, -1, 2, MIN, MIN+1, MAX, MAX-1`, powers of two and neighbours; else small values (|x| below 16) with prob 1/4; else uniform | 0, then smaller magnitude |
| `f32`/`f64` | pool: `0.0, -0.0, 1.0, -1.0, NaN, +inf, -inf, MIN_POSITIVE, a subnormal, MAX, EPSILON`; else uniform bit patterns, else small decimals | 0.0, then fewer bits set; NaN/inf kept if still failing |
| `string` | length skewed small; code points from a pool (ASCII, `0`, a 2-byte, 3-byte, 4-byte code point, `\u{0}`) plus uniform; always valid UTF-8 | empty, then ASCII |
| `T[]` | length skewed small (0 to 8 mostly, rare longer, hard cap), elements from `T`, with a **duplicate chance** (repeat an earlier element) | shorter, then element-wise |
| `T \| null` | null with prob 1/4 | `null` |
| `struct` | fields in order | field-wise |
| union / enum | variant uniform | first variant |
| `class` | via a constructor whose parameters are all generatable (first public constructor, or one named by an attribute such as `@gen` [P]); optional "reuse an earlier generated object" choice to create aliases | smaller constructor arguments |
| generic `T` | not generated directly: instantiated (section 5.4) | n/a |
| function types / host types | not generatable: `OXS-L` "cannot generate parameter type" (proposed, section 5.3); host types already rejected (E0125) | n/a |

**Dependent inputs.** For laws whose precondition ties inputs together (`xs` sorted, `lo <= hi`), `when` plus rejection sampling is the baseline. Hypothesis-style health checks apply: if too many cases are rejected, the law is reported as *too constrained* instead of silently passing (see vacuity below). A law author can restructure instead (`law f(lo: i32, d: u32) { let hi = lo + d ...}`), which is the idiomatic fix. Targeted search (section 2.1) is a later addition for laws with a numeric "distance to failure".

**Vacuity is the number-one failure of PBT in practice [P, supported by our own std laws, section 1].** Required outputs of a run:
* *case counts:* generated, rejected by `when`, executed, inconclusive (fuel);
* for laws of the shape `A implies B` (body `!A || B`, or `when`), **how often A held**; if A held in fewer than a threshold (default 5%, or fewer than 20 cases) the outcome is a warning "vacuous", not a pass. QuickCheck calls this `classify`/`cover`; I did not verify its docs in this session [U];
* a **seeded duplicate bias** exists exactly so `a === b` holds sometimes: pairs are drawn from a shared small pool half the time.

### 5.2 Seeds, replay, determinism

* One PRNG, fixed algorithm and constants in the spec (P-9); same seed gives the same cases on `device`, `web`, `server`.
* Default seed: derived from the law's name and a project constant (so CI is stable and runs are repeatable), plus an optional fresh seed per run for "exploration" mode.
* CLI proposal [P]: `oxi test --seed N --cases N --time 5s`, environment `OXI_TEST_SEED` (name chosen to avoid confusion with the existing `FUZZ_SEED`, which belongs to the Rust fuzz tests [R]).
* Every counterexample prints a **replay token** = law name + hash of the law's checked source + the (shrunk) choice sequence: `oxi test --replay add_commutes@3f2a:9c1e07...`. The token deliberately encodes the choices, not the seed, so it survives changes of case counts; if the law's source hash no longer matches, `oxi test` says so (proposed `OXS-L` "stale replay") and re-runs from the seed.
* A failing token is saved into a `laws.regressions` file next to the project (like Hypothesis' example database and QuickCheck's saved seeds [U]) and always re-run first; this turns found bugs into permanent regression tests. File format must be diffable and carry no machine paths.

### 5.3 Reporting and reason codes

Existing: `OXS-L0001` counterexample found (error), `OXS-L0002` not proven, only tested (warning). Codes are append-only, so these are **proposals to add**, not edits to `codes.txt`:

| Proposed code | Class/severity | Meaning |
|---|---|---|
| `OXS-L0003` | warning | law is vacuous or too constrained (A held in too few cases; too many `when` rejections), shows counts |
| `OXS-L0004` | warning | a case ran out of fuel (inconclusive); shows the case |
| `OXS-L0005` | error | cannot generate a parameter type (function type, host type, class without a generatable constructor) |
| `OXS-L0006` | warning | generic law has no instance in the program (nothing to check) |
| `OXS-L0007` | error | law case trapped (kind, location); may instead be a field of `L0001` [P] |
| `OXS-L0008` | warning | replay token stale (law changed) |
| `OXS-L0009` | note | law proved (exhaustive or solver), with evidence |
| `OXS-L0010` | error | a permission granted by a law (section 6) has too weak evidence |

Needed spec change: class `L` accepts only `error` and `warning` today [R: `codes.rs`]; `L0009` needs `note` (or lives in class `P` with an `assertable` flag, since the placement report already uses notes). Decide once.

**Counterexample format (human)**, for a law that really fails (`+|` is saturating add, not associative):
```
OXS-L0001 law `sat_add_assoc` fails
  a = 100i8, b = 100i8, c = -100i8
  lhs: (a +| b) +| c = 27
  rhs: a +| (b +| c) = 100
  shrunk in 14 steps from 3 larger inputs; seed 9; replay: oxi test --replay sat_add_assoc@3f2a:9c1e07
```
Every counterexample satisfies `when` (grammar.md 2.6); a case that trapped prints `trap(overflow)` in place of a value.

JSON: the same fields in the shared diagnostic schema (code, law, args as typed values, trap or lhs/rhs where the body is `x === y` and the checker can split it, replay token, evidence record). Showing both sides of a failing `===` is a cheap and valuable UX improvement over a bare "false" [P].

### 5.4 Interface laws (D-15) and the two defects

Defects found by experiment [R]:

1. `law ord_antisym<T extends Cmp<T>>(a: T, b: T) { a.compare(b) === -b.compare(a) }` gives `OXS-E0125`. The purity pass treats any call to an interface-bound method as `calls_unknown`.
2. `interface Cmp<T> { compare(other: T): i32; law antisym(a: T, b: T) { true } }` gives `OXS-E0001`; the grammar `InterfaceDecl = "interface" Ident [TypeParams] ["extends" TypeList] "{" { MethodSig } "}"` has no law member.

**Proposal [P]:**
* *Step 1, no grammar change:* allow a generic law to call methods of its own bounds, and move the purity check to **instantiation time**: monomorphisation is split: the checker records instance requests (`output.rs` lists "monomorphisation instances", `inst.rs` bounds their growth) and lowering instantiates them on a worklist [R]. The per-instance purity check should therefore run over the checker's instance list, resolving the bound method to the concrete method and reading its effect summary [P]; each instance's concrete method gets its effect summary checked (an impure `compare` makes that instance fail with a law-purity error, which is exactly "8.T rejects impure interface laws"). Keep rejecting interface calls inside *non*-law functions' contribution to law purity only where the callee is truly unknown (a value of interface type; dynamic dispatch is not available anyway, grammar.md 2.4).
* *Step 2, grammar:* `law` as an interface member, with `Self`-like use of the interface's type parameter, e.g. `interface Ord<T> { compare(other: T): i32; law antisymmetric(a: T, b: T) { sign(a.compare(b)) === -sign(b.compare(a)) } }`. Equivalent to a generic law with a bound; this is sugar plus the rule "every satisfier is checked".
* *Instances.* Interfaces are satisfied structurally. "Every type satisfying it" is therefore ill-defined for the whole universe of types. Define the **instance set** as: types that appear as type arguments to a bound of that interface anywhere in the program or its imports (monomorphisation set), plus types with an explicit `implements`, plus std types. `oxi test --instances` lists them; an empty set gives `OXS-L0006`.
* *Law set for `Ord`-like (comparison returning negative/zero/positive):* antisymmetry (`sign(cmp(a,b)) === -sign(cmp(b,a))`), reflexivity (`cmp(a,a) === 0`), transitivity (needs 3 values: generate three from the same small pool, or generate two and derive a third from a pool of previously drawn values), consistency with `equals` (`cmp(a,b) === 0` iff `a.equals(b)`), and consistency with `hash` for `Eq`/`Hash`. Float instances will correctly fail on NaN unless the instance defines NaN placement; that is the behaviour you want, and `sortF64` in `std/array` is the place to look [P, I did not read `sortF64`].
* *Seeded-bug gate for 8.S4a:* a comparator with `<=` instead of `<` (violates antisymmetry on equal elements), a comparator that overflows (`a - b` on `i32`; in OxiScript this *traps*, so it surfaces as a trap counterexample, and the wrong-sign variant needs wrapping `-%`; the gate should include both), a hash that ignores a field. These three are the classic real-world bugs; Rust's own documentation of `Ord` and `Hash` is the specification of the first and third [S, section 2.2].

---

## 6. Laws as permission to optimise (D-49, axis 4)

### 6.1 The question

Today the compiler may reorder a reduction only if it knows the operator is one of the built-in associative, commutative integer operators (`+%`, `*%`, `&`, `|`, `^`, `min`, `max`) [R]. A user-written function such as vector addition on a struct, `combine(a: Stats, b: Stats)`, or a `merge` of counters is a sequential fold, even when it is associative. The D-49 idea is that a *law* lets the programmer tell the compiler "this is associative", enabling parallel reduction on `standard` (SIMD/threads) or `gpu`.

### 6.2 What the evidence must be, by form of law

| Law form | Permission it could grant | Minimum evidence to **change code generation** | If weaker |
|---|---|---|---|
| `f(f(a,b),c) === f(a,f(b,c))` (associative) plus `f(a,z) === a` (neutral) over exact types (integers, `bool`, structs/unions of them, strings of fixed capacity) | tree reduction, chunked reduction, prefix sums with `f` | **E4 proved** (solver) or **E2 exhausted**; additionally `f` is *total*: no reachable trap (see below) | report only: `P`-remark "would be allowed: law `f_assoc` is tested, not proved" |
| `f(a,b) === f(b,a)` (commutative) | unordered combination (atomics, work stealing) | E4 or E2 | report only |
| float `f` with an `abs`/`rel` tolerance law | reordering within a bound | not granted by a law in this version; use `reduceSum` (fixed tree) or `@approx(ulp: N)` (R-CLS-5) | n/a |
| any law at E1 only | nothing | n/a | report remark only |

Rationale [P, argued from the sources]:

* GHC and Futhark both trust the programmer and both document silent wrong results [S, section 2.4]. We want a stronger default than the languages we copy from.
* **Tested evidence is statistical.** A tested law with 1000 random cases can miss a failure that occurs on one input in a million, and is exactly the situation where reordering gives results that differ from the sequential reference, violating D-48/P-9's determinism promise (identical results across executors).
* A *programmer-asserted* escape hatch is consistent with D-49 ("the programmer can both assert and force"): an explicit attribute, e.g. `@place(gpu)`-style, such as `@trust(law: f_assoc)`, accepts E1 evidence, is printed in the placement report as `assumed`, and is **rejected in the `safety` profile**. [P: names are placeholders]. This mirrors how `@place` forces an executor, and keeps responsibility visible instead of silent.

### 6.3 Interactions that must be spelled out

1. **Trapping `+`.** Plain `+` traps on overflow. Mathematically it is associative, but reordering changes *whether and where* the trap occurs: `(MAX + 1) + (-1)` traps, `MAX + (1 + (-1))` does not. The executor spec already says plain trapping `+` is never vectorised [R]. A law cannot override that; only operators that never trap (`+%`, `|`, `min`, ...) qualify. In a user-defined `combine`, the permission requires proof that `combine` is **total** (no reachable trap), which the SMT encoding of section 4.3 provides as a by-product (the "no trap" side goal) for fixed-width integer bodies. Where totality is not proved, the sequential order stays, or the trap must be that of the lowest index (R-L0-2), which a tree reduction cannot cheaply guarantee.
2. **Saturating `+|`** is not associative [R]; a law claiming it is will fail at E1 or E4 with a tiny counterexample (`sat(sat(a+b)+c) != sat(a+sat(b+c))`). That is the demonstration case for the gate.
3. **Floats and determinism (D-48, P-9, R-CLS-4).** A tolerance-based reordering yields class C/A results and is forbidden in `safety` [R]. Two ways to avoid giving that up: keep `reduceSum` (one fixed tree, bit-identical on CPU executors, class C only on `wgsl`) or, as a later option, a reproducible-summation `reduceSumExact` using the Demmel/Nguyen scheme, which is order-independent at some per-element cost [S, section 2.4; estimate of benefit and cost for our workloads is a hypothesis, to be measured]. Both avoid asking the programmer to assert a law about floats.
4. **D-48 budget.** D-48 says the same program uses exactly the same units on every executor. A tree reduction executes different instructions than the sequential fold. Proposal [P]: the units of a law-permitted reduction are defined by the **reference semantics** (the sequential fold: `n-1` calls of `f` plus loop overhead, by the cost table), charged as a formula at the reduction call regardless of tree shape; each executor charges that value, and the CI differential checks it. This must be written into D-48 before any permission is implemented.
5. **Placement report (P-5, 8.S4b).** Every permission appears as a remark with: the law name, its evidence level, whether it was used (changed codegen) or only noted, and the stable `P`/`L` code. `@expect(simd)` on a reduction then fails with a code that says *why* ("law `f_assoc` is tested only"), and the fix is "prove it" or "assert it".
6. **Equality saturation (8.3/8.S4c).** If the optimiser uses an e-graph (egg/egglog), only laws at E2 or above enter as rewrite rules; E1 laws enter as *annotations* the cost model may show but not use [P].

### 6.4 Which forms to implement first [P]

Phase 1 (with 8.S4a/b): no permission; report remarks only ("this reduction has a law, evidence E1"). Phase 2 (with 8.3b/8.5): permission for associative+neutral over integer-only combine functions at E2/E4. Phase 3: commutativity for unordered executors; reproducible float reduction. Tolerance laws: deferred; they only test *closeness* (the existing `close()` predicate of R-CLS-3 as a gate) rather than grant reorderings.

---

## 7. Risks

| Risk | Why | Mitigation |
|---|---|---|
| False confidence ("tested" read as "proved") | PBT shows presence of bugs, not absence | evidence ladder in every output; only E2+ grants permissions; the human report says `tested 1000 cases, seed N` |
| Vacuous laws | `a === b` almost never holds for random `i32` (our own std laws) | duplicate/pool bias, "A held k times" counts, `OXS-L0003` |
| Weak laws | under-specification (Bend 2 lesson, D-11) | mutation score of the law set; law review as code review; sanity law "the function is not constant" [P] |
| Slow tests | pure interpreter, per-case fuel | caps per law and per run, time budget flag, tiered default (fast 100 cases on save, 1000 in CI), exhaustive only when small |
| Floating point | NaN, `-0.0`, fusion on `wgsl` | pools with special values; float law outcomes marked with executor; no float permission by law |
| Solver unsoundness or encoding bugs | the SMT encoding of our semantics is new code | replay every solver counterexample in the interpreter (a mismatch is an internal error, a new `OXS-I` code); differential tests of the encoder against the interpreter on random programs (reuse the existing fuzz corpus) [P] |
| Solver timeouts and unpredictable cost | 64-bit multiplies | fixed time limit, `unknown` stays at E1, never silently "pass" |
| Generator gaps (classes, dependent inputs) | rejection sampling can starve | `@gen`-style hooks later; health check gives up loudly |
| Impure instances breaking interface laws | `compare` with hidden state | per-instance purity check (section 5.4) |
| AI-written laws that are wrong or trivial | LLMs overclaim | accept only laws that are non-vacuous and kill a mutant (section 2.6) |
| Over-promising certification | D-32, Q-SAFE-2 | the evidence record states facts only; no standard named |

---

## 8. What to build first

1. **8.S4a-0 (small, unblocks everything):** allow bound-method calls in generic laws with per-instance purity; add `law` to the interface grammar and AST; an `oxi test --list` that parses and lists laws and instances (no execution). Tests: the two snippets of section 5.4 move from rejected to accepted; impure instance still rejected.
2. **8.S4a-1:** the runner. Choice-sequence engine, PRNG spec with test vectors, generators of 5.1, shrinking (integers toward 0, arrays shorter, unions first variant), fuel per case, vacuity counters, regression file, `L0001/L0002` plus the new codes, JSON output. Gate additions to the roadmap gate: all ten std laws run and are non-vacuous; seeded bugs (section 5.4) found; counterexamples shrink to at most N operations for fixed benchmarks; same seed gives byte-identical output on three targets.
3. **8.S4a-2:** exhaustive mode, evidence record, and the `Ord`/`Eq`/`Hash` law library in `std`. Run the whole std in CI.
4. **8.S4b:** put law outcomes and "permission possible" remarks in the placement report schema (one `Remark` family).
5. **8.5:** SMT for the integer/bit-vector fragment with interpreter replay. First targets: `std/math` integer helpers (`clz`, `rotl`, `saturating*`, `clamp*`), Q16 fixed-point, `std/collections` hash/equality laws.
6. **After data:** permission by law (Phase 2 of 6.4), reproducible float reduction, L4.

### What to measure (before and after each step)

* **Detection:** mutation score of the std law set (percentage of injected mutants killed by laws); seeded-bug detection within a case budget and wall-time budget; median shrunk-counterexample size.
* **Quality of generators:** vacuity rate over all laws; fraction of `when` rejections; distribution coverage of type pools (how often NaN, `MIN`, empty array appear).
* **Cost:** cases per second in the interpreter and native; time of `oxi test` on std and on the playground examples; solver time and success rate by law class (fraction at E4, E3, timeout).
* **Reproducibility:** identical outputs across targets for fixed seeds (a CI differential, same spirit as D-48).
* **Permissions (later):** speedup obtained by law-permitted reductions versus sequential, and zero result differences against the reference on a differential corpus (integer: identical; this is the guard against GHC-style silent wrong code).
* **AI loop (optional):** proportion of AI-proposed laws accepted by the three tests of section 2.6.

All numeric thresholds above (1000 cases, 2^16, 5%, 20 cases) are **[P] defaults to be tuned from these measurements**, not findings.

---

## 9. Changes this implies in the spec and roadmap (list only; no files edited)

**grammar.md / checker**
1. Section 2.6: add `law` as an interface member (`InterfaceDecl` grammar, AST `Member`); say what the type parameter means inside it.
2. Section 2.6 and `OXS-E0125` text: a law may call methods of its generic bounds; purity is checked per instance after monomorphisation. Update the checker (`expr.rs` `calls_unknown` rule for laws) and the E0125 fix text.
3. Define the **instance set** for "every satisfier" (structural interfaces make it undefined today).
4. Define cardinality of types for exhaustive mode, and the generatable-type rule (what is a generatable class; optional `@gen`).

**abi.md / codes.txt (append-only)**
5. Add the L codes of section 5.3; extend class `L` pairing to allow `note` (or put "proved" outcomes into class `P`). `explain.rs` currently says "oxi test, 8.S4"; keep in sync.
6. Fix the PRNG algorithm, the seed derivation and the replay-token format as part of the ABI/tool contract (determinism, P-9).

**Roadmap**
7. 8.S4a: add the interface-law prerequisite (step 1 of section 8), vacuity/health-check, fuel per case, exhaustive mode and the evidence ladder to scope and gate; the existing gate stays.
8. D-11: restate the three levels as the evidence ladder (E1..E5) so "level 2" is not a single thing; note that finite domains are proved without a solver.
9. D-15: record the two defects and the instance-set definition.
10. D-48: add the rule that a law-permitted reorder charges reference-semantics units; add the totality requirement for the reduction function.
11. D-49 (4): state the evidence required to change code generation (E2/E4), the explicit `assumed` escape hatch, and its prohibition in `safety`; keep floats out of law-granted reordering in the first version.
12. 8.S4b: report schema gets a `law_evidence` and `permission_used` field; `@expect` failure message names the law.
13. 8.5: say the SMT fragment (loop-free integer/bit-vector first), the interpreter replay of counterexamples, and make "unproven law is a compile error" mean "evidence below E4/E2 in a law listed as required".
14. DevKit (8.S2/`oxi mcp`): `oxi test` output through the shared diagnostic JSON schema; a `propose_laws` flow with the acceptance tests of 2.6; CodeLens "run law".
15. Course (8.W/levels): laws over `u8`/`bool` become exhaustively proved examples; use the counterexample format as teaching material.
16. Executor spec: add the sentence that a law never changes the rule "plain trapping `+` is never reordered"; cross-reference R-L0-2 for traps in permitted reductions.
17. std: run `std/collections` laws in CI once the runner exists; add the missing `Ord` law set; note that nothing runs them today.

---

## 10. Sources and confidence

Read or confirmed through search results in this session ([S]): Hypothesis reducer paper and guide; Hedgehog README and discussion; Zest (arXiv 1812.00078); FuzzChick; Feat and LeanCheck FAQ (via search summaries); Rust `Ord` and `Hash` docs; Futhark reduce documentation; GHC rewrite rules documentation; egg (DOI 10.1145/3434304) and egglog; Dafny sources; Verus (DOI 10.1145/3586037); Kani paper (arXiv 2607.01504, listing only); Demmel/Nguyen listing and ReproBLAS report; nl2postcond (arXiv 2310.01831); LLM PBT papers 2307.04346, 2506.18315, 2505.23549, 2510.25297 (summaries only); mutation testing at Google and Facebook. In most cases I read search summaries, not full papers; the quantitative statements quoted come from those summaries.

Not re-fetched ([U], DOI or address given from memory): QuickCheck, SmallCheck, targeted PBT, proptest, fast-check, PropEr, Hypothesis `target()`, quickcheck-classes, Discipline, CBMC, Creusot, Liquid Types, Lean 4 (believed CADE-28), Z3, Kahan summation, Halide (PDF link was returned by search), Ruler, Eiffel DbC, SPARK, ACSL, mutation testing survey DOI, QuickCheck `classify`/`cover`, Bitwuzla, standards (DO-178C, IEC 61508), `sortF64`. Check each before quoting it outside this note.

Own findings from running the checker on three snippets in a scratch directory: generic law with a bound-method call rejected with `OXS-E0125`; concrete law with a concrete method call accepted; `law` inside `interface` rejected with `OXS-E0001`.
