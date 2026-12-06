#!/bin/bash
# Runs on the TEST MACHINE, started by scripts/oxiperf-remote.sh (nohup). Everything it needs is in the bundle
# directory (argument 1); it never touches the network. Arguments: BUNDLE RUNDIR, then the settings as environment:
#   ENGINES WORKLOADS_SKIP OPT_LEVELS INVOCATIONS ITERS WARMUP HEAVY_INVOCATIONS HEAVY_ITERS HEAVY_WARMUP TASKSET_CPU CHILD_TIMEOUT_MS
set -u
BUNDLE=$(cd "$1" && pwd); RUN="$2"
ulimit -c 0
mkdir -p "$RUN" "$BUNDLE/tmp"
export TMPDIR="$BUNDLE/tmp" OXI_PERF_REPO="$BUNDLE/repo" OXI_W2C2_SRC="$BUNDLE/w2c2-src" OXI_NATIVE_HOST_LIB="$BUNDLE/liboxiscript_native_host.a" XDG_CACHE_HOME="$BUNDLE/cache"
OXIPERF="$BUNDLE/oxiperf"
# C compiler flags of the machine (CC_FLAGS): a 32-bit x86 gcc defaults to x87 arithmetic (80-bit intermediates), whose
# results differ from the WebAssembly/IEEE double semantics of wasmi and from Rust (SSE2): without `-msse2 -mfpmath=sse`
# the float workloads (mandelbrot, nbody, lib_color) fail the checksum comparison. The harness and the native toolchain
# now pass those flags themselves (oxiscript_native::tool::float_flags), so CC_FLAGS is normally empty; when set, a
# wrapper first on PATH adds them to the harness' own `gcc` calls (c-gcc row) and OXI_CC (the w2c2 rows).
REALCC=$(command -v gcc)
if [ -n "${CC_FLAGS:-}" ]; then
  mkdir -p "$BUNDLE/bin"
  printf '#!/bin/sh\nexec %s %s "$@"\n' "$REALCC" "$CC_FLAGS" > "$BUNDLE/bin/gcc"; chmod +x "$BUNDLE/bin/gcc"
  export PATH="$BUNDLE/bin:$PATH" OXI_CC="$BUNDLE/bin/gcc"
fi
PIN=""; [ -n "${TASKSET_CPU:-}" ] && command -v taskset >/dev/null && PIN="taskset -c $TASKSET_CPU"

# Measurement hygiene: what the machine looked like when the run started (a report that cannot show it is not trusted).
{
  echo "started: $(date -u +%FT%TZ)"
  echo "kernel: $(uname -srm)"
  echo "gcc: $($REALCC --version | head -1); flags added by the harness wrapper: ${CC_FLAGS:-none}"
  echo "loadavg: $(cat /proc/loadavg)"
  echo "cpu: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //'), $(grep -c '^processor' /proc/cpuinfo) logical CPU(s), $(grep -m1 'cpu MHz' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //') MHz"
  g=/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor
  echo "governor: $( [ -r $g ] && cat $g || echo 'none (no cpufreq driver)')"
  echo "mem: $(grep -E 'MemTotal|MemAvailable|SwapTotal' /proc/meminfo | tr -s ' ' | tr '\n' ';')"
  echo "ac_online: $(cat /sys/class/power_supply/*/online 2>/dev/null | tr '\n' ' ')"
  echo "taskset: ${PIN:-none}"
  echo "ulimit -c: $(ulimit -c)"
  echo "top processes before the run:"; ps -eo pcpu,pmem,comm --sort=-pcpu | head -6
} > "$RUN/hygiene.txt"
echo running > "$RUN/STATE"

ALL=$(grep -oP 'Workload \{ id: "\K[a-z0-9_]+' "$BUNDLE/repo/oxiscript/oxiscript-perf/src/workloads.rs")
skip="${WORKLOADS_SKIP:-}"
[ -n "${WORKLOADS_ONLY:-}" ] && ALL=$(echo "$ALL" | grep -xF -f <(echo "$WORKLOADS_ONLY" | tr ',' '\n'))
MAIN=$(echo "$ALL" | grep -vx -e awfy_havlak -e lib_stackblur | { [ -n "$skip" ] && grep -vxF -f <(echo "$skip" | tr ',' '\n') || cat; } | paste -sd, -)
rc=0
for opt in $OPT_LEVELS; do
  run() { # name invocations iters warmup workloads
    OXI_OPT=$opt $PIN "$OXIPERF" run --tier ci --out "$RUN/opt$opt-$1" --invocations "$2" --iters "$3" --warmup "$4" \
      --workloads "$5" --engines "$ENGINES" --child-timeout-ms "${CHILD_TIMEOUT_MS:-7200000}" > "$RUN/opt$opt-$1.log" 2>&1 || rc=1
    echo "$(date -u +%T) finished opt$opt-$1 (rc so far $rc)" >> "$RUN/progress.txt"
  }
  [ -n "$MAIN" ] && run main "$INVOCATIONS" "$ITERS" "$WARMUP" "$MAIN"
  echo "$ALL" | grep -qx awfy_havlak || skip="$skip,awfy_havlak"
  echo "$ALL" | grep -qx lib_stackblur || skip="$skip,lib_stackblur"
  case ",$skip," in *,awfy_havlak,*) ;; *) run havlak "$HEAVY_INVOCATIONS" "$HEAVY_ITERS" "$HEAVY_WARMUP" awfy_havlak;; esac
  case ",$skip," in *,lib_stackblur,*) ;; *) run stackblur "$HEAVY_INVOCATIONS" "$HEAVY_ITERS" "$HEAVY_WARMUP" lib_stackblur;; esac
done
echo "finished: $(date -u +%FT%TZ)" >> "$RUN/hygiene.txt"
echo "loadavg at end: $(cat /proc/loadavg)" >> "$RUN/hygiene.txt"
echo "done rc=$rc" > "$RUN/STATE"
