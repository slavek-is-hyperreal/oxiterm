#!/usr/bin/env bash
# Run OxiPerf on a test machine over SSH (owner 2026-12-04). See docs/stages/8.Bench/remote-machines.md.
#
#   scripts/oxiperf-remote.sh <ssh-host> [--profile NAME] [options]       build, copy the bundle, start the run (nohup, detached)
#   scripts/oxiperf-remote.sh <ssh-host> --status [--run-id ID]           state and progress of a run
#   scripts/oxiperf-remote.sh <ssh-host> --collect [--run-id ID]          copy the results back, write the machine report skeleton
#
# <ssh-host> is whatever `ssh` accepts (user@address or an alias). It is never written to a tracked file or a report.
# The machine is described in bench/oxiperf/machines.toml (profile = table name under [machines.*]).
# Options: --invocations N --iters N --warmup N --heavy-invocations N --heavy-iters N --heavy-warmup N
#          --engines a,b --opt 0,1 --only w1,w2 --smoke (1 invocation x 2 iterations, no warm-up wait: a cost probe) --skip-build
#          --run-id ID (default: UTC timestamp) --out DIR (where --collect puts the results; default bench/oxiperf/results/<date>-<profile>-<run-id>)
# Rules: nothing is fetched by the remote machine. The sysroot, w2c2 and the bundle all travel over the LAN from here.
# Needs here: rustup target for the machine, python3 (>= 3.11), rsync, gcc, git; network only for scripts/w2c2/fetch.sh.
set -euo pipefail
ulimit -c 0

HERE="$(cd "$(dirname "$0")/.." && pwd)"
HOST="${1:-}"; [ -n "$HOST" ] && [ "${HOST#--}" = "$HOST" ] || { sed -n '2,15p' "$0"; exit 2; }
shift
PROFILE=eee; ACTION=run; RUN_ID=""; OUT=""; SKIP_BUILD=0; SMOKE=0
declare -A OV=()
while [ $# -gt 0 ]; do
  case "$1" in
    --profile) PROFILE="$2"; shift 2;;
    --status) ACTION=status; shift;;
    --collect) ACTION=collect; shift;;
    --run-id) RUN_ID="$2"; shift 2;;
    --out) OUT="$2"; shift 2;;
    --skip-build) SKIP_BUILD=1; shift;;
    --smoke) SMOKE=1; shift;;
    --invocations|--iters|--warmup|--heavy-invocations|--heavy-iters|--heavy-warmup|--engines|--opt|--only) OV[${1#--}]="$2"; shift 2;;
    *) echo "unknown option $1" >&2; exit 2;;
  esac
done

SCRATCH="${OXIPERF_REMOTE_SCRATCH:-${TMPDIR:-$HOME/.cache}/oxiperf-remote}"
case "$SCRATCH" in /tmp|/tmp/*) echo "refusing a scratch directory under /tmp" >&2; exit 2;; esac
mkdir -p "$SCRATCH"

# --- the profile (python3 -I tomllib; values are shell-quoted) -------------------------------------------------------
eval "$(python3 -I - "$HERE/bench/oxiperf/machines.toml" "$PROFILE" <<'PY'
import sys, tomllib, shlex
t = tomllib.load(open(sys.argv[1], "rb"))["machines"]
p = t.get(sys.argv[2])
if p is None:
    sys.exit("echo 'unknown profile %s (have: %s)' >&2; exit 2" % (sys.argv[2], ", ".join(t)))
for k, v in p.items():
    if isinstance(v, list): v = ",".join(str(x) for x in v)
    print("P_%s=%s" % (k, shlex.quote(str(v).lower() if isinstance(v, bool) else str(v))))
PY
)"
ENGINES="${OV[engines]:-$P_engines}"
OPTS="${OV[opt]:-$P_opt_levels}"; OPTS="${OPTS//,/ }"
INV="${OV[invocations]:-$P_invocations}"; ITERS="${OV[iters]:-$P_iters}"; WARM="${OV[warmup]:-$P_warmup}"
HINV="${OV[heavy-invocations]:-$P_heavy_invocations}"; HITERS="${OV[heavy-iters]:-$P_heavy_iters}"; HWARM="${OV[heavy-warmup]:-$P_heavy_warmup}"
if [ "$SMOKE" = 1 ]; then INV=1; ITERS=2; WARM=1; HINV=1; HITERS=2; HWARM=1; OPTS="${OPTS%% *}"; fi
REMOTE_BUNDLE='$HOME/oxiperf-bundle'       # expanded by the remote shell
REMOTE_RUNS='$HOME/oxiperf-runs'
SSH=(ssh -o BatchMode=yes "$HOST")

latest_run() { "${SSH[@]}" "cd $REMOTE_RUNS 2>/dev/null && ls -1td */ | head -1 | tr -d /"; }

if [ "$ACTION" = status ]; then
  R="${RUN_ID:-$(latest_run)}"; echo "run: $R"
  "${SSH[@]}" "cd $REMOTE_RUNS/$R && cat STATE; cat progress.txt 2>/dev/null; tail -2 opt*.log 2>/dev/null; cat /proc/loadavg"
  exit 0
fi

if [ "$ACTION" = collect ]; then
  R="${RUN_ID:-$(latest_run)}"
  DEST="${OUT:-$HERE/bench/oxiperf/results/$(date -u +%F)-$PROFILE-$R}"
  mkdir -p "$DEST"
  rsync -a --exclude='artifacts/' --exclude='*.o' --exclude='*.wasm' "$HOST:oxiperf-runs/$R/" "$DEST/"
  # the run directories name the machine's home directory in the manifests and logs: never commit that
  grep -rlI "/home/" "$DEST" 2>/dev/null | while read -r f; do sed -i -E 's#/home/[^/ "]+#~#g' "$f"; done
  echo "collected $R -> $DEST (STATE: $(cat "$DEST/STATE"))"
  echo "next: write docs/stages/8.Bench/machines/<machine>-<date>.md from $DEST/*/report.md and $DEST/hygiene.txt"
  exit 0
fi

[ -n "$RUN_ID" ] || RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)"
# --- build (cross-compile here) ---------------------------------------------------------------------------------------
TARGET="$P_rust_target"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$SCRATCH/target-$P_arch}"
if [ "$SKIP_BUILD" = 0 ]; then
  if [ "$P_sysroot" = host ]; then
    # The build host has no 32-bit libc. The machine's own libc, crt files and libgcc travel over the LAN (read-only copy).
    SR="$SCRATCH/sysroot-$P_arch"; mkdir -p "$SR/usr/lib"
    "${SSH[@]}" 'ls -d /usr/lib/gcc/*-linux-gnu/* /usr/lib/*-linux-gnu*' >"$SCRATCH/sysroot-dirs.txt"
    GCCDIR="$(grep '^/usr/lib/gcc/' "$SCRATCH/sysroot-dirs.txt" | tail -1)"
    MLIB="$(grep -E '^/usr/lib/[a-z0-9_]+-linux-gnu$' "$SCRATCH/sysroot-dirs.txt" | head -1)"
    # Only what linking needs: libc (+ ld.so, libm, libgcc_s, libdl, libpthread), the crt objects, libgcc.
    rsync -a --include='*crt*.o' --include='libc.*' --include='libc_nonshared.a' --include='libm.*' --include='libm-*' --include='libmvec*' \
      --include='libdl*' --include='libpthread*' --include='librt*' --include='libgcc_s*' --include='libutil*' --include='ld-linux*' \
      --include='libresolv*' --include='gconv/' --exclude='*' "$HOST:$MLIB/" "$SR$MLIB/"
    ln -sfn usr/lib "$SR/lib"                       # /lib -> usr/lib, as on the machine (libc.so is a linker script with /lib paths)
    [ -e "$SR$MLIB/ld-linux.so.2" ] && ln -sfn "${MLIB##*/}/ld-linux.so.2" "$SR/usr/lib/ld-linux.so.2"
    mkdir -p "$SR$GCCDIR"; rsync -a --include='*.o' --include='libgcc*.a' --include='libgcc_s*' --exclude='*' "$HOST:$GCCDIR/" "$SR$GCCDIR/"
    case "$P_arch" in i686) CCFLAG=-m32;; *) CCFLAG="";; esac
    LINKER="$SCRATCH/cc-$P_arch.sh"
    printf '#!/bin/bash\nexec gcc %s --sysroot=%s -B%s -B%s -L%s -L%s "$@"\n' "$CCFLAG" "$SR" "$SR$GCCDIR" "$SR$MLIB" "$SR$GCCDIR" "$SR$MLIB" >"$LINKER"
    chmod +x "$LINKER"
    LV="CARGO_TARGET_$(echo "$TARGET" | tr 'a-z-' 'A-Z_')_LINKER"; export "$LV=$LINKER"
  fi
  (cd "$HERE" && cargo build --release -j 2 --target "$TARGET" -p oxiscript-native-host -p oxiscript-perf)
  # w2c2 sources, pinned and licence-checked by fetch.sh (HERE, with network). The machine builds its own translator.
  W2="$SCRATCH/w2c2-src"; JOBS=2 "$HERE/scripts/w2c2/fetch.sh" "$W2" >/dev/null
fi
TD="$CARGO_TARGET_DIR/$TARGET/release"
[ -x "$TD/oxiperf" ] && [ -f "$TD/liboxiscript_native_host.a" ] || { echo "build output missing in $TD" >&2; exit 1; }

# --- bundle: binary, host lib, repo data the harness reads at run time, w2c2 sources, the run script ---------------------
"${SSH[@]}" "mkdir -p $REMOTE_BUNDLE/repo/bench/oxiperf $REMOTE_BUNDLE/repo/std-preview $REMOTE_BUNDLE/w2c2-src $REMOTE_RUNS"
rsync -a "$TD/oxiperf" "$TD/liboxiscript_native_host.a" "$HOST:oxiperf-bundle/"
rsync -a --delete --exclude='results/' --exclude='upstream/' --exclude='*.md' "$HERE/bench/oxiperf/" "$HOST:oxiperf-bundle/repo/bench/oxiperf/"
rsync -a --delete "$HERE/std-preview/" "$HOST:oxiperf-bundle/repo/std-preview/"
# run-on-host.sh reads the workload list from the source file (as the CI workflow does)
"${SSH[@]}" "mkdir -p $REMOTE_BUNDLE/repo/oxiscript/oxiscript-perf/src"
rsync -a "$HERE/oxiscript/oxiscript-perf/src/workloads.rs" "$HOST:oxiperf-bundle/repo/oxiscript/oxiscript-perf/src/"
rsync -a --delete --exclude='*.o' --exclude='w2c2/w2c2' "$SCRATCH/w2c2-src/" "$HOST:oxiperf-bundle/w2c2-src/"
"${SSH[@]}" "make -C $REMOTE_BUNDLE/w2c2-src/w2c2 -j1 >/dev/null 2>&1 && test -x $REMOTE_BUNDLE/w2c2-src/w2c2/w2c2 && echo 'w2c2 built on the machine'"

# --- start (detached; survives this session) --------------------------------------------------------------------------
[ "$SMOKE" = 1 ] && RUN_ID="smoke-$RUN_ID"
"${SSH[@]}" "mkdir -p $REMOTE_RUNS/$RUN_ID && cd $REMOTE_BUNDLE && \
  ENGINES='$ENGINES' OPT_LEVELS='$OPTS' INVOCATIONS=$INV ITERS=$ITERS WARMUP=$WARM HEAVY_INVOCATIONS=$HINV HEAVY_ITERS=$HITERS HEAVY_WARMUP=$HWARM \
  WORKLOADS_ONLY='${OV[only]:-}' CC_FLAGS='$P_cc_flags' WORKLOADS_SKIP='$P_skip_workloads' TASKSET_CPU='$P_taskset_cpu' CHILD_TIMEOUT_MS=$P_child_timeout_ms \
  nohup bash repo/bench/oxiperf/remote/run-on-host.sh . $REMOTE_RUNS/$RUN_ID >$REMOTE_RUNS/$RUN_ID.nohup 2>&1 </dev/null &"
echo "started run $RUN_ID on the machine (profile $PROFILE: $INV x $ITERS, heavy $HINV x $HITERS, opt $OPTS, engines $ENGINES)"
echo "status:  scripts/oxiperf-remote.sh <ssh-host> --status"
echo "collect: scripts/oxiperf-remote.sh <ssh-host> --collect"
