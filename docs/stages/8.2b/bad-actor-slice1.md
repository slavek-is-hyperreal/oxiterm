# BAD ACTOR 8.2b, slice 1 (w2c2 native path)

Reviewer: Claude Opus (BAD ACTOR). Target: branch `worktree-agent-a915dc50aa8486d3d` at 0e4f189 (slice 1: `oxiscript-native`, `oxiscript-native-host`, `scripts/w2c2/fetch.sh`, OxiPerf w2c2 rows). I wrote tests and this report only; no product code was changed. The only non-test change is the `wat` dev-dependency of `oxiscript-native` (test infrastructure: hand-made modules), which adds one line to `Cargo.lock`.

Harness: `oxiscript/oxiscript-native/tests/bad_actor_8_2b.rs`.
- Hand-made modules come from a WAT generator that fills the whole ABI table of `oxiscript_abi::exports` with stubs, so the wasmi loader accepts them. Knobs let a test drop rows, change `oxi_abi_version`, or add a start section, tables and imports.
- Each comparison runs `run_reference` (wasmi, the real runtime) against `run_native` (the w2c2 executable).
- Every test builds into its own cache directory, so a shared cache cannot decide a result.

Convention, as in earlier rounds: a test named `r_native_*` FAILS today and is a finding. A test named `probe_native_*` passes: that attack held.

Environment and commands:

```
export TMPDIR=/vectorlegis_ssd_pool/oxiterm/scratch/ba-w2c2 CARGO_BUILD_JOBS=3
export OXI_W2C2_SRC=/vectorlegis_ssd_pool/oxiterm/scratch/w2c2-src      # scripts/w2c2/fetch.sh output, at the pin
cargo test --offline -p oxiscript-native --test bad_actor_8_2b -- --test-threads=2          # about 100 s, debug
cargo test --offline -p oxiscript-native --test bad_actor_8_2b -- probe_native              # only the attacks that held
cargo test --offline -p oxiscript-native --test bad_actor_8_2b -- r_native_start            # one finding
```

Result at 0e4f189: 28 tests, **19 fail (findings), 9 pass (held)**. Without `OXI_W2C2_SRC` the toolchain tests skip loudly; `OXI_REQUIRE_W2C2=1` turns a skip into a failure. The two `sink::` tests need no toolchain.

## Findings

### N1 HIGH: a start section runs guest code before `oxi_init`, outside the memory limit

**Where:** `inspect.rs` `check_supported` never looks at the start section. w2c2's `m3_oxiInstantiate` calls the start function inside `do_instantiate`, which runs **before** `oxi_glue_clamp_memory`.

**What happens:** wasmi loads with `allow_start_fn(false)` and refuses the module (`reject OXS-E0408`). The native build accepts it. The start function runs `memory.grow 200` under `--max-pages 16`, and the export `pages()` then returns 201: the memory ceiling is bypassed. The start function also runs before any capability turn begins, and if it traps, the trap is reported as `reject OXS-E0409`.

**Fix:** refuse a start section in `check_supported` (fail-closed, as wasmi does). As defence in depth, clamp `maxPages` before instantiating: allocate the instance, set the limit, then run the data/element initialisation. That needs a w2c2 hook or a patched `Instantiate`.

**Test:** `r_native_start_function_is_refused_like_wasmi`.

### N2 HIGH (on a shared machine): the cache serves whatever executable sits in it

**Where:** `tool.rs` `build_exe`.

**What happens:**
- **No integrity check.** A cache hit is just `exe.is_file()`. There is no hash of the executable and no owner or mode check. Overwriting `<key>/oxi-native-exe` with a shell script makes the next `build_exe` return it (`cached: true`), and OxiPerf or `oxi-native run` then executes it.
- **Loose permissions.** Entry directories and executables are created with the process umask: 0775 here. A pre-existing world-writable root (0777) is used without complaint.
- **Shared default root.** The default root is `std::env::temp_dir()`, which is `/tmp` when `TMPDIR` is unset. Section 7.6 of the slice document says not to use a shared directory, but the default is one. Anyone who creates `/tmp/oxi-native-cache` first owns the directory and can swap executables at any time; predicting the key is not needed.

**Fix:**
- Create the root and the entries with mode 0700 and refuse a root that is not owned by the user or is group/other-writable (`lstat`, no symlink).
- Default to `$XDG_CACHE_HOME/oxiscript/native` instead of the temp dir.
- Write a SHA-256 of the executable next to it, inside the same atomic rename, and check it on every hit.

**Tests:** `r_native_cache_hit_is_verified`, `r_native_cache_directory_is_private`.

### N3 MEDIUM: the native build skips the loader's ABI contract

**Where:** `check_supported`. It checks `memory`, `oxi_trap_kind`, `oxi_init`, `needs` and the imports. `load.rs`/`runtime.rs` check much more. Each module below is refused by wasmi and runs natively (`ret add i32:3`, exit 0):

| Module | wasmi |
|---|---|
| wrong `oxi_abi_version` | `reject OXS-E0403` |
| `oxi_alloc` missing | `reject OXS-E0406` |
| `oxi_scratch_ptr`/`cap` missing | `reject OXS-E0406` |
| export `oxi_backdoor` (reserved name) | `reject OXS-E0407`; the native glue silently drops it from dispatch |
| a user export that is a global | `reject OXS-E0407` |
| the same import twice | `reject OXS-E0408`; natively refused only by `cc` ("redefinition of `i10_hostX3AlogX4015_write`") |

**Consequence:** the "native = wasmi" claim holds only for modules both accept, and the native path is laxer than the reference. That matters once native executables are built from modules that did not come from `oxi build`.

**Fix:** call the runtime's own plan/check (`load.rs`, the code path behind `Host::instantiate` up to the engine) from `build_exe` before generating C. At minimum, port the export-table loop, the reserved-name rule, the version check, the scratch-region check and the duplicate-import check. One shared function means the two paths cannot drift apart.

**Tests:** `r_native_refuses_what_the_wasmi_loader_refuses`, `r_native_duplicate_import_is_handled_like_wasmi`.

### N4 MEDIUM: the acceptance rule accepts a real memory crash as "the known stack overflow"

**Where:** `differential.rs::diff`. The rule is: native exit 125 and wasmi's last line contains `OXS-E0421`, then pass. The driver's SIGSEGV handler gives every fault the same exit code and the same message ("native stack overflow or a bug"). Exit 125 is also what a trap outside a guest entry gives.

**Repro:** a function recurses 600 frames, then stores to `0xfffffff0`, in the unchecked build. wasmi stops at frame 512 with `OXS-E0421`. Natively the recursion is fine and the **store** segfaults (exit 125). The copied rule accepts it.

**Also:** the transcript is printed only at the end (`oxih_t_print`), so on exit 124 or 125 every line before the crash is lost and nothing can be compared.

**Proposed stricter rule:**
1. Use a `SA_SIGINFO` handler. Record the main-thread stack bounds at startup (`pthread_getattr_np`, or `getrlimit(RLIMIT_STACK)` plus a frame address taken in `main`). Exit 125 only when `si_addr` lies in the guard region below the stack, and exit 126 for any other fault. A trap outside a guard gets its own code (127).
2. Stream transcript lines as they are produced: write each `log`, `ret` and `trap` line at once.
3. The rule then accepts only this case: native exit 125 **and** native stdout equals wasmi's transcript minus its last line **and** the wasmi line is exactly `trap OXS-E0421 stack_overflow` **and** the build had runtime checks.
4. Never apply the rule to an unchecked build.

**Test:** `r_native_acceptance_rule_does_not_accept_a_non_stack_crash`.
- The test holds a copy of the rule, so it turns green only through step 1, the driver-side fix (a distinct exit code for a fault that is not a stack overflow).
- Steps 2 to 4 alone (fixes in `differential.rs`) leave it red, and that does not mean they failed.
- Update the copy together with the rule.

**Unchecked build, for the record:**
- An access far out of bounds is a SIGSEGV (exit 125, measured above).
- An access just past the end of guest memory lands in the C heap. From reading: that is silent corruption, with no signal.

### N5 MEDIUM: moderate recursion returns a value natively and traps on wasmi

**What happens:** `depth(600)` (a typed OxiScript program) gives `trap OXS-E0421 stack_overflow` on wasmi and `ret d i32:600` natively, with exit 0. This is different output, not just a different trap class. Section 7.5 of the slice document says that counts as a finding. It is the documented "no frame counter" gap, but the slice document only mentions the SIGSEGV end of it.

**Fix:** slice 2's depth counter, at the same bound (512 frames). Until then, the differential corpus should state that any recursion between 512 frames and the C stack limit diverges.

**Test:** `r_native_moderate_recursion_gives_the_same_result`.

### N6 MEDIUM: the cache key does not cover what built the executable

**Where:** `cache_key`. It hashes:
- the wasm and `opt`/`checks`/`split`;
- `git rev-parse HEAD` of `OXI_W2C2_SRC`;
- the driver sources;
- the host library's length and mtime;
- the first line of `cc --version`.

It does **not** hash:
- the translator binary that actually runs (`OXI_W2C2` can point anywhere);
- `w2c2_base.h` (a dirty checkout at the pin has the same HEAD);
- the include path;
- the C flags list (it lives in code);
- the glue generator (`glue::mangle("fixed")` is a constant, so a change to `glue.rs` or `inspect.rs` reuses stale executables);
- the `cc` path.

**Repro:** build, then set `tc.w2c2 = /bin/false` and `tc.include = <empty dir>`. `build_exe` returns the old executable (`cached: true`).

**Fix:** hash the translator binary's bytes, `w2c2_base.h`, the full flag vectors, a `GLUE_VERSION` constant bumped on every change (or `include_str!` of `glue.rs` and `inspect.rs`), and the resolved `cc` path.

**Test:** `r_native_cache_key_covers_the_translator_and_headers`.

### N7 MEDIUM: concurrent builds in one process destroy each other; a broken entry is never repaired

**Concurrent builds:** the work directory is `<key>.tmp<pid>`, so threads of one process share it. Each thread `remove_dir_all`s the others' files mid-build. 3 of 3 concurrent builds failed ("w2c2: No such file or directory", "cc1: fatal error: oxi.c"). `differential.rs` hides this with its global `BUILD_LOCK`. Any parallel user (a future parallel OxiPerf, `cargo test` threads across test files sharing a cache) hits it.

**Broken entry:** delete `<key>/oxi-native-exe` and leave the rest of the directory. Every later `build_exe` fails with "No such file or directory": the rename onto the non-empty directory fails, the fresh build is thrown away, and the code then reads the missing executable.

**Fix:**
- Name the work directory with a unique suffix (pid plus thread id plus a counter, or `tempfile`-style random).
- After a lost rename, use the winner's executable only if it verifies (N2); otherwise replace the entry (rename the broken one aside, then retry).

**Tests:** `r_native_concurrent_builds_in_one_process`, `r_native_cache_recovers_from_a_broken_entry`.

### N8 MEDIUM: both transcripts stop at 100 000 log lines; the drain is quadratic

**Where:** `oxih_end_turn` (native) and `run_reference`'s `drain` (wasmi) both take `sink.lines().iter().skip(consumed)` and set `consumed = lines.len()`. The `LogSink` keeps only the newest 100 000 lines. Once it is full, its length stays at 100 000, so every later line is skipped.

**What happens:** the transcript silently stops growing at 100 000 log lines (measured: 100 000 of 101 248). This happens on **both** sides, so a long differential run compares nothing after that point, and the test still passes. The test measures the native side; the reference side is identical code (`run.rs` `drain`), from reading.

**Second problem:** each guest entry clones the whole sink. An entry that logs nothing costs 1.1 ms after 12 800 earlier lines and 4.7 ms after 51 200 (debug build). The test asserts scaling (at most 2x), not an absolute time, so a release build cannot make it pass by accident. The cost is quadratic over a run. In `bench` mode it lies inside the timed call (`bench_call` calls `run_guarded`, which calls `oxih_end_turn`), so the timings of a log-heavy workload drift upward during the run.

**Fix:** drain by a monotonic sequence number: the sink counts every line pushed, and the reader asks for the lines after sequence N and is told how many were lost. In bench mode, collect nothing. Keep the transcript bounded and report lost lines explicitly (`log-lost N`).

**Tests:** `sink::r_native_transcript_keeps_log_lines_past_the_sink_capacity`, `sink::r_native_end_turn_cost_does_not_grow_with_the_log`.

### N9 MEDIUM: `max_table_elements` is not enforced (documented)

**What happens:** a table of 2 000 000 elements gives `reject OXS-E0409` on wasmi. Natively it is `calloc`ed and runs: `call_indirect` returns `trap … uninitialized_element`. Also, from reading `w2c2_base.h` (not run): `wasmTableAllocate` does not check the `calloc` result. A table too large to allocate would get `data == NULL` with a huge `size`, so the checked bounds test would pass and the call would dereference NULL (SIGSEGV, exit 125).

**Fix:** refuse tables above `Limits::max_table_elements` in `check_supported`. The check is static: there is no `table.grow` in the device base.

**Test:** `r_native_table_limit_is_enforced`.

### N10 MEDIUM: `fetch.sh` accepts a changed licence and a modified checkout

**What happens:**
- **Licence:** the licence gate is three `grep`s. The reviewed MIT text with an appended "may only be distributed under the GNU GPL v3" clause passes.
- **Modified checkout:** `git checkout PIN` keeps local modifications. A checkout at the pin with an edited `w2c2_base.h` is built and announced as "w2c2 bc3fd9a… built". The cache key (N6) has the same blind spot.

Both tests run the real script on a copy of the checkout whose `origin` points nowhere, so no network is used. Smaller points:
- `git fetch … || true` hides fetch errors.
- An existing `DEST/.git` with another `origin` is used as is.
- Hooks in `DEST/.git/hooks` run on checkout.

**Fix:**
- Pin the SHA-256 of `LICENSE`.
- Require `git status --porcelain --ignored=no` to be empty and `git rev-parse HEAD` to equal `PIN` after checkout.
- Run git with `-c core.hooksPath=/dev/null`.
- Check that `origin` is the pinned URL.
- Optionally pin a tree hash: `git rev-parse PIN^{tree}`.

**Tests:** `r_native_fetch_sh_licence_gate_is_exact`, `r_native_fetch_sh_refuses_a_modified_checkout`.

### N11 LOW: computed NaN bits differ (hand-made wasm only)

**What happens:** `i64.reinterpret_f64 (f64.div 0 0)` gives 0x7ff8000000000000 on wasmi (`deterministic`) and 0xfff8000000000000 on x86. `sqrt(-1)` and f32 behave the same way. The `nan` folding of the transcript hides this in float `ret` lines; an integer result shows it. This is specific to x86: the ARM default NaN is positive, so the test is expected to pass on the Raspberry Pi target without any fix.

**What held:** typed OxiScript programs cannot see it. `bitsOf`, `copysign` and `hash` of `0.0 / 0.0` are identical on both sides (`probe_native_nan_sign_is_invisible_to_typed_programs`), because `std/math` canonicalises.

**Fix:** decide in 8.2b proper. Either canonicalise NaN after float operations in the generated C (cost: one compare per op), or have the compiler guarantee that every bit-observing operation canonicalises (true today for `std/math`) and refuse raw `reinterpret` of uncanonicalised values in modules that `oxi build` did not produce.

**Test:** `r_native_nan_bits_reinterpret_matches_wasmi`.

### N12 LOW: the driver's command line accepts garbage

**`parse_arg`:**
- `i32:` and `i64:` (empty) are accepted as 0.
- `i32:4294967296` becomes 0; `i32:2147483648` becomes -2147483648.
- `i32: 7` (leading blank) is accepted.
- `i64:99999999999999999999` saturates to `i64::MAX`.
- `f32:0x1ffffffff` is truncated to 0xffffffff; `f32:0x` is accepted as 0.

**`--max-pages`:**
- `-1` becomes 4294967295, so **no clamp**: `grow 300` succeeds.
- `abc` becomes 0.
- `4294967297` wraps to 1.
- A trailing `--max-pages` with no value is ignored.

**`--timeout-ms`:** `-5` and `soon` silently disable the timer.

`run_native` always passes well-formed values, so the differential test is not affected. A person running the executable by hand is.

**Fix:** a strict parser: `errno`, full consumption, range check per type, at most 8 hex digits for f32 and 16 for f64, `--max-pages` from 1 to 65536, `--timeout-ms` at least 0. Exit 2 on anything else.

**Tests:** `r_native_cli_rejects_malformed_and_out_of_range_arguments`, `r_native_cli_validates_limits`.

### N13 LOW: `bench` reports a reject as "missing host interface"

**What happens:** in `bench` mode, a module whose initial memory is above `--max-pages` exits 3, the code documented as "the module needs a host interface this driver does not provide". The `reject OXS-E0409` line is recorded but never printed. OxiPerf shows "exited with 3" and nothing else.

**Fix:** print the transcript and use a dedicated exit code.

**Test:** `r_native_bench_reports_a_reject_as_a_reject`.

### Notes (no test; for the record)

- **OxiPerf provenance.** `machine.rs` still writes `"w2c2": {"status": "TODO: not installed on this machine"}` even when w2c2 rows exist. The report should record the w2c2 commit, the `cc` version and the flags.
- **Predictable handles.** The native host always seeds handles with 0x5EED5EED and has no `with_entropy` equivalent, so a module can know its handle values in advance. Today a handle only reaches capabilities the module was granted anyway, but wasmi offers unpredictable handles and native does not.
- **One host state for all bench instances.** `bench` mode shares one `HostState` (state store, log sink, handle table, transcript) across all "fresh instances", and the transcript grows without bound. The OxiPerf workloads have no `needs`, so this is harmless today.
- **Any instantiation trap is printed as `reject OXS-E0409`.** That matches wasmi only for the data-segment case tested here.
- **`oxi-native run --diff` ignores the native exit code.** It compares only the stdout transcripts, and without `--diff` a death by signal becomes exit 1.
- **The unchecked build** is never compared with wasmi (correctly), but N4's rule would apply to it if it were.

## What held (passing probes, and code read)

| Attack | Result | Test |
|---|---|---|
| Stub ABI module, wasmi against native | identical | `probe_native_harness_stub_module_runs_identically` |
| 63 integer and float edge cases op by op: `rem_s`/`div_s` of MIN by -1, shifts and rotations by ≥ width or negative, `clz`/`ctz`/`popcnt`, sign extension, truncation boundaries (±2^31, 2^32, -0.9 → u32, NaN), `min`/`max` with ±0 and NaN, `nearest` 0.5/2.5/-0.5/2^52+1, `ceil(-0.5)`, `neg`/`abs` of signalling NaN bit patterns, demote/promote at the f32 edges and subnormals, u64 → f64/f32 rounding, mul+add without fusion (`-ffp-contract=off` holds) | identical, 11 traps | `probe_native_integer_and_float_edge_cases_match_wasmi` |
| 34 memory and table cases: loads and stores at size-4 versus size-3, `offset=0xFFFFFFFF` (the u32 carry is kept: `WasmMemoryAddress` is U64 with checks), `memory.fill`/`copy`/`init` with length 0 at `size` versus `size+1`, overlapping copy, `memory.init` after `data.drop`, `call_indirect` to null, past the table, with the wrong type, loads after `memory.grow` | identical, 21 traps | `probe_native_memory_and_table_traps_match_wasmi` |
| `memory.grow` exactly to the ceiling, then +1; a declared maximum below the ceiling; initial memory above the ceiling refused before `calloc` | identical | `probe_native_memory_grow_stops_at_the_limit` |
| Data segment past the initial memory | same `reject OXS-E0409` line | `probe_native_data_segment_out_of_bounds_is_rejected_alike` |
| Hostile `host:log.write` arguments from raw wasm: reserved low memory, region at and past the end, wrap-around pointer, length -1, payload above the cap, invalid UTF-8, non-canonical u8 (256, -1), zero, flipped and generation-shifted handles | identical, 12 traps; the host trap path (Rust returns 1, then C `longjmp`s) never crosses a Rust frame | `probe_native_hostile_host_call_arguments_match_wasmi` |
| Hostile export names (quote, newline, non-ASCII, 97 bytes), hostile import module, unknown import, import outside `needs`, import from `env`, signature different from the IDL, non-function import | all refused before any C is written, never by `cc` | `probe_native_hostile_names_and_imports_are_refused_before_c` |
| `OxiArg args[8]`: 8 arguments work; 9 or 200 give exit 2 before the write; a 9-parameter export is not dispatched | held | `probe_native_cli_argument_array_is_bounded` |
| A typed program observing NaN (`bitsOf`, `copysign`, `hash`) | identical | `probe_native_nan_sign_is_invisible_to_typed_programs` |
| Code read: signal handlers call only `write` and `_exit` on a 64 KiB alternate stack; `trap()`'s `fputs` runs only outside a guard, never in a signal handler; a guard is set exactly around every guest entry (instantiate, init, call, three deinit steps); the timer is one-shot per process; `g_handles[64]` against `MAX_NEEDS` = 32 is checked in `check_supported`; every `extern "C"` of the host library is in `catch_unwind`, and a panic becomes a host trap | held | (reading) |

## Verdict

**Merge after fixes.** These must be fixed before the native path builds anything that `oxi build` did not produce, or runs on a machine with other users:
- N1: refuse a start section.
- N2: private, verified cache.
- N3: share the loader checks.
- N7: unique work directory.

N4 (a stricter acceptance rule) and N8 (lossless drain) should land before the differential test is used as gate evidence for D-7.

The rest can wait for slice 2:
- N5 and N9 come with the budget and depth work.
- N10 belongs with the CI fetch.
- N6 and N11 to N13 are small.
