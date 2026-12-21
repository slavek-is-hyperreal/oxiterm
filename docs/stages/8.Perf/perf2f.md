# Stage 8.Perf.2f - fuel cost of std sort and regex compilation

Date: 2026-12-20. Status: in review (gate: section 7). Two roadmap goals, both in fuel (deterministic, D-48): (1) sorting 30,000 `i32` with `std/array` within the default 10M budget (BS07), (2) compiling a regex pattern at least 4x cheaper per byte (RE-13). **Result: (2) is met for literal text (5.6x) and not for patterns made of classes, groups and quantifiers (1.9x to 2.4x; 1.2x for an e-mail pattern); (1) is not reached and nothing was changed there.** Both limits come from the same two prices of the generated code, measured below, that belong to later 8.Perf slices.

Units: fuel as `Runtime::last_fuel_used` in the lower test harness reports it (`perf2f_fuel.rs`), which is what the budget enforces (section 0). Wall time was not measured: fuel is the goal of this slice and the change only removes work.

## 0. The two fuel numbers (`oxi run --verbose` and the harness)

`oxi run --verbose` prints about **twice** the fuel that is actually charged. Evidence: generating 30,000 `i32` prints 4,423,046 but completes with `--fuel 2300000` (the harness counts 2,207,070); generate + `sortI32` stops at `--fuel 17960000` and completes at `--fuel 18100000`, where `--verbose` prints 35,966,908, and the harness gives 2.21M + 15.75M = 17.95M for the same program. So the budget is enforced in the harness's units and the printed figure is inflated about 2x (probably a double count in the report path; cause not verified, out of scope here). All numbers in this document are harness units, i.e. the units the 10M budget applies to.

In those units BS07 (generate + sort 30,000 `i32` in 10M) is **about 1.8x over** (18.0M). Regex: patterns of 4,000 bytes of literal text, 4,800 bytes of `a+b?c*`, 7,800 bytes of `[a-z]+\d{2}x` and 400 groups of `(?:foo|bar)baz` all compile within the default budget with `oxi run` (before: about 2,300 bytes of anything), the limit now being `MAX_NFA_STATES` (4096), not fuel.

## 1. Where the fuel goes (measured, micro programs in a 100,000-iteration loop)

| operation | fuel |
|---|---:|
| empty `while` iteration | ~12 |
| checked `a[i]` read or write | ~35-45 (about 16 Wasm instructions: bounds compare and trap, data pointer, scale, load) |
| `push` | ~40 (+ ~600 for the first push of an empty array: the data block is allocated then) |
| method call on a class | ~30 |
| `[]` (an empty array, allocated and freed) | ~1,230 |
| `[a, b, c, d]` | ~1,520 |
| a function that returns `Ok(i)` (a `Result` object) | ~880 |
| a function that returns a struct with a managed field | ~800 |
| a `Result` returned through a `?` in another function | ~1,550 |

A heap object costs 600-1,200 fuel to make and free. The old regex parser and compiler allocated a `Result` for almost every pattern byte (`parseAtom`, `parseQuantifiers`, ...) and a `Frag` struct for every NFA state, which is where 5K fuel per byte went. Method call overhead is small; allocation is large.

## 2. Regex compilation: what changed (`oxiscript/std/regex.oxs`)

Only parsing and building the program. The Pike VM, the matcher and the public API are untouched.

1. **Parser methods return `i32`**, not `Result<i32, RegexError>`: a node id (or a code point, a flag value) and the marker `ERR` on failure, with the first error stored in `Parser.failure` (`fail()`); `parse()` turns it into a `Result` once. Message and offset are the same strings and numbers as before.
2. **Literal runs**: in `parseConcat` a run of plain ASCII literals (a table `LITERAL_CLASS` says which bytes are plain, which are quantifiers and which are other syntax; a byte that carries a quantifier is left to the old path) becomes one `AST_RUN` node (offset, byte count, case-insensitive flag); a lone literal stays an `AST_CHAR`. The compiler emits one `OP_CHAR`/`OP_CHAR_CI` state per byte of a run exactly as the per-byte path would. `astNfaSize` of a run is its byte count.
3. **No metadata array per repetition**: `AST_REPEAT` / the new `AST_REPEAT_LAZY` keep child, minimum and maximum in the node's three fields instead of a four-element array in `lists`.
4. **No fragment object**: the compile methods return the start state and leave the exits in the fields `fx` / `fxs` of `Compiler` (`one()`, `bad()`, `patch(single, exits, target)`); `Frag`, `makeSingleFrag` and `mergeExits` are gone. The program built is identical.
5. **Bit sets** instead of `bool` arrays of one element per state in `computeStartAnchored` and `computePrefixByte` (32 states per `i32`).

Tried and dropped, because the measurement went the wrong way: pushing the states of a run directly instead of through `emit` (+30 % on the compile of a run), a longer inline comparison chain for the run scan instead of the table (+17 %), skipping the `parseQuantifiers` call when no quantifier follows (no change).

### Equivalence

`tests/perf2f_regex_diff.rs` compiles each pattern with the version before the change (a copy, `tests/fixtures/perf2f/regex_before_2f.oxs`) and with the new `std/regex`, in one program, and compares a text dump of the compiled program: `ops`, `args`, `out1`, `out2`, `startId`, `startAnchored`, `prefixByte`, `hasAsserts`, every character class (negated, ranges) and the capture names, or the error message and byte offset. Corpus: about 35 hand-written patterns (empty, quantifier on the last byte of a run, non-ASCII bytes, `}` and `]` as literals, unbalanced and nested errors, 300-byte runs) plus generated patterns (literal runs, escapes, classes, groups, named groups, inline flags, all quantifier forms, alternation) and a second mutated copy of half of them (deleted or inserted syntax bytes), under five flag sets for every fourth pattern; the test asserts that between 5 % and 90 % of the corpus are errors. The default run has 3,000 generated cases; a run with `OXI_P2F_CASES=20000` was identical too. The Pike VM reads only that program, so matching results are unchanged; the existing differential against the Rust `regex` crate (`std_regex`, `bad_actor_std_regex`) passes.

### Fuel before and after (`perf2f_fuel.rs`, `regex_compile_fuel_before_and_after`)

Per pattern byte, from the difference of 150 and 50 repetitions of one chunk:

| pattern | before | after | factor |
|---|---:|---:|---:|
| literal text (`abcdefghij` x n) | 2,630 | 472 | 5.6 |
| class + counted repeat (`[a-z]+\d{2}x`) | 1,665 | 896 | 1.9 |
| group + alternation (`(?:foo\|bar)baz`) | 2,670 | 1,136 | 2.4 |
| quantified literals (`a+b?c*`) | 3,297 | 1,716 | 1.9 |

Whole patterns: 46-byte e-mail pattern `[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}` 105,748 -> 85,837 (1.2x); 68-byte alternation of 13 words 273,722 -> 125,806 (2.2x). Fixed cost of the smallest pattern about 65K.

**Why the 4x holds only for literal text.** A character class makes three objects (two range arrays, the struct) and a `push` into each empty array allocates its data block again: about 6K fixed plus 1K per range, however short the pattern. A repetition or group node costs a function call chain of about 1K in parsing and 1K in building. These are allocation and call costs of the generated code, not of the algorithm; making them 4x cheaper in std would need a different data layout for the AST (flat arrays shared by all classes) that also changes the representation the Pike VM reads, which this slice did not touch. The allocation fast path (next slices of 8.Perf) lowers all of them at once.

Match cost: the Pike VM code is byte for byte the same and the compiled programs are equal. Measured (`regex_compile_fuel_before_and_after`): a longer search (40 repetitions of the text) costs the same fuel before and after (6,185,758 vs 6,185,888); the first search of a `Regex` is a few percent dearer after (238,582 vs 228,485, +4.4 %) because the heap is laid out differently after the cheaper compile. The test compares the incremental search cost and the results.

## 3. Sorting 30,000 `i32` (`array_sort_fuel_30k`)

Generating the input costs 2.2M; the sorts (sort only):

| function | fuel | per element |
|---|---:|---:|
| `sortI32` | 15,745,154 | 525 |
| `sortBy` with an `i32` comparator closure | 63,207,410 | 2,107 |
| `sortF64` | 81,293,683 | 2,710 |

BS07 asked for 10M (about 330 per element) with the input generation included. The existing `sortI32` is a stable LSD radix sort, three passes of 11 bits at this size, each pass a counting loop plus a scatter loop. The Wasm of the scatter loop is about 95 instructions per element: five bounds-checked array accesses of about 16 instructions each, plus the run-time shift-count check, because the digit shift is a parameter. The counting loop is about 70 per element. Three passes of both are the 525.

Tried: one fused scan that builds all three digit histograms (one read of `src` and three counter updates instead of three scans): 2 % **more** fuel than the three separate counting loops (the same five or six checked accesses per element, plus the index arithmetic), so it was dropped. A loop over `src.length` instead of `n` (to let the bounds-fact pass drop the check on `src[i]`, which it does for an index compared with the array's own length) cost 3 % more: the length load every iteration is not paid for, because only the `src` access of the loop can be freed, not the counter and destination accesses. Other radix widths do not help at 30,000 elements (16-bit digits: the bucket tables alone cost more than the three passes). So the 10M goal needs fewer instructions per checked access, not another algorithm: bounds-check elimination of the counter and destination arrays and a constant shift count (the `bounds-check elimination` slice of the survey order, and the allocation fast path for the arrays), or a sort in the runtime.

The two other sorts were measured only. A radix sort on a 64-bit order-preserving key for `sortF64` (6 passes of 11 bits) would probably be 2x to 3x cheaper but was not done or measured: it must reproduce the documented `NaN` and `-0.0` order bit for bit and would still not fit 10M.

`perf2f_fuel.rs` pins the numbers as regression guards (`sortI32` <= 33M, `sortBy` <= 135M, `sortF64` <= 170M, a margin for the unit gap of section 0) and keeps the goal as an ignored test (`array_sort_i32_30k_within_default_budget`).

## 4. Tests added

* `oxiscript-lower/tests/perf2f_regex_diff.rs` (equivalence, section 2).
* `oxiscript-lower/tests/perf2f_fuel.rs`: `regex_compile_fuel_per_pattern_byte` (literal <= 1,000 per byte, 4,000 bytes under 10M, three mixed chunk kinds <= 3,000 per byte), `regex_compile_fuel_realistic_patterns` (e-mail <= 135K, alternation <= 250K), `regex_compile_fuel_before_and_after` (literal text must stay >= 4x cheaper than the fixture), `array_sort_fuel_30k`, and the ignored BS07 goal.
* Fixtures `tests/fixtures/perf2f/regex_before_2f.oxs` (the std module before the change) and `dump_nfa.oxs` (test-only dump appended to both versions).

No calibration table, fuel meter or pinned compiler number changed.

## 5. Risky spots for the BAD ACTOR round

* `parseConcat` literal-run scan: the set of plain bytes is `LITERAL_CLASS` (index = byte, '1' plain, '2' quantifier, '0' other syntax); a mistake there changes what is a literal. The differential corpus covers `}` `]` `-` and bytes above 0x7f, but a one-character change of the table is exactly what a reviewer should read. Row 4.17 of the known attacks (length sums, over-reads): the run scan reads `byteAt` only below `len`, the run emit reads `byteAt(pat, a + j)` with `a + j` inside the run.
* `ERR` is `i32::MIN`; no node id, code point or flag value equals it. `parseRepDecimal` still returns -1 for "no number" and `ERR` for an error.
* `fx`/`fxs` are overwritten by every `compileNode` call: each caller copies them to locals before the next call (`compile`, capture, concat, alternation, repeat forms). The differential test is the check; a reviewer should read `compileRepeat`'s bounded branch.
* The old module in `fixtures/perf2f` is 3,100 lines of dead code kept for the tests; it can be deleted when the fixture has served its release.

## 6. Open questions for the owner / lead

1. The BS07 goal (10M for 30,000 `i32`) needs a compiler change (checked-access cost) or a runtime sort; this slice found no std-only way. Which one, and in which slice?
2. Finding for the lead: `oxi run --verbose` prints about 2x the fuel that is charged (section 0). Probably a reporting bug (double count); not investigated, out of scope for this slice.
3. Classes: an AST with flat shared range arrays (no per-class objects) would cut a class from about 6K to about 1K, but changes what the Pike VM reads.
4. The remote build host (`rb.sh`) had 17 GB free (it wants 30 GB), so the gate was run locally (section 7).

## 7. Gate

Run on the local machine through `kq` (the remote host had too little disk), release and debug, `oxiscript-lower`:

* `cargo test --release -p oxiscript-lower --test perf2f_fuel --test perf2f_regex_diff --test std_regex --test bad_actor_std_regex`: 4 + 1 (1 ignored: the BS07 goal) + 11 + 6 passed.
* the same with `OXI_OWNERSHIP=1 OXI_SLOTCHECK=1`: all passed.
* debug (`perf2f_regex_diff`, `std_regex`, `bad_actor_std_regex`): 1 + 11 + 6 passed.
* `cargo test --release -p oxiscript-check --test std_lib`: 6 passed.
* `cargo clippy -p oxiscript-lower --all-targets --no-deps -- -D warnings` (1.100.1): clean. `node scripts/check-docs.mjs`: ok.
* Not run: the whole-package suites of the other crates (the change is one std module plus tests), `oxiscript-native` `fuel_d48` (uses `std/regex`; fuel parity only, not pinned numbers), `rb.sh`.
