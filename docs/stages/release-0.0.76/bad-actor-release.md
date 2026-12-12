# BAD ACTOR round for the release (OxiScript 0.0.76)

Date: 2026-12-11/12. Reviewer: Claude (Opus), branch `ba-release-076` = `origin/test` at `067c163` (release 0.0.75 plus one fix: the interpreter counts fuel with wasmi's own metering again; `instrument_fuel` defaults to `false` in `oxiscript_lower::Options` and `oxiscript_wasm::CompileOptions`; the compiled-in D-48 meter is used only for native `fuel: on`, OxiPerf `oxiscript-w2c2-fuel` and the parity tests that ask for it).
Short round (regression-fix release). Scope: the fix against every path that must stay metered, modules that still carry meter exports, the remaining interpreter gap against 0.0.70, docs against behaviour, the version-bump checklist. The candidate's CI, gate and both fuzzers were green before this round.

## Verdict

**Release-ready after this branch.** The interpreter paths all count fuel with wasmi again, nothing stays unmetered, and runaway loops still stop with `OXS-E0420`. One functional regression of the fix was found and fixed (REL76-02: `oxi-native --fuel-mode on` refused every `oxi build` artifact). One older embedder-only residual (BA-2b2-02 on wasmi) is still open; it is in the private notes.

## Findings

| Id | Severity | Area | What | Fix / status | Test |
|---|---|---|---|---|---|
| REL76-01 | none (held) | metering after the default flip | Every compile path the interpreter hosts use (`compile_source`, `compile_program`, the `oxi test` law program via `laws.rs`, the playground `run::compile`, OxiUI page scripts `compile_cached` with `Options::default()`, `oxi build`) produces a module without `oxi_budget`/`oxi_depth`/`oxi_unlimited`. wasmi fuel is on (`consume_fuel(!unmetered)`), and the depth limit is wasmi's 512 frames. A runaway loop stops with `OXS-E0420` in `oxi run`, `oxi test` and the playground, within the budget. A `@limits(fuel: N)` request is the wasmi budget (trap at 299,000..300,000), a request above the maximum is still `OXS-E0432` before `main`, host calls still pay for their bytes (`bytes_per_fuel`). An explicitly metered module (an old 0.0.75 artifact) is bounded on wasmi: deterministic per-call count, budget reset per call, `OXS-E0420` within the budget. Caches: the page-script cache is in memory, per process (no stale metered module after an upgrade). The native cache key is computed over the prepared bytes plus `fuel`, so metered and unmetered builds never share an entry. Housekeeping on unmetered modules uses wasmi fuel for its step backstop, as in 0.0.70. | no change | `rel76_01`..`rel76_05` |
| REL76-02 | P1 (functional regression of the fix) | `oxi-native --fuel-mode on` / `emit-c` with a `.wasm` input | `oxi build` emits no meter since the fix, but `oxi-native` only turned instrumentation on for `.oxs` input. `oxi-native run/build/emit-c p.wasm --fuel-mode on` (the 0.0.75 hosting workflow, and the board flow via `emit-c`) refused every normal artifact: `` refused for a native build with fuel=on (D-48 fuel counters): `oxi_budget`/`oxi_depth`/`oxi_unlimited` are not the meter's trailing global exports ``. This failed closed, so no security impact, but the documented hosting mode was unusable on built artifacts. | Fixed. `oxi-native`'s loader runs `meter::instrument` on a `.wasm` that exports none of the three counters (the meter guarantees its bound for any valid module), and `prepare()` then verifies it as before. A module with partial or forged counters is not instrumented again and is still refused. `BuildOptions::hosting()` in the library still refuses uninstrumented bytes: embedders pass metered bytes or call `meter::instrument` themselves. | `rel76_06` (with w2c2: metered run of an `oxi build` artifact, `--diff` with wasmi, `OXS-E0420` on a runaway `--call`, partial counters refused); the refusal was reproduced on the candidate's `oxi-native` |
| REL76-03 | P2 (docs vs behaviour) | `abi.md` 3.7, CHANGELOG, `oxiscript-native` crate docs | The fix's docs said that unit alignment between wasmi and native `fuel: on` "uses per-target calibration factors pinned to the generator version", as if that existed already. Nothing in the code calibrates. Until it does, wasmi units (`oxi run`, `oxi test`, playground, page scripts) and cost-table units (native `fuel: on`) differ. Example: `work(1000)` at opt 0 costs 49,066 wasmi units and 48,023 cost-table units. Consequences: a `@limits` fuel number tuned with `oxi run` is a different amount of work in a native `fuel: on` build, and `oxi-native --diff` compares against wasmi running the *metered* module, not against what `oxi run` reports. The crate doc of `oxiscript-native` still promised "exact 1:1 fuel parity with wasmi". The D-61 paragraph also said "after ... fuel instrumentation". | Docs fixed: `abi.md` 3.7 (calibration "is to come", not implemented, consequences listed; `.wasm` instrumentation by `oxi-native`; D-61 wording), `oxiscript-native/src/lib.rs`, CHANGELOG (BAD ACTOR bullet and known limitations). The D-48 roadmap row (point 1, "the interpreter path charges the same per-block cost") is the owner's and was not edited. It now contradicts the owner's 2026-12-11 decision and needs his wording. | docs only |
| REL76-04 | P3 (unchanged, embedder-only) | wasmi and a module's own `oxi_budget` | The BA-2b2-02 residual (the runtime believes a module-exported `oxi_budget`, with a 32x wasmi backstop) is unchanged by the fix. After the fix, no product path needs the runtime to honour it any more. Details and a cheap closing design are in the private notes. | open, private notes | none |
| REL76-05 | P3 (release mechanics) | sites | The playground package is built at deploy time (`OXI_PLAY_PKG`). The deployed 0.0.75 playground compiled with the meter, so it was 2x slower and showed cost-table units. The committed `oxiterm-server/assets/pkg` bundles date from 2026-12-05, before the meter existed, so they are unaffected. | The 0.0.76 deploy must rebuild the playground package (already in the full-release rule). | none |

## The remaining interpreter gap against 0.0.70 (item 3)

Measured locally, `taskset -c 2,3`, release `oxiperf` of each tree (0.0.70 tag, candidate). Engines: `oxiscript-wasmi` and `oxiscript-wasmi-nofuel`. Workloads: Havlak, Richards, List. 3 iterations after 1 warm-up. Two interleaved rounds (0.0.70, candidate, 0.0.70, candidate). Round 1 ran while another agent was compiling, so load was 6-14; round 2 ran on a quiet machine (load below 0.5).

| Workload | wasmi 0.0.70 | wasmi candidate | ratio | wasmi-nofuel ratio | wasmi fuel (both versions) |
|---|---|---|---|---|---|
| Havlak | 19,067 ms | 15,066 ms | 0.79 | 0.95 | 8,314,017,017 |
| Richards | 194.6 ms | 139.3 ms | 0.72 | 0.74 | 115,937,690 |
| List | 27.3 ms | 17.4 ms | 0.64 | 0.98 | 18,059,752 |

(medians over both rounds; round 2 alone: wasmi 0.77 / 0.70 / 0.88, wasmi-nofuel 1.14 / 0.91 / 1.24).

* **No meter remnant.** The candidate's artifacts contain no `oxi_budget`/`oxi_depth`/`oxi_unlimited`. The wasmi fuel of every workload is the same number in 0.0.70 and in the candidate, so wasmi executes the same instruction count. The modules differ in bytes (about 22,000 bytes differ on List and Richards, and Havlak is 42 bytes longer), but not in executed work.
* **No measurable gap locally.** The same executed instruction count (identical wasmi fuel), no meter exports, and the same `wasmi` crate. The differences seen go in both directions (wasmi with fuel 0.64-0.88 in the candidate's favour, round-2 `wasmi-nofuel` 1.14 / 1.24 against it) and stay within the ±20 % run-to-run noise of this machine.
* **The ~10 % on GitHub (28.6x against 26.0x interpreter/Node) is most likely runner noise.** The number is a ratio to Node and a single GitHub run on a shared runner. Nothing measured here points to an incomplete fix or to another 0.0.75 change in the interpreter path. Confirm on the next local night (more iterations), not before the release.

## Docs against behaviour (item 4)

* `abi.md` 3.1 (`oxi_budget` "false by default since 0.0.76"), 3.4 (both trap sources) and the wasmi bullet of 3.7 match the code. The calibration wording and the D-61 sentence were fixed (REL76-03), and the `.wasm` instrumentation of `oxi-native` was added (REL76-02).
* `docs/stages/8.2b/implementation-slice2.md` rows "Linear-region Wasm instrumentation" and section 2 match the code (runtime honours `oxi_budget` only when present).
* CHANGELOG: the fix bullet is correct; this round added the BAD ACTOR bullet and the known limitations (units differ, 0.0.75 fuel numbers do not carry over).

## Release checklist for 0.0.76 (item 5)

`scripts/oxiscript-version.sh --owner-release "<reason>"` prints `0.0.76` (35 changed lines since 0.0.75, so the line rule does not apply; owner release: tag with `carry=0` and `owner-release=<reason>`). `--check` currently reports 0.0.75 everywhere.

1. Every `oxiscript-*` crate manifest (incl. `oxi-bindgen`, `oxi-bindgen-macros`, `oxi-bindgen-schema`, `oxiscript-rc`, `oxiscript-rtbridge`): `0.0.75` -> `0.0.76`.
2. `Cargo.lock`, then `fuzz/Cargo.lock`.
3. `oxiscript/oxiscript-cli/rust-bridge.lock` via `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`, run **after** `Cargo.lock` (REL75-02).
4. `editors/vscode-oxiscript/package.json` and `package-lock.json` (both root entries).
5. Snapshots `oxiscript/oxiscript-cli/tests/snapshots/check_bad_syntax.json` and `check_bad_types.json` (`"version"`).
6. CHANGELOG: `## Unreleased` -> `## OxiScript 0.0.76 — <date> (owner release: interpreter regression fix)`.
7. `docs/oxiscript/VERSIONING.md`: the owner-numbering note (0.0.76 released, carry rule counts from that tag).
8. OxiUI stays **0.7.4**: no `oxiterm-*` file changed since `oxiscript-v0.0.75` (only blog posts and docs). Note for the owner: OxiUI page scripts behave differently through the `oxiscript-lower` dependency (2x faster again, wasmi units). That is a dependency effect, not an OxiUI code change.
9. `scripts/oxiscript-version.sh --check`, `node scripts/check-docs.mjs`, `scripts/check-no-local-paths.sh`, then tag. The deploy publishes all three sites with a rebuilt playground package (REL76-05).

## Commits and tests

* This branch: `oxiscript-native/src/bin/oxi-native.rs` (REL76-02), `oxiscript-native/src/lib.rs` and `docs/oxiscript/abi.md` (REL76-03), CHANGELOG, this report, `oxiscript/oxiscript-cli/tests/bad_actor_release076.rs`.
* New tests (6): `rel76_01_interpreter_compile_paths_carry_no_meter`, `rel76_02_runaway_stops_with_e0420_in_oxi_run_oxi_test_and_playground`, `rel76_03_limits_fuel_request_is_the_wasmi_budget`, `rel76_04_host_call_bytes_are_charged_on_wasmi_fuel`, `rel76_05_explicitly_metered_module_is_still_bounded_on_wasmi`, `rel76_06_oxi_native_fuel_on_meters_an_oxi_build_artifact` (needs w2c2; skips loudly without it; `OXI_REQUIRE_W2C2=1` makes that a failure).
* Runs: `bad_actor_release076` 6/6 with w2c2 and `OXI_REQUIRE_W2C2=1`; `oxi-native` unit tests; `cargo clippy -p oxiscript-native -p oxiscript-cli --all-targets -D warnings` (1.100.1) clean; `check-docs`, `check-no-local-paths`.

## Not covered

* The full `oxiscript-cli` / `oxiscript-native` suites were not re-run here (green in the candidate's CI and gate). This branch changes only the `oxi-native` CLI loader for `.wasm` input with `--fuel-mode on`. The native BAD ACTOR tests for BA-2b2-01/02 (`r_native_refuses_a_module_without_fuel_counters`, `..._forged_fuel_counters`, `r_emit_c_honours_the_fuel_mode...`) drive the library (`build_exe`, `emit_c`), which still refuses counter-free bytes. The only test that drives the CLI binary (`r_cli_rejects_out_of_range_fuel`) uses `.oxs`. BA-2b2-01 still fails closed in the library. In the CLI, a counter-free `.wasm` is now metered instead of refused, which is deliberate. This branch needs its own CI run.
* Board simulators with `emit-c --fuel-mode on` on a `.wasm` (the code path is the same loader as `run`).
