# OxiPerf on test machines

Owner decision 2026-12-04: OxiPerf also runs on the Eee PC, and later on the other machines we add (Core 2 Duo desktop, Raspberry Pi, ...).
The GitHub runner run (`.github/workflows/oxiperf.yml`) stays the main, repeatable one; a test machine adds a real old or small CPU.

## Running it

```bash
scripts/oxiperf-remote.sh <ssh-host> --profile eee --smoke    # one invocation x 2 iterations: a cost probe
scripts/oxiperf-remote.sh <ssh-host> --profile eee            # the full run with the profile's counts (detached, nohup)
scripts/oxiperf-remote.sh <ssh-host> --status                 # state, progress, load
scripts/oxiperf-remote.sh <ssh-host> --collect                # copy the results back to bench/oxiperf/results/
```

`<ssh-host>` is anything `ssh` accepts with key login. It is never written to a tracked file or a report. What the script does:

1. Cross-compiles `oxiperf` and `liboxiscript_native_host.a` for the profile's Rust target. The build host has no 32-bit libc, so for
   `sysroot = "host"` it copies the machine's own crt files, libc and libgcc over the LAN (a read-only copy of about 15 MB) and links
   against them with the build host's `gcc -m32`.
2. Fetches w2c2 (pinned, licence-checked, `scripts/w2c2/fetch.sh`) here; the machine builds its own translator with its own gcc.
3. Copies a bundle (`~/oxiperf-bundle`: the binary, the host library, `bench/oxiperf`, `std-preview`, the w2c2 sources). The harness
   finds its data through `OXI_PERF_REPO` instead of the path it was built from.
4. Starts `bench/oxiperf/remote/run-on-host.sh` detached. It records the machine state first (kernel, gcc, load, processes, governor,
   AC power, `ulimit -c 0`, `taskset`), then runs the main workloads, Havlak and `lib_stackblur` separately (as the workflow does).
   Output: `~/oxiperf-runs/<run id>/` (`hygiene.txt`, `STATE`, `progress.txt`, `opt<N>-<set>/` with `raw.jsonl`, `summary.json`, `report.md`).

**Nothing goes from the test machine to the internet.** Nothing is installed there and nothing is fetched there; everything travels
over the LAN from the build host. Do not run `scripts/w2c2/fetch.sh` or `bench/oxiperf/drivers/fetch_restricted_upstream.sh` on it (the
second one only supplies JavaScript files for the `js-node` row, so a machine without Node does not need it).

After `--collect`, `python3 -I bench/oxiperf/remote/machine_report.py <collected dir>` prints the per-workload tables (times, ratios
between engines, fuel) for the machine report (`docs/stages/8.Bench/machines/<machine>-<date>.md`).

Time budget on the Eee (900 MHz Celeron M): the C compiler needs about 35 minutes for the w2c2 builds of the 25 main workloads
(cached afterwards), Havlak costs about 4 minutes per iteration on wasmi, a full round of all workloads about 4 minutes on wasmi.
The profile's counts (5 invocations x 4 iterations, heavy workloads 2 x 2) give a run of roughly three to four hours.

## Findings of the first Eee run (2026-12-05)

* **wasmi aborted with "stack overflow" on every module.** wasmi 2 dispatches with tail calls and assumes LLVM lowers them on
  `x86`; on i686 it does not (handlers take their arguments on the stack), so each Wasm instruction nested a native frame.
  `oxiscript-runtime` now selects wasmi's `portable-dispatch` on 32-bit x86 (slower, correct).
* **The native path computed doubles on the x87 FPU.** `gcc` for i686 defaults to x87 with 80-bit intermediates: AWFY Mandelbrot
  gave 255 natively where wasmi (correct) gives 191, also `awfy_nbody` and `lib_color`. The native toolchain now passes
  `-msse2 -mfpmath=sse` on 32-bit x86 (`oxiscript_native::tool::float_flags`); for a CPU without SSE2 `-ffloat-store
  -fexcess-precision=standard` is used, which is slower and still not exactly IEEE (the x87 exponent range stays). Test:
  `float_steps_are_ieee_double_not_x87`.

## Adding a machine

Add one table to `bench/oxiperf/machines.toml`: architecture and Rust target, CPU and RAM (for the report), the engines the machine
can run, default counts (`invocations`, `iters`, `warmup`, and the smaller `heavy_*` set), workloads to skip. No host or address in it.
Then `scripts/oxiperf-remote.sh <ssh-host> --profile <name>`. A 32-bit x86 machine (Eee, Core 2) reuses the `i686` target; a Raspberry
Pi needs its own `rust_target` (`aarch64-unknown-linux-gnu` or `armv7-unknown-linux-gnueabihf`) and `sysroot = "host"` with the
matching `gcc` flags in the script.

## Reading a test-machine report

* Compare **ratios between engines of one machine**, never absolute times across machines (the GitHub rows are x86_64, shared, 4 vCPU).
* No Node and no Wasmtime on i686 (Cranelift has no 32-bit x86 backend): the baselines are `rust-native` and `c-gcc`.
* One machine, one core, a few invocations: provisional until repeated.

## Planned: `rust-iso`

A machine without Node needs a reference. Planned (owner 2026-12-04): an engine `rust-iso`, a Rust program as isomorphic as possible
to the OxiScript one (same algorithm, data structures, allocation pattern and checks), compiled for that machine, one source per
workload at `bench/oxiperf/suites/<id>/iso.rs`. The hook is ready: the engine list is per machine (`engines` in `machines.toml`), the
suites already hold per-workload Rust sources (`main.rs`, used by `rust-native`), and the remote script passes the list through. Open
question for the harness work: whether the existing `main.rs` twins already count as isomorphic or `rust-iso` is a separate engine id.
