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
PIN=""; [ -n "${TASKSET_CPU:-}" ] && command -v taskset >/dev/null && PIN="taskset -c $TASKSET_CPU"

# Measurement hygiene: what the machine looked like when the run started (a report that cannot show it is not trusted).
{
  echo "started: $(date -u +%FT%TZ)"
  echo "kernel: $(uname -srm)"
  echo "gcc: $(gcc --version | head -1)"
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
MAIN=$(echo "$ALL" | grep -vx -e awfy_havlak -e lib_stackblur | { [ -n "$skip" ] && grep -vxF -f <(echo "$skip" | tr ',' '\n') || cat; } | paste -sd, -)
rc=0
for opt in $OPT_LEVELS; do
  run() { # name invocations iters warmup workloads
    OXI_OPT=$opt $PIN "$OXIPERF" run --tier ci --out "$RUN/opt$opt-$1" --invocations "$2" --iters "$3" --warmup "$4" \
      --workloads "$5" --engines "$ENGINES" --child-timeout-ms "${CHILD_TIMEOUT_MS:-7200000}" > "$RUN/opt$opt-$1.log" 2>&1 || rc=1
    echo "$(date -u +%T) finished opt$opt-$1 (rc so far $rc)" >> "$RUN/progress.txt"
  }
  [ -n "$MAIN" ] && run main "$INVOCATIONS" "$ITERS" "$WARMUP" "$MAIN"
  case ",$skip," in *,awfy_havlak,*) ;; *) run havlak "$HEAVY_INVOCATIONS" "$HEAVY_ITERS" "$HEAVY_WARMUP" awfy_havlak;; esac
  case ",$skip," in *,lib_stackblur,*) ;; *) run stackblur "$HEAVY_INVOCATIONS" "$HEAVY_ITERS" "$HEAVY_WARMUP" lib_stackblur;; esac
done
echo "finished: $(date -u +%FT%TZ)" >> "$RUN/hygiene.txt"
echo "loadavg at end: $(cat /proc/loadavg)" >> "$RUN/hygiene.txt"
echo "done rc=$rc" > "$RUN/STATE"
