# Fuel unit calibration (D-48, D-54, 8.2b slice 2 and 8.Lim2): design note and first measurements

Status: design plus a first measurement harness (2026-12-11). Nothing here changes runtime behaviour, defaults or enforcement.

## 1. The owner's model, in short

* D-48: one budget unit on every target, so a program tested on `web` or `device` shows whether it fits `micro`. The unit is the compiler's cost table (`oxiscript-wasm` `cost.rs`, `COST_TABLE_VERSION` 2).
* D-54 point 3 and 5, owner 2026-12-03: calibration is a step of compilation, "the result does not leave the compiler"; a stress test on the target calibrates the engine's fuel to the agreed units; a new code generator for an architecture says plainly that recalibration is needed there (and only there).
* Owner 2026-12-11: agreement of units between engines comes from long measurements and calibration, **not** from compiling the D-48 counter into code the interpreter runs (that made the 0.0.75 interpreter about 2x slower). Since the fix, wasmi counts its own fuel again; the compiled-in counter (`instrument_fuel`) exists only for native `fuel: on`, for OxiPerf and for the parity tests.

## 2. What is calibrated

Three counters exist, and only one pair needs a conversion:

| counter | where | unit |
|---|---|---|
| D-48 meter | native `fuel: on` (w2c2), and the reference run of a metered module on wasmi | cost table units, exact by construction |
| wasmi fuel | the interpreter (`oxi run`, playground, OxiUI page scripts, server) | wasmi 2.0.3 fuel: a per-Wasm-operator table (`Config::operator_cost`; default 1 per operator, 0 for nop, drop, block, loop, unreachable, return, else, end), charged by the translator in blocks, plus its own charges for locals zeroing, bulk bytes (`CustomFuelCosts`) and translation/validation of lazily compiled functions; the OxiScript host adds explicit host call charges |
| (future) any other engine, e.g. Wasmtime epoch/fuel, a board's own tick | | its own |

Native `fuel: on` **is** the common unit: it executes the same counter code. Checked in this slice on all 38 corpus programs (see 5.3): it equals the reference count exactly. So the calibration to build is a conversion **engine fuel -> D-48 units** for each engine that does not run the counter: today wasmi, later every added engine. The conversion is `units ~= engine_fuel / f` with a factor `f` per (engine, target), optionally refined per instruction class.

Host call charges (`host_call_fuel`, `bytes_per_fuel` in `host.rs`) are explicit flat numbers charged in the engine's native fuel; they are not part of the regression and must be defined in D-48 units directly (a table, not a fit). The harness corpus has no host calls on purpose.

## 3. How it is measured

Both counts are exact and deterministic, so "long measurements" here means breadth and size range of the corpus, not repetition of a run (repeating a run gives the same integer). Wall-clock time per unit is a different measurement (8.Mem, D-48 point 3) and is not done here.

1. **Corpus.** The 26 OxiPerf workloads (AWFY set, own programs, ported libraries), plus generated single-class kernels in `bench/oxiperf/calib/`: straight-line integer, f64, array memory traffic, call-heavy recursion, data-dependent branches, bulk copy (`memory.copy` path), many-locals function, allocation with reference counting, string/code point iteration, short-circuit conditions, nested loops with early exit (Mandelbrot shape). Each program runs at three problem sizes spanning about a decade or more, where the program allows it.
2. **Two builds of the same source.** Plain (wasmi counts its own fuel) and metered (`instrument_fuel`; the `oxi_budget` delta is the reference unit count). The harness refuses a program whose two builds disagree on the result.
3. **Fit.** Per program, the slope of `fuel` against `units` over the size sweep (so a fixed per-call overhead does not bias the ratio); a program with one size contributes its single ratio and is marked. The single factor is the geometric mean of the program ratios (log space: a long-running program does not outvote a short one). A seeded bootstrap over programs gives the interval.
4. **Accuracy.** For every program the signed relative error of `f * units` against the real fuel at its largest size; median, p95, maximum, worst program, over/under direction; the same leave-one-out (each program predicted with a factor fitted on all the others), which is the honest figure for a program not in the corpus.
5. **An engine configured with the D-48 table** is measured as a second row (section 5.5), because wasmi 2.0.3 lets the host set its per-operator costs.
6. **When a single factor is not enough:** per-class factors (class = kernel type or corpus origin) are reported; a per-instruction-class model was measured in the per-instruction-class slice (section 5a): it does not help; the structure of wasmi's charging does.

Harness: `oxiperf calibrate [--programs a,b] [--out DIR]` (crate `oxiscript-perf`, `calib.rs` runner, `fit.rs` pure statistics with unit tests on synthetic engines). No network, no timing, about 80 seconds for the whole corpus on one release build (pin it with `taskset`). Native confirmation uses the existing `oxiperf run --engines oxiscript-wasmi,oxiscript-w2c2-fuel`, which reports `fuel` for both rows (needs `OXI_W2C2_SRC`).

## 4. Where the result lives

* A calibration result is a small record `{engine, engine_version, target_triple, codegen_version(arch), cost_table_version, factor, class_factors?, error_stats, level}` kept **inside the compiler / `oxi` host cache**, keyed by that tuple. It is never written to a program's output, the `.wasm`, `oxi.manifest` or a build artefact (D-54 point 3). A `quick` result never overwrites a `thorough` one (D-54 point 4).
* **What the factor depends on, and what it does not.** Both counters are deterministic sums of fixed per-instruction costs plus deterministic bulk and host charges; nothing in them depends on host speed or hardware (the harness reads no clock). So the wasmi to D-48 factor is a property of: the **wasmi version** (its translator and cost table), **`COST_TABLE_VERSION`**, the **OxiScript compiler version** (it decides the emitted Wasm; every compiler release that changes code generation can move the factor) and the **OxiScript target** (`device`/`web`/`server` emit different Wasm). It is **not** a property of the machine or the CPU architecture: running the same harness on the Eee PC or the Raspberry Pi must give identical counts, which is itself a useful test. The owner's "stress test on the target" is therefore the right tool for **microseconds per unit** (8.Mem, and the D-54 placement calibration), where hardware matters, and for native code generation (w2c2 + C compiler on that architecture), but not for the engine-fuel conversion, which can be computed once per release in CI and shipped.
* **Pinning.** Key of a calibration record: `COST_TABLE_VERSION` (exists, 2), the engine crate version, the compiler version, the target. A **per-architecture code generator version** (does not exist yet; propose `CODEGEN_VERSION_<arch>` in `oxiscript-native`) matters for records that involve a CPU: microseconds per unit and native speed, and for any engine whose own fuel accounting is generated per architecture. A record is stale when any part of its key differs.
* **Recalibration notice (D-54 point 5).** On a mismatch (for the conversion: a different wasmi, cost table or compiler; for time and native records: also the architecture's code generator version) the build prints, once: "calibration for wasmi 2.0.3 on x86_64 was measured with code generator 3 (current 4); recalibrate with `oxi calibrate`", uses the stale factor with a widened margin (error bar multiplied, to be chosen), and says nothing on architectures whose code generator did not change. Release notes get the fixed section "recalibration required for: ...". A fresh machine with no record uses a shipped default record per (engine version, architecture) marked "default, not measured here", with the widest margin.
* Cross compilation (Raspberry Pi, ESP32): the unit conversion needs no target measurement (same Wasm, same engine version); a time-per-unit figure is measured on the target (as with the D-53 profile) or taken from a shipped default; the compiler never invents one.

## 5. First measurements (provisional: one machine, wasmi 2.0.3, cost table 2, x86_64, 2026-12-11)

### 5.1 Single factor

36 corpus programs at the time of the first run, 38 with two more kernels:

* Single factor **f = 1.352 wasmi fuel per D-48 unit** (bootstrap 95% over programs [1.273, 1.438]).
* The per-program ratio ranges from **1.004** (`k_locals`) to **2.275** (`awfy_mandelbrot`); median 1.35.

### 5.2 How accurate one factor is

Predicting wasmi fuel from units with the one factor:

| | programs | median abs error | p95 | max | worst |
|---|---:|---:|---:|---:|---|
| in sample | 38 | 13.3% | 35.1% | 40.6% | `awfy_mandelbrot` (-40.6%, i.e. predicts too few) |
| leave one out | 38 | 13.7% | 36.1% | 41.4% | `awfy_mandelbrot` |
| AWFY held out (factor fitted on all the rest, 1.357) | 14 | 9.3% | n/a | 40.3% | `awfy_mandelbrot` |

So **one factor is not accurate enough for exact budgets**: typical error is about 13%, the worst corpus program is off by about 40%, and the errors go both ways (over +35%, under -41%). It is accurate enough for a "fits / does not fit by a wide margin" report, which is what D-48 point 2 needs.

### 5.3 Native `fuel: on` agrees with the reference exactly

`oxiperf calibrate --native` builds every corpus program with w2c2 (`fuel: on`) and compares the units the executable reports at the program's smallest size with the reference count of the metered module on wasmi: **all 38 programs are equal to the unit** (for example `awfy_havlak` 5893051041, `awfy_mandelbrot` 7802721). Without the w2c2 toolchain the harness prints "skipped: toolchain unavailable" and nothing else changes. So native needs no conversion; only the interpreter does.

### 5.4 Where the spread comes from (observed, not yet attributed)

| shape | ratio |
|---|---:|
| `k_locals`, `k_f64`, `k_mem`, `k_bulk`, `k_int`, `k_cond` (straight-line and simple loops) | 1.00 to 1.10 |
| `k_branch` (Collatz while with if) | 1.27 |
| AWFY (14 programs) | 1.11 to 2.28, class factor 1.34 |
| own programs (6), ported libraries (7) | 1.25 to 1.77 |
| `k_alloc` (objects, reference counting) | 1.55 |
| `k_call` (recursion) | 1.73 |
| `k_nested` (nested loops, early-exit while, f64) | 1.66 |
| `k_str` (template + code point iteration) | 2.17 |

Reading: the cost table was built to match wasmi on straight-line code (ratio about 1.0), and it does. The excess is in control flow and calls. Hypotheses at the time (verified and refined in 5a: the whole region is charged at entry, calls are a minor price effect): wasmi charges a whole block at its entry while the D-48 meter charges linear segments, so an early exit from a block (loop condition with `&&`, the Mandelbrot shape) makes wasmi charge more than the executed prefix; wasmi also charges more per call/return and per frame setup than the table's 2 and 3. A per-class counter (executed units per class) would confirm or reject this.

Fixed per-call overhead (the intercept) is small: tens to a few thousand fuel for most programs. Some programs show a large negative intercept (`awfy_storage`, `awfy_json`, about -1.5 million): their work is not linear in `n` over the sweep, so the slope over three sizes is an approximation there. Single-size programs (`awfy_richards`, `awfy_havlak`, `lib_stackblur`) carry their ratio at one point.

### 5.5 wasmi configured with the D-48 operator table does not close the gap

wasmi 2.0.3 has a public `Config::operator_cost(OperatorCost)` (a per-operator `u8` table) and `Config::fuel_cost(CustomFuelCosts)` (bytes per fuel for bulk copies, translation and validation cost; no per-operator prices). The harness runs every corpus program on a bare wasmi whose operator table is set to the D-48 table (`calib.rs`, a unit test checks the listed entries against `op_cost`). Result, same 38 programs: single factor **1.419** [1.332, 1.511], median error 14.1%, p95 38.0%, maximum about 40% (`k_f64` on the over side, -38% under), leave-one-out p95 38.8%. That is no better than the default table (13.3% / 35.1% / 40.6%), and per-program ratios move by a few percent only (`k_f64` 1.01, `k_call` 1.86, `k_str` 2.27, `awfy_mandelbrot` 2.29).

Conclusion: the spread is not made by the prices of individual operators. It comes from how wasmi charges (per block at translation time, calls, frames, locals zeroing) versus the meter's linear segments. Setting the table is a cheap and legitimate refinement of the calibration (it would make wasmi count the same thing per operator, so the residual is purely structural), but by itself it does not give exact agreement. Not adopted in this slice (it would change the runtime's counts).

## 5a. Why wasmi charges differently, and a per-class model (8.2b fuel calibration, slice 2: per-instruction-class calibration, 2026-12-12)

Harness: `oxiperf calibrate-classes [--programs a,b] [--out DIR]` (`calib_class.rs`, `profile.rs`, NNLS and leave-one-program-out in `fit.rs`). It rewrites each plain module with one counter per straight-line segment (appended mutable globals only), runs it on a bare wasmi, and from the segment counts computes (a) executed D-48 units per instruction class, (b) region entries, (c) wasmi's fuel replayed from its charging rule. 37 programs (`awfy_havlak` is skipped: 5.9e9 units at its single size is over the profile cap), 72 observations (smallest and largest size per program), about 4 minutes pinned to one core, no timing. Raw output: `calibration-classes.md`/`.json` from `--out`.

### 5a.1 The structure, from the wasmi 2.0.3 source (`wasmi-2.0.3/src/engine/`)

wasmi does **not** charge per executed operator. It places one `ConsumeFuel` instruction per *region* and gives it the static cost of every operator the translator visits in that region, executed or not:

* A region site is created at function entry (`translator/func/mod.rs:301`, `init_func_body_block`), at every `loop` header (`translator/func/visit.rs:146`; the label is pinned before the site, so each back edge pays the whole loop body again), at the then-part of every non-constant `if` (`visit.rs:200`) and at every `else` (`visit.rs:233`). `block` creates none (`visit.rs:120-129`), so a `block` and everything in it is charged to the enclosing region.
* The site starts at 1 (`translator/func/encoder.rs:396-410`, `encode_consume_fuel_op`: "every ConsumeFuel charges at least 1").
* Each visited operator adds its table cost to the innermost site, **before** and independently of reachability (`translator/func/fuel.rs:36-41` wraps every visit; `mod.rs:375-381`, `bump_fuel_for_operator`). After a `loop`/`if`/`else` ends, the enclosing site is current again (`stack/control.rs:425-433`).
* Function entry adds `ceil(declared locals / 8)` (`mod.rs:385-403`).
* Default operator cost: 0 for `nop drop block loop unreachable return else end`, 1 for everything else (`engine/costs.rs:505-538`).
* The only run-time charges are bulk copies/fills (`len/64`, `executor/handler/exec.rs:525-643`) and translation/validation (not in `run`).

So `fuel = sum over region entries of (1 + static cost of the region's operators + locals)`. The D-48 meter charges linear segments of operators actually executed. Two consequences, both verified below:

1. **"Tail" charge.** When a region is left early (a `br_if` out of the loop condition, a `return`, the `else` of a chain skipped, code after a loop in the function region), wasmi has already paid for the operators that were not executed. Mandelbrot (`while (... && ...)` with early exit) and strings pay up to 54% of their fuel for operators never run.
2. **Region entries** cost 1 each (function: 0.0-2.7% of the fuel, loop 0.0-2.0%, then/else 0.0-1.8%): small.

Per-operator prices are a third, minor effect: calls 1 (D-48: 2), `return`/`nop`/`drop` 0 (D-48: 1 for nop/drop, 1 for return), division/sqrt/min/max 1 (D-48: 2-3): median -1.9% of the fuel, never beyond -4.7%, as already seen in 5.5.

### 5a.2 The replay is almost exact

The rule above, replayed from the profile (no fitted parameter), predicts the measured wasmi fuel to the unit on 3 of 37 programs (`k_call`, `k_f64`, `k_nested`) and to within **1% on 29 of 37**; the worst gaps are `k_int` 7.9%, `k_cond` 4.8%, `k_branch` 4.4%, `lib_levenshtein` 4.1%, `k_mem` 3.8%, `awfy_mandelbrot` 0.9% (largest absolute gap 4.2M of 447M). The gap is wasmi fuel the rule does not explain; the bulk-length term accounts for part of it on programs with `memory.copy/fill`, the rest is **not understood**: `k_int` is a loop without `if` or calls and carries exactly 8 extra fuel per iteration, so a grep of the whole translator (`engine/translator`) finds no other fuel charge site than `bump_fuel_for_operator` (`func/mod.rs:375`), `bump_fuel_for_locals` (`func/mod.rs:385`, called at `mod.rs:192`) and the `ConsumeFuel` sites above, and the executor charges only bulk memory (`exec.rs:525-643`), so the residual is a divergence between my region tracking and wasmi's, not a missing price; the nearest unmodelled site is the extra `ConsumeFuel` of `translate_end_if` for an `if` with results and no else (`func/mod.rs:1326`) and the constant-condition `if` that inherits the enclosing site (`visit.rs:176-184`). Static, but it depends on the translator's decisions, so it is not modelled and reported as the residual. Also wasmi with the D-48 operator table (5.5) is replayed with the same rule (D-48 prices): gap under 2% on most programs, up to 12% on `k_int` (same unexplained gap), confirming that 5.5's "structural" explanation was right.

### 5a.3 Models, leave one program out

Features per observation: executed D-48 units by class (16 classes of the cost table plus the `locals_entry` charge), bulk length, region entries by kind, `tail` (operators wasmi charged but did not execute). Weights are non-negative, fitted by NNLS on the **relative** error (each row divided by its fuel). Error is at each program's largest profiled size; leave-one-out refits on all rows of the other 36 programs.

| model | features | median | p95 | max (worst) |
|---|---:|---:|---:|---|
| single factor (1.29 on these rows; 5.2: 1.352 with 38 programs, geometric mean) | 1 | 14.2% | 32.0% | 43.7% (`awfy_mandelbrot`) |
| per-class D-48 units only (in sample 9.3% / 22.3% / 39.1%) | 18 | 11.7% | 55.6% | 69.1% (`awfy_list`) |
| per-class + region entries + tail | 23 | 0.7% | 4.0% | 5.5% (`k_int`) |
| **total units + total region entries + tail** | 3 | **1.3%** | **3.0%** | **7.5%** (`k_int`) |

Findings:

* **Per-class on D-48 units alone does not work.** The classes are not what differs between the engines (the fitted weights are erratic: 9 of 17 are zero); 18 free weights on 37 programs overfit (in sample 9.3%, out of sample p95 56%, max 69%). A per-class counter in the meter, as slice 2 proposed, would **not** help. The slice 2 hypothesis that calls and frames carry the gap is also rejected: calls are 1 vs 2 per call, a minor price effect.
* **The structure explains everything.** Adding the number of operators wasmi charges at region entry and did not execute (`tail`) drops the leave-one-out median from 14% to 1.3%. The 3-feature fit has weights `units` 1.02, `tail` 0.97, `entries` 0.00 (the entry charge is absorbed because entries are a small share), i.e. **wasmi fuel = D-48 units + tail**, with no per-class factor at all.
* The tail is not computable from D-48 units, nor from the module alone: it is a dynamic quantity (which operators of a region an execution skipped), so it needs a run (profile) or a static estimate of early-exit probability. It is what a calibration run would measure per program, not a constant.

## 5b. Recommendation (8.2b fuel calibration, slice 2: per-instruction-class calibration)

* **Per-class: no.** It is worse than the single factor out of sample (leave-one-out p95 56%, max 69%). The per-class counter proposed in slice 1 is not worth building.
* **Single factor: typical 14%, worst about 44% (p95 32%) for an unseen program.** This is all a conversion constant can promise. Say "about 15% typical, up to about 45% either way".
* **One-sided guarantee that holds on the whole corpus and follows from the source.** wasmi fuel / D-48 units is at least 1.004 for all 37 programs (minimum `k_locals`). It must be: region entries and the tail are never negative, and the D-48 prices are never below wasmi's except where wasmi charges less (calls 1 vs 2, `return`/`nop`/`drop` 0 vs 1), a price effect of at most 4.7% of the fuel here. So a program that finishes within wasmi fuel F has used at most about 1.05 F D-48 units: **a wasmi limit is a conservative safety bound in D-48 units** (to about 5%), while the converse (units to fuel) is the 14% / 44% estimate. This is the honest "within X%" for decision 1 of section 8.
* **The 1.3% result is a diagnosis, not a calibration to ship.** wasmi fuel = D-48 units + tail (1.3% median, 3.0% p95, 7.5% max leave-one-out) explains the whole spread, but the tail is only known by running the program with per-segment counters compiled into the module, i.e. per-program calibration (6a.5) with a counter in the module the interpreter runs (6a.1, rejected 2026-12-11). It must not be read as a way to ship.
* **Agreement without per-program runs needs cost table v3 with region-entry charging.** Change the meter (not only the prices) to charge as wasmi does: at region entry (function, `loop` header, `if` then, `else`) the whole static cost of the region's operators, `1 + sum(op costs visited in the region) + locals`, instead of per linear segment, with operator prices equal to wasmi's default (calls 1, return/nop/drop 0). Then units and wasmi fuel differ only by the replay gap (under 1% on 29 of 37 programs here, at most 8%), by construction and without calibration, and native `fuel: on` counts the same as the interpreter. Costs: units over-charge early exits (24% median, up to 54% of wasmi's fuel here), every D-48 number moves up (D-55 prefers downwards), and the unit then describes wasmi's structure rather than the machine (rejected as a first choice in 6a.3). The owner decides; it changes `meter.rs` (another task's file), so it is not done here. Changing prices only (calls, return, nop, drop) is at most 5% of the fuel and not worth a version.
* Decision 5 of section 8 is refined: not "per-class first", but **either the single factor with the one-sided bound above, or table v3 with region-entry charging**; the per-class model is closed.

## 6. Schedule independence for async (Q-ASYNC-8)

The owner correction says: no async release before calibrated units agree between engines independently of the schedule. What the calibration gives and does not give:

* Within one engine, the fuel of a task is a property of the instructions it executes plus explicit host charges, so interleaving tasks does not change per-task fuel as long as (a) a task switch itself is not charged per resume in a schedule-dependent way, and (b) fuel is accounted per task, not per slice. The runtime today refills fuel in wall-clock slices (`WALL_FUEL_SLICE`) and keeps a `fuel_reserve`; the count used is `wasmi_fuel - left + reserve`, which is schedule-independent for one call. For async, each task needs its own meter read at suspension and resume, with no charge for the switch (a fixed, documented switch cost is allowed if it is the same in every engine and charged in D-48 units).
* Across engines the converted values agree **only within the error bar of section 5**, per program, and the error is a deterministic function of the program (same program, same factor, same result), not of the schedule: scheduling cannot add noise to the conversion because the conversion is applied to the whole task's engine fuel after the fact, or to the fuel limit before the task starts. Different schedules give the same per-task engine fuel, hence the same converted units.
* So the claim to make is: **schedule-independent exactly within one engine; across engines equal to within the stated calibration error**. Exactly equal units across engines (the original AS-60/AS-63 wording) needs the compiled-in counter, which the owner refused for the interpreter. The decision in section 8 (1) settles how the spec words this.

## 6a. Alternatives considered and rejected

1. **The D-48 counter compiled into the code the interpreter runs** (the 0.0.75 behaviour). Exact units on every engine, but about 2x slower interpretation; rejected by the owner 2026-12-11. It stays for native `fuel: on`, OxiPerf and parity tests.
2. **Configuring wasmi's own per-operator table to the D-48 table** (`Config::operator_cost`). Zero run-time cost and attractive, but measured in 5.5: the interpreter still disagrees by a median 14% and up to about 40% because wasmi's charging structure differs from the meter's; it does not remove the need for calibration. Kept as a possible refinement and as the way to remove the per-operator part of the residual.
3. **Reshaping the cost table to mirror wasmi** (calls, block exits). It would shrink the spread, but wasmi's real structure (block charged up front) cannot be expressed as per-operator prices, the table would then describe wasmi rather than the machine, and native `fuel: on` would count wasmi's idiosyncrasies. Left open as decision 5 below, after the per-class counter.
4. **A static per-module estimate** (sum the table over the module without running). Cheap and useful for a "fits `micro`" hint, but it needs the dynamic execution counts of every block, which only a run or a profile gives; useful as the next slice's complement, not a replacement.
5. **Per-program calibration** (measure each program on its own machine). Exact for that program, but it requires running the program twice, with the compiled-in counter, on every change; that is the cost the owner rejected, and a limit that needs a calibration run per program defeats a limit.
6. **Wasmtime fuel as the common engine.** Wasmtime's fuel has its own structure (and the interpreter on small devices is wasmi), so it would only move the problem; Wasmtime stays an OxiPerf row.

## 7. What remains approximate, and the next slice

* The single factor is off by about 13% typically and up to about 40% in the worst corpus program; AWFY is not representative of every user program, and one machine, one engine version were measured.
* The factor depends on the shape of the code (calls, early exits, allocation), so a program of a shape that is absent from the corpus can fall outside the observed range. The corpus must grow (more std modules, real OxiUI pages) and the error bar must always be printed with the result.
* Next slice: (a) done in the per-instruction-class slice as a profiler harness (section 5a), no meter change needed; what remains is the unexplained replay gap (`k_int` 8 fuel per iteration) and, if the owner chooses table v3, region-entry charging in the meter; (b) a static estimator of the same quantity from the module without running it (per basic block, where the translator's cost is known) for the "fits `micro`?" report; (c) the host-call charge table in D-48 units; (d) the cache record and `oxi calibrate` command of section 4, with the `CODEGEN_VERSION` constants; (e) on the Eee PC and the Raspberry Pi (`scripts/oxiperf-remote.sh`) rerun the harness only as a test that the counts are identical (they must be, section 4); the per-architecture work is microseconds per unit (8.Mem), which is a timing measurement.

## 8. Decisions for the owner

1. **What may an enforcing limit promise?** Because the conversion is approximate, a budget hit on wasmi can land at a different point than on native. Options: (a) accept a stated tolerance; (b) enforce in each engine's own units and report the converted value with its error bar; (c) keep exact D-48 metering where a bit-exact budget is needed. Recommendation: **(b)** for `@limits`, `oxi run --measure` and warnings (the limit is a safety bound, the report is an estimate with an error bar), with **(c)** available as an explicit opt-in (`oxi run --exact-units`, accepting the 2x slowdown) for lessons, differential tests and `micro` fit checks.
2. **Where the shipped default factor comes from** when no calibration exists on a machine. Recommendation: a table shipped per (engine version, architecture), produced on the test machines (dev PC, Eee, Raspberry Pi), marked "default, not measured here", with the widest margin.
3. **Margin policy for a stale or default factor.** Recommendation: report the interval, never a single number: use the observed leave-one-out p95 (about 36% here) as the margin until a per-class model brings it down.
4. **Async wording (Q-ASYNC-8):** accept "schedule-independent within one engine, equal across engines within the calibration error" (section 6) as the release gate, or require exact cross-engine equality (then the counter must be compiled in for async programs). Recommendation: accept the first, and say it in the report line.
5. **Per-class model or a better cost table first?** The table matches wasmi at about 1.0 on straight-line code; the gap is in calls and block exits. Bumping `COST_TABLE_VERSION` to 3 so that calls and early exits cost more would shrink the spread cheaply, but moves every existing D-48 number (D-55 accepts that, preferably downwards). Recommendation: first the per-class counter to learn the cause, then decide on table version 3.
6. **Ship or measure the factor?** Because the factor does not depend on the machine (section 4), recommendation: compute it once per release in CI (all test machines for confirmation), ship it as the default record with its error bar, and offer `oxi calibrate` only for users who want to refine it with their own programs. The owner's idea of a per-target stress test is then used for time per unit and GPU/CPU placement (D-54), not for this conversion. Needs the owner's agreement because D-54 point 3/5 reads as if every target calibrates fuel.
7. **Roadmap promises the calibration cannot keep exactly (decision rows are not edited here).** (a) D-55: `host:budget` values "identical on every engine": on wasmi a converted value is an estimate with an error bar; recommendation: reword to "exact in native/metered runs, estimated within the stated error on the interpreter". (b) 8.Lim2 gate "measured limits reproduce across interpreter and native builds (same units)": restate as "within the calibration error". (c) D-48 point 1 still says the interpreter charges the same per-block cost; superseded by the 2026-12-11 correction; recommendation: update the row.
