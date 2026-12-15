# 8.S3 board simulators (owner 2026-12-09)

Owner's instruction: start the tests with board simulators; closed-source tools are fine, but their code never goes into the
repository. The repository holds only our scripts (`scripts/boards/`), pinned versions with SHA-256 checksums and this note. Every
third-party tool is fetched into `$OXI_BOARDS_TOOLS` (default `~/.cache/oxiscript/boards`), nothing is installed system-wide, nothing
needs root, and nothing is written outside that directory, `TMPDIR` and `CARGO_TARGET_DIR`.

Status: **ARMv6 (Raspberry Pi 1) works and runs the whole native differential suite; ESP32-S3 works for OxiScript programs that use
`host:log` only.** Neither replaces a real board (see "What a simulator does not prove"). Not in CI yet; the lead runs them locally.

## Commands

```
scripts/boards/fetch-tools.sh armv6      # Bootlin armv6 glibc gcc, qemu-user (Debian .deb, unpacked), w2c2 (scripts/w2c2/fetch.sh)
scripts/boards/fetch-tools.sh esp        # ESP-IDF v5.5.6 (pinned commit), its Xtensa gcc, Espressif's QEMU fork
rustup target add arm-unknown-linux-gnueabihf
export OXI_BOARDS_TOOLS=... TMPDIR=... CARGO_TARGET_DIR=...     # roomy places; never /tmp

scripts/boards/run-armv6.sh suite        # tests/differential.rs, cross-built for ARMv6, run in qemu-arm: ~10 min
scripts/boards/run-armv6.sh prog scripts/boards/programs/board_smoke.oxs --call fibo i32:20 --call divide i32:1 i32:0
scripts/boards/run-esp32.sh hello        # plain ESP-IDF hello_world in QEMU (esp32s3, PSRAM)
scripts/boards/run-esp32.sh prog bench/oxiperf/suites/awfy_sieve/main.oxs --call run i32:10
scripts/boards/run-esp32.sh suite        # smoke program (one run per trap) + the 8 workloads, ~25 min
```

## Raspberry Pi 1 (ARMv6, armhf): user-mode QEMU

* **Cross compiler:** Bootlin `armv6-eabihf--glibc--stable-2026.08-1` (gcc default `arm1176jzf-s`, VFPv2, hard float; the wrapper
  `arm-cc.sh` also passes `-march=armv6zk -mfpu=vfp -mfloat-abi=hard`). **Runner:** `qemu-arm` 7.2 from the Debian 12 `qemu-user-static`
  package (hash equal to the SHA256 field of the bookworm `Packages` index; trixie moved the static binaries into a dynamic package),
  `-cpu arm1176`, so an ARMv7-only instruction is a SIGILL. The built executables are `ELF32 ARM`, `Tag_CPU_arch: v6KZ`, `Tag_FP_arch: VFPv2`.
* **Rust host library:** `oxiscript-native-host` for `arm-unknown-linux-gnueabihf` (the Rust target is ARMv6 + VFPv2), linked by `arm-cc.sh`.
* **No new test code.** `oxiscript-native` got one hook: `OXI_NATIVE_RUNNER` (a command that runs the executable, with the executable
  first) and `OXI_NATIVE_TIMEOUT_SCALE` (an integer 1..=1000 that multiplies the wall-clock timeout of the driver). Since the 8.2b
  BAD ACTOR round 2 (BA-2b2r2-05) the library does not read them itself: they are `Script::runner` / `Script::timeout_scale`, filled
  from the environment only by `Script::with_board_env()`, which the `oxi-native` command line and the `differential.rs` harness call. With
  `OXI_CC`, `OXI_NATIVE_HOST_LIB`, `OXI_NATIVE_RUNNER` set (`scripts/boards/armv6-env.sh`) the existing `differential.rs` compares, line
  for line, the transcript of the ARMv6 executable under qemu with the wasmi reference of the real `oxiscript-runtime` on the PC.
* **Result (2026-12-09), `scripts/boards/run-armv6.sh suite`:** 13 of 13 tests pass.
  - `oxiperf_workloads_run_identically`: `awfy_mandelbrot`, `awfy_sieve`, `sort`, `map_set`, `string_template`, `json_tokenize`, `tree`,
    `matmul` (the sizes of the test), identical results, no trap, `deinit live=0`.
  - `lower_test_programs_run_identically`: 40 programs extracted from the compiler tests, 37 compared identical (43 scripts, log output
    in 37), 3 do not compile with log+state, 0 need other host interfaces.
  - `arithmetic_and_traps` (13 scripts, 11 traps compared), `guest_traps_keep_their_kind` (4 traps), `float_steps_are_ieee_double_not_x87`
    (the class that broke on the Eee PC: ARM VFP is IEEE per step, identical), `float_to_text_is_identical_natively`,
    `memory_limit_and_out_of_memory`, `objects_cycles_unions_closures_and_deinit`, `log_sanitising_limits_and_budget`,
    `state_capability_results_quotas_and_out_buffers`, `unsupported_modules_are_refused_not_miscompiled`,
    `release_flags_and_legacy_flags_produce_identical_transcripts` (-O2 against -O3 -flto).
  - `runaway_programs_are_stopped_without_fuel`: passes (the timer stops a spin loop with exit 124, runaway recursion ends with
    exit 125) with timeout scale 4. With the default scale 20 it fails only because the test asserts "500 ms timer fires in under 10 s":
    500 ms x 20 = 10 s. That is the test's own assumption, not an ARM divergence; the script runs it with scale 4.
* **Limits:** QEMU-user timing means nothing (correctness only). QEMU is more permissive than an ARM1176 plus the Linux kernel for
  unaligned accesses and denormal handling (VFP flush-to-zero is a run-time mode on real hardware), so a pass is necessary, not
  sufficient evidence. The Bootlin glibc is far newer than Raspberry Pi OS's: these executables run under `qemu -L sysroot` but a real Pi 1
  would need a build against its own sysroot (or a static build): input for 8.Mem. Full-size AWFY workloads were not run (qemu is 5-30x
  slower than the board); only the sizes of the differential test.

## ESP32-S3: Espressif's QEMU fork

* **Tools:** ESP-IDF v5.5.6 (commit pinned in `fetch-tools.sh`), the Xtensa gcc that `idf_tools.py` installs under `IDF_TOOLS_PATH`
  (hashes from IDF's own `tools.json`), `qemu-system-xtensa` from the Espressif release `esp-develop-9.2.2-20261109` (QEMU 9.2.2; SHA-256 pinned).
  ESP32-S3 is supported (initial S3 support in release 20240606; virtual RGB LCD and octal flash/PSRAM in 20250228, PSRAM fixes in 20250817, SDMMC and TIE vector instructions in 20260417; the release used here is 20261109).
  All env (`IDF_TOOLS_PATH`, `PIP_CACHE_DIR`, `XDG_CACHE_HOME`, ccache off) stays under the tools dir: no `~/.espressif`.
* **Hello world:** `run-esp32.sh hello` builds ESP-IDF's `hello_world` for `esp32s3` (4 MB flash, 8 MB octal PSRAM in `sdkconfig.defaults`) and
  boots it in QEMU (`-machine esp32s3 -m 8M -global driver=ssi_psram,property=is_octal,value=true`): bootloader, 2 cores, "Hello world!".
* **OxiScript on the S3:** `oxi-native emit-c` (new, ~20 lines in `tool.rs`: the front half of `build_exe`: vetted module -> `oxi.wasm` -> w2c2 C +
  `oxi_glue.c`) writes the C sources; `scripts/boards/esp32s3/` is an ESP-IDF app that compiles them with the IDF gcc
  (`-DW2C2_RUNTIME_CHECKS=1`, `-ffp-contract=off`, as on the PC) with a 150-line C replacement of the Rust host library (`oxih_min.c`: `host:log` only, same
  transcript lines) and a driver (`main.c`: the run flow of `oxihost.c` without signals/timers; w2c2's `trap` longjmps back). The wasm memory (2 pages here) is
  allocated by `calloc`; with `CONFIG_SPIRAM_USE_MALLOC` and a 4 KiB internal threshold it lands in PSRAM: the driver prints the free heap around instantiation, and for the 2-page module free PSRAM drops by 131 076 bytes (128 KiB + block header) while free internal RAM drops by 324 bytes. `run-esp32.sh prog` builds, boots QEMU, waits for the sentinel
  line and diffs the transcript with the reference transcript of the same program on the PC (`oxi-native run --diff` first proves that one equal
  to wasmi, so the chain is wasmi = x86 native = ESP32-S3 QEMU).
* **Result (2026-12-09):** `scripts/boards/programs/board_smoke.oxs` (fib, integer division and a division-by-zero trap, floats, f32, objects with a
  cycle and `deinit live=0`, string templates, arrays, log lines) is identical, including one run per trap kind (`divide 1/0` = `div_by_zero`, `at 5` = bounds `unreachable guest=bounds`, `checkedAdd i32::MAX+1` = `int_overflow`, `mulDiv 1e308*10/10` = f64 overflow to infinity), and all 8 OxiPerf workloads at the differential test sizes (`awfy_mandelbrot 50`, `awfy_sieve 10`, `sort 500`, `tree 6`,
  `matmul 12`, `map_set 200`, `string_template 100`, `json_tokenize 50`, `run(n)` + deinit) are identical to the reference. Each QEMU run takes 1-3 minutes of wall time.
* **What `oxi build --target micro` still needs** (this was the smallest manual path):
  1. an `emit-c` / `micro` backend in the compiler that does what `emit-c` does but also generates the ESP-IDF component (CMake, `script`-less `app_main` that
     calls `main`, not a compiled-in call script) and a C host library; today `oxihost.c` is POSIX only (signals, `setitimer`, pthread stack query) and the host library is Rust.
     Rust for Xtensa is not on rustup (`espup` fork), so the capability implementations (`host:log`, later `host:gpio`, `host:ui`) must exist in C for the micro target.
  2. budget checks (8.2b slice 2, D-48): there is no timer and no fuel here, so a runaway loop hangs the task; a native stack overflow is a FreeRTOS stack canary panic and reboot, not a trap.
     The driver uses a 64 KiB task stack with a 16 KiB redzone (see `bad-actor-micro.md`); w2c2 keeps wasm frames on the C stack.
  3. the memory story: the wasm memory is a `calloc` (PSRAM through the malloc threshold); a program with a larger `initial_pages` or `@limits(memory)` needs an explicit
     placement decision (PSRAM vs internal RAM) and a check against what is free, which the driver prints today only as information.
  4. other host interfaces (`host:state`, display, touch, GPIO) and the log sanitiser/budget of `oxiscript-abi` (the shim cuts at 1024 bytes and replaces control characters; no per-turn line budget).
  5. flashing and the 4.3" 800x480 display: QEMU has a virtual RGB LCD (`esp_lcd_qemu_rgb` component) that could host a first OxiUI frame test; not tried.
* **Limits:** QEMU emulates the LX7 single-precision FPU to the letter of the spec; whether the real S3 flushes f32 denormals or differs in NaN payloads is a question for the real board. QEMU does not model timing or the real PSRAM/cache behaviour; a pass says the generated C is correct on the Xtensa LX7 ISA and the IDF libc, not that it is fast enough or fits.

## Wokwi (reconnaissance only, nothing signed up for)

* The Wokwi CLI (`wokwi-cli`, MIT licence, a static Linux binary on its GitHub releases) is a client: the simulation runs **in Wokwi's cloud**; the firmware is uploaded
  for each run and deleted afterwards. It needs an API token (`WOKWI_CLI_TOKEN`, created on the Wokwi CI dashboard after signing in), so CI use means an account and a secret.
* Free plan: 50 simulation minutes per rolling 30 days, 5 minutes per CI session (Hobby 200 / 5, Hobby+ 500 / 10, Pro 2000 / 50 minutes; Pro EUR 25 per seat per month). The Terms of Service
  allow the service "for personal non-commercial purposes only"; commercial use (including, we must assume, a company's CI) needs a paid plan or a talk with them. The VS Code extension is free for open-source projects with a 30-day license key.
* ESP32-S3 (and S3 DevKitC-1) is simulated, PSRAM is listed, UART/SPI/I2C/LEDC/RMT work; projects need `wokwi.toml` + `diagram.json` (the CLI can generate them for an ESP-IDF build directory:
  `build/flasher_args.json`), and `idf-wokwi` is a pip extension for `idf.py`.
* Consequence for D-36: the firmware that `run-esp32.sh` builds is exactly what Wokwi would run (an ELF/bin of an ESP-IDF app), so supporting it later is a `wokwi.toml` + `diagram.json` per template; whether it can run in
  our CI is a licence question for the owner (account, token, free-tier minutes, commercial terms). Our own QEMU path above has no such dependency and gives the transcript comparison Wokwi's serial-text expectations do not.

## What a simulator does not prove

Timing, flash and heap numbers, thermal or power behaviour, real peripherals, and the real libc/kernel of the board. Calibration of the D-48 units and the 8.Mem numbers still need the real
Raspberry Pi 1 and the real N16R8 board.

## Disk used

Tools dir (outside the repo): about 3.3 GB (IDF Xtensa/RISC-V/gdb/openocd tools 2.2 GB, ESP-IDF checkout 346 MB, Bootlin toolchain 212 MB, download cache 163 MB, w2c2 checkout 153 MB, qemu-user 130 MB, Espressif QEMU 36 MB, pip cache 26 MB).
Scratch: the native cache of the ARM and x86 builds of the suite is several GB (`TMPDIR/oxi-native-cache`); the ESP work dir 26 MB; cargo target for the ARM host library and the tests a few hundred MB.

## Default path unchanged

With none of the board variables set, `cargo test --release -p oxiscript-native` (unit tests, `bad_actor_8_2b`, `bad_actor_8lim`, `bad_actor_perf2b_native`, `bad_actor_perf2c`, `bad_actor_perf2d`, `differential` 13/13) passes after the `emit_in`/`compile_in` split and the runner hook. `cargo fmt --check` already reports differences in this crate on `origin/dev` (long lines), so the new code follows the surrounding style instead.

## Notes for the lead

* This branch touches tracked compiler-crate code (`oxiscript-native`: `run.rs` hook, `tool.rs` + `bin/oxi-native.rs` `emit-c`); the default behaviour is unchanged. Decide on a BAD ACTOR round.
* Licences: GCC/glibc (Bootlin, GPL/LGPL), QEMU (GPL-2.0), ESP-IDF (Apache-2.0), w2c2 (MIT): used as separate programs, never linked into or shipped with OxiScript.
