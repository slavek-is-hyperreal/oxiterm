# BAD ACTOR round: the measurement-only switch `bench_no_fuel_metering` (8.Bench, AWFY branch)

Round of 2026-12-02, before merging the Are We Fast Yet branch. Target: `Limits::bench_no_fuel_metering` in
`oxiscript-runtime` (the engine built without fuel metering) and the OxiPerf engine row `oxiscript-wasmi-nofuel`
that uses it. Owner principles checked against: fuel limits are the sandbox's protection (a runaway loop must
stop); the 8.Lim host policy (D-44) decides resources; D-50: fuel off is **not** a product mode (measurement
only; never on hosting, the playground or page scripts; time and memory limits always stay).

Gate: run 46916872544 on b9beb47, green (the first run, 46877205667, failed only on the clippy lint fixed in b9beb47).

Tests: `oxiscript/oxiscript-runtime/tests/bad_actor_nofuel.rs` (the tests that set the switch need
`--features bench-unmetered`; the gate runs them in the step `test-oxiscript-runtime-bench`) and
`oxiscript/oxiscript-perf/tests/bad_actor_nofuel.rs` plus unit tests in `oxiscript-perf/src/driver.rs` (gate step
`test-oxiscript-perf`). The tests of NF-01, NF-02 and NF-04 were run locally on the pre-fix code and failed there
(NF-02 showed 4 611 686 018 427 387 903 fuel; NF-04 was still running at the test's 25 s deadline). NF-03 is a
hardening: its scan would have passed on the old code (only the runtime and OxiPerf named the field), so its test is
a regression fence, not a reproduction. Tests and fixes landed together.

## Findings

| id | severity | finding | test | fix commit | status |
|---|---|---|---|---|---|
| NF-01 | high | With metering off the engine never yields `OutOfFuel`, so the resumable slicing that enforces `call_wall_micros` never gets control: a host that sets a wall-clock limit (or grants `unlimited_fuel`, whose notice says "the wall-clock limit ... still apply") would run an infinite loop forever. Now the build is refused with `OXS-E0432` before `oxi_init` and before any notice; a mismatch between the engine's metering and the granted limits is refused too. | `nf01_wall_clock_limit_with_unmetered_engine_is_refused`, `nf01_unlimited_fuel_with_unmetered_engine_is_refused` | 16183ba, b9beb47 | fixed |
| NF-02 | medium | `get_fuel()` fails on an unmetered store and `unwrap_or(0)` turned "nothing counted" into "the whole budget was used": `last_fuel_used()` reported 4 611 686 018 427 387 903 (`u64::MAX / 4`), and the same number reached trap reports, the pump's fuel budget (every pump stopped after one entry) and the collector's "burned" heuristic. An unmetered run now reports 0 everywhere. OxiPerf's own row already printed 0 (it zeroes the metric), so no published number was wrong. | `nf02_unmetered_run_reports_no_fuel` | 16183ba | fixed |
| NF-03 | medium | The switch was a plain `pub` field of `Limits` with a `Default`: any embedder (page scripts in `oxiterm-core`, the playground, `oxi run`, a future host) could turn metering off with one struct-literal line, and nothing would notice. Now the field exists only with the Cargo feature `bench-unmetered` (`#[doc(hidden)]`), enabled only by `oxiscript-perf`. Because Cargo unifies features in a multi-package build (`cargo test --workspace`), a second fence scans the workspace: the identifier and the feature may appear only in `oxiscript-runtime` and `oxiscript-perf`, and the runtime's `default` features never include it. | `nf03_switch_is_used_only_by_oxiperf` | 16183ba, b9beb47 | fixed (hardening) |
| NF-04 | medium | OxiPerf waited for every child with `Command::output()` and no deadline. The unmetered row has neither fuel nor a wall-clock tick, and the metered rows run with `u64::MAX / 4` fuel and `call_wall_micros = 0`, so a child that never finishes blocked the whole run until the 360-minute job timeout. The tool-version probes (`node -p ...`, `git`, `rustc`) had the same gap. Now each child has a deadline (`--child-timeout-ms`, default 1 hour) and each probe 10 s; stdout and stderr are drained on threads, a late child is killed and reaped, and its cell is reported invalid ("timed out after N ms (killed)"). | `nf04_a_hanging_child_is_killed_at_its_deadline`, `driver::tests::a_child_past_its_deadline_is_killed_and_reaped` | 16183ba | fixed |
| NF-05 | low | `output_with_timeout` joins the stdout/stderr drain threads after killing a late child. A child that left a grandchild holding the pipes would make the join wait for that grandchild, bringing the unbounded wait back. No current engine does this (the children are single processes; the test's fake `node` uses `exec`). Fix: on the timeout path return the error without joining the drain threads. | none yet | - | open |

## Probes that held

| probe | result | test |
|---|---|---|
| `Limits` deserialised from anywhere (`oxi.toml`, `@limits`, manifest, host policy files, `pages.json`, playground config) | `Limits` has no serde derive; the only resource input is `LimitsRequest`, whose keys are `fuel`, `pump_fuel`, `memory`: any other key (including `bench_no_fuel_metering`, `unmetered`, `no_fuel`) is an error (`OXS-E0430`) | `probe_request_cannot_name_the_switch` |
| The 8.Lim policy (`decide`) sets or drops the switch | It never touches it: the effective limits start from `base.clone()`, in every `PolicyMode` | `probe_policy_decision_carries_the_host_setting` |
| `oxi run` flags, environment variables, playground and page-script hosts | `oxi run` goes through `oxiscript_playground::run`, which builds `Limits { .., ..Limits::default() }`; `oxiterm-core` page scripts use `Limits::default()`; no `env::var` in the runtime, playground or CLI reaches limits. None of them can name the field now (NF-03) | `nf03_switch_is_used_only_by_oxiperf` (scan) |
| Default | off | `probe_default_is_metered` |
| Memory limit without metering | still enforced (`StoreLimits`, independent of fuel): `memory.grow` past the cap returns -1 | `probe_memory_limit_holds_without_metering` |
| `charge()` skipping more than fuel | it returns early only for the fuel part; the host-call count is still kept and host calls work (engine and per-call configuration agree), by test; that the wall check and `max_host_payload` follow it unchanged was checked by reading `make_import` | `probe_host_calls_still_counted_without_metering` |
| Hot reload / restart with different limits | every build goes through `Instance::build`, which now refuses a metering mismatch with the host's engine | NF-01 tests |
| Reports fooled by the nofuel row | the child reports fuel 0 for the unmetered engine and the table prints fuel only when it is positive; the metering-cost table compares medians only | `probe_nofuel_row_reports_no_fuel` |

## Notes

- A wasmi call cannot be interrupted from outside without fuel ticks, so the in-process test for NF-01 checks
  the refusal, not the hang (a spinning thread could not be stopped). The process deadline (NF-04) is what
  bounds a measurement child.
- The 1-hour default against the real numbers: the metered wasmi rows of the 2026-12-01 GitHub run execute about
  2 to 4.7 billion fuel per second (`sort` 206 M fuel in 100 ms, `awfy_mandelbrot` 1.79 G in 378 ms). Havlak at its
  smallest verified size is about 12 billion fuel per iteration, so about 6 s per iteration and about 5.5 minutes for
  the largest derived plan of one child (3 warm-up + 50 measured iterations): roughly 10x headroom. A big run that
  sizes a workload up by more than about 5x should pass `--child-timeout-ms` explicitly in
  `.github/workflows/oxiperf.yml`; the deadline stays far below the 360-minute job timeout.
- NF-01 refuses only the combinations that promise a wall-clock stop. A host with the switch on and no wall-clock
  limit (for example a host built like the `oxiterm-core` page-script host: no clock, `call_wall_micros = 0`) would
  still run a loop forever. For hosts in this repository the fence is NF-03 (the feature plus the workspace scan);
  an embedder outside the repository could still enable `bench-unmetered` itself, which D-50 forbids for any
  product host.
- Commit b9beb47 only silences `clippy::unused_self` on `Limits::unmetered` when the feature is off (the first gate
  run failed on that alone).
- Workspace feature unification checked: `cargo check --all-targets` of oxiscript-lower, oxiscript-playground,
  oxiscript-cli, oxiscript-native-host and oxiterm-core with `oxiscript-runtime/bench-unmetered` forced on compiles
  (every `Limits` literal outside the runtime uses `..Default`), so `cargo test --workspace` on main is not broken.
