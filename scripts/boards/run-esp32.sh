#!/usr/bin/env bash
# ESP32-S3 simulation: OxiScript program -> `oxi-native build --target micro` (w2c2 C + C host + ESP-IDF app) ->
# Espressif's QEMU (machine esp32s3, 8 MB octal PSRAM) -> transcript & exit code, diffed with the reference on PC.
#
#   scripts/boards/run-esp32.sh hello                         plain ESP-IDF hello_world in QEMU (checks the tool chain)
#   scripts/boards/run-esp32.sh suite                         smoke + OxiPerf workloads + micro target feature tests (state, log, spin, stack, mem)
#   scripts/boards/run-esp32.sh prog FILE.(oxs|wasm) [--timeout-ms N] [--allow-board-diff] [--call NAME [i32:N ...]]...
#
# Needs scripts/boards/fetch-tools.sh esp and armv6 (for the w2c2 translator), TMPDIR (never /tmp) and a roomy CARGO_TARGET_DIR.
set -euo pipefail
ulimit -c 0
. "$(dirname "${BASH_SOURCE[0]}")/esp-env.sh"
: "${TMPDIR:?set TMPDIR (never /tmp)}"
cd "$REPO_ROOT"
WORK="$TMPDIR/oxi-esp32"; mkdir -p "$WORK"
TD="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
QEMU_TIMEOUT="${OXI_ESP_QEMU_TIMEOUT:-90}"

idf_env() { . "$IDF_PATH/export.sh" >/dev/null 2>&1; }

run_qemu() { # build dir, sentinel (regex), [exact]; prints the serial output
  local b="$1" sentinel="$2" exact="${3:-0}" out="$WORK/qemu.out"
  ( cd "$b/build" && python -m esptool --chip esp32s3 merge_bin --fill-flash-size 4MB -o "$b/flash.bin" @flash_args >/dev/null )
  : > "$out"
  timeout -k 2 "$QEMU_TIMEOUT" "$ESP_QEMU_BIN/qemu-system-xtensa" -nographic -machine esp32s3 -m 8M \
    -drive file="$b/flash.bin",if=mtd,format=raw -global driver=ssi_psram,property=is_octal,value=true \
    -serial file:"$out" -monitor none >/dev/null 2>&1 &
  local q=$!
  for _ in $(seq 1 "$QEMU_TIMEOUT"); do
    if [ "$exact" -eq 1 ]; then
      awk -v s="$sentinel" '{ sub(/\r$/, ""); if ($0 == s) { f=1; exit 0 } } END { exit !f }' "$out" 2>/dev/null && break
    else
      grep -q "$sentinel" "$out" 2>/dev/null && break
    fi
    sleep 1
  done
  kill "$q" 2>/dev/null || true; wait "$q" 2>/dev/null || true
  cat "$out"
}

case "${1:-}" in
  hello)
    idf_env
    B="$WORK/hello"; mkdir -p "$B"; cp -r "$IDF_PATH/examples/get-started/hello_world/." "$B/"
    cp "$HERE_BOARDS/esp32s3/sdkconfig.defaults" "$B/sdkconfig.defaults"
    ( cd "$B" && idf.py set-target esp32s3 >/dev/null && idf.py build >/dev/null )
    run_qemu "$B" "Restarting in" | grep -E "Hello world|chip with|Minimum free|ESP-IDF:" ;;
  prog)
    shift; F="${1:?usage: run-esp32.sh prog FILE.(oxs|wasm) [--timeout-ms N] [--allow-board-diff] [--call NAME args...]...}"; shift
    timeout_ms=""
    allow_board_diff=0
    call_args=()
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --timeout-ms)
          shift; timeout_ms="${1:?--timeout-ms needs N}"; shift ;;
        --allow-board-diff)
          allow_board_diff=1; shift ;;
        *)
          call_args+=("$1"); shift ;;
      esac
    done

    cargo build --release -p oxiscript-native --bin oxi-native >/dev/null
    cargo build --release -p oxiscript-native-host >/dev/null
    export OXI_NATIVE_HOST_LIB="$TD/release/liboxiscript_native_host.a"
    export OXI_W2C2_SRC="$W2C2_SRC"

    TIMEOUT_ARGS=()
    if [ -n "$timeout_ms" ]; then
      TIMEOUT_ARGS+=(--timeout-ms "$timeout_ms")
    fi

    # PC reference (x86 native)
    pc_rc=0
    "$TD/release/oxi-native" run "$F" "${TIMEOUT_ARGS[@]}" "${call_args[@]}" 2>"$WORK/pc_stderr.txt" >"$WORK/reference.txt" || pc_rc=$?
    if [ "$pc_rc" -eq 0 ] && [ -z "$timeout_ms" ]; then
      "$TD/release/oxi-native" run "$F" --fuel-mode on --fuel 50000000 "${call_args[@]}" --diff 2>&1 | tail -1
    else
      echo "oxi-native: PC reference exited $pc_rc ($(head -n 1 "$WORK/pc_stderr.txt" | tr -d '\n'))"
    fi

    # Build ESP-IDF application directly via `oxi-native build --target micro`
    B="$WORK/app"
    "$TD/release/oxi-native" build "$F" --target micro -o "$B" "${TIMEOUT_ARGS[@]}" >/dev/null

    # Optional test-harness --call script (omitted when no --call args are passed)
    if [ "${#call_args[@]}" -gt 0 ]; then
      python3 -I "$HERE_BOARDS/esp32s3/script_h.py" "$B/main/oxi_test_calls.c" "${call_args[@]}"
    fi

    idf_env
    # First build sets target; subsequent builds reconfigure so CMake file(GLOB ...) picks up split/test files cleanly.
    if [ ! -f "$B/build/CMakeCache.txt" ]; then
      ( cd "$B" && rm -rf build && idf.py set-target esp32s3 >"$WORK/idf.log" 2>&1 && idf.py build >>"$WORK/idf.log" 2>&1 ) || { tail -n 30 "$WORK/idf.log"; exit 1; }
    else
      ( cd "$B" && idf.py reconfigure >"$WORK/idf.log" 2>&1 && idf.py build >>"$WORK/idf.log" 2>&1 ) || { tail -n 30 "$WORK/idf.log"; exit 1; }
    fi
    tail -3 "$WORK/idf.log"
    app_bin_bytes=$(stat -c%s "$B/build/oxi_esp32s3.bin")
    echo "oxiesp-size: app_bin_bytes=$app_bin_bytes"
    ( cd "$B" && idf.py size 2>/dev/null | grep -E "Total image size|Used static|DRAM|IRAM|Flash Code|Flash Data" || true )

    run_qemu "$B" "OXI-ESP-DONE" 1 > "$WORK/serial.txt" || true
    if ! awk -v s="OXI-ESP-DONE" '{ sub(/\r$/, ""); if ($0 == s) { f=1; exit 0 } } END { exit !f }' "$WORK/serial.txt"; then
      echo "ERROR: QEMU did not reach OXI-ESP-DONE (panic, reboot, or hang)"
      tail -n 40 "$WORK/serial.txt"
      exit 1
    fi
    (tr -d '\r' < "$WORK/serial.txt" | sed -n '/^OXI-ESP-BEGIN$/,/^OXI-ESP-DONE$/p' | grep -vE "^OXI-ESP-(BEGIN|DONE)$|^oxiesp:" || true) > "$WORK/esp.txt"
    grep "^oxiesp:" "$WORK/serial.txt" || true
    esp_rc=$(tr -d '\r' < "$WORK/serial.txt" | sed -n 's/^oxiesp: exit=\([0-9]*\)$/\1/p' | tail -1)
    esp_rc="${esp_rc:-0}"

    if [ "$allow_board_diff" -eq 1 ]; then
      echo "ESP32-S3 (QEMU) board-specific run finished (pc_rc=$pc_rc, esp_rc=$esp_rc)"
    else
      if [ "$esp_rc" != "$pc_rc" ]; then
        echo "EXIT CODE MISMATCH: PC=$pc_rc, ESP32-S3=$esp_rc"
        exit 1
      fi
      if diff "$WORK/reference.txt" "$WORK/esp.txt" >/dev/null; then
        echo "ESP32-S3 (QEMU) transcript IDENTICAL to the reference ($(wc -l < "$WORK/esp.txt") lines, exit=$esp_rc)"
      else
        echo "DIFFERENT:"
        diff "$WORK/reference.txt" "$WORK/esp.txt" | head -20
        exit 1
      fi
    fi ;;
  suite)
    S="$HERE_BOARDS/programs/board_smoke.oxs"; fail=0
    # a trap ends a run, so every trapping call gets its own run
    "$0" prog "$S" --call fibo i32:20 --call divide i32:7 i32:2 --call cycle i32:100 --call words i32:50 --call sorted i32:200 --call wrapAdd i32:2147483647 i32:1 \
      --call sumDiff f64:0x4341c37937e08000 f64:0x3ff0000000000000 --call third i32:10 || fail=1
    "$0" prog "$S" --call divide i32:1 i32:0 || fail=1
    "$0" prog "$S" --call at i32:5 || fail=1
    "$0" prog "$S" --call checkedAdd i32:2147483647 i32:1 || fail=1
    "$0" prog "$S" --call mulDiv f64:0x7fe1ccf385ebc8a0 f64:0x4024000000000000 || fail=1
    for w in "awfy_mandelbrot 50" "awfy_sieve 10" "sort 500" "tree 6" "matmul 12" "map_set 200" "string_template 100" "json_tokenize 50"; do
      set -- $w; echo "== $1"; "$0" prog "$REPO_ROOT/bench/oxiperf/suites/$1/main.oxs" --call run "i32:$2" || fail=1
    done
    echo "== state_smoke"
    "$0" prog "$HERE_BOARDS/programs/state_smoke.oxs" || fail=1
    echo "== log_smoke"
    "$0" prog "$HERE_BOARDS/programs/log_smoke.oxs" || fail=1
    echo "== spin_loop"
    "$0" prog "$HERE_BOARDS/programs/spin_loop.oxs" --timeout-ms 500 || fail=1
    echo "== stack_overflow"
    "$0" prog "$HERE_BOARDS/programs/stack_overflow.oxs" || fail=1
    echo "== too_much_memory"
    "$0" prog "$HERE_BOARDS/programs/too_much_memory.oxs" || fail=1
    echo "== too_much_memory_board"
    "$0" prog "$HERE_BOARDS/programs/too_much_memory_board.oxs" --allow-board-diff || fail=1
    echo "== oom_grow"
    "$0" prog "$HERE_BOARDS/programs/oom_grow.oxs" || fail=1
    exit $fail ;;
  *) sed -n '2,14p' "$0"; exit 2;;
esac
