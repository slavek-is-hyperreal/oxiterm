#!/usr/bin/env bash
# ESP32-S3 simulation: OxiScript program -> wasm -> w2c2 C (oxi-native emit-c) -> ESP-IDF app with a log-only host shim ->
# Espressif's QEMU (machine esp32s3, 8 MB octal PSRAM) -> transcript, diffed with the reference transcript of the same program on
# the build machine (oxi-native run, itself checked against wasmi by --diff). Not in CI.
#
#   scripts/boards/run-esp32.sh hello                         plain ESP-IDF hello_world in QEMU (checks the tool chain)
#   scripts/boards/run-esp32.sh prog FILE.oxs [--call NAME [i32:N ...]]...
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

run_qemu() { # build dir, sentinel; prints the serial output
  local b="$1" sentinel="$2" out="$WORK/qemu.out"
  ( cd "$b/build" && python -m esptool --chip esp32s3 merge_bin --fill-flash-size 4MB -o "$b/flash.bin" @flash_args >/dev/null )
  : > "$out"
  timeout -k 2 "$QEMU_TIMEOUT" "$ESP_QEMU_BIN/qemu-system-xtensa" -nographic -machine esp32s3 -m 8M \
    -drive file="$b/flash.bin",if=mtd,format=raw -global driver=ssi_psram,property=is_octal,value=true \
    -serial file:"$out" -monitor none >/dev/null 2>&1 &
  local q=$!
  for _ in $(seq 1 "$QEMU_TIMEOUT"); do grep -q "$sentinel" "$out" 2>/dev/null && break; sleep 1; done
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
    shift; F="${1:?usage: run-esp32.sh prog FILE.oxs [--call NAME args...]...}"; shift
    cargo build --release -p oxiscript-native --bin oxi-native >/dev/null
    cargo build --release -p oxiscript-native-host >/dev/null
    export OXI_NATIVE_HOST_LIB="$TD/release/liboxiscript_native_host.a"
    export OXI_W2C2_SRC="$W2C2_SRC"
    # the reference: the same program as a host executable (x86), whose transcript oxi-native run --diff proved equal to wasmi
    "$TD/release/oxi-native" run "$F" "$@" --diff 2>&1 | tail -1
    "$TD/release/oxi-native" run "$F" "$@" 2>/dev/null > "$WORK/reference.txt"
    G="$WORK/gen"; mkdir -p "$G"
    "$TD/release/oxi-native" emit-c "$F" -o "$G" >/dev/null
    python3 -I "$HERE_BOARDS/esp32s3/script_h.py" "$WORK/script.h" "$@"
    B="$WORK/app"; mkdir -p "$B/main"; cp "$HERE_BOARDS/esp32s3/CMakeLists.txt" "$HERE_BOARDS/esp32s3/sdkconfig.defaults" "$B/"; cp "$HERE_BOARDS"/esp32s3/main/* "$B/main/"
    cp "$WORK/script.h" "$B/main/script.h"
    idf_env
    export OXI_GEN_DIR="$G" OXI_W2C2_SRC
    ( cd "$B" && idf.py set-target esp32s3 >/dev/null 2>&1 && idf.py build 2>&1 | tail -3 )
    run_qemu "$B" "OXI-ESP-DONE" > "$WORK/serial.txt" || true
    tr -d '\r' < "$WORK/serial.txt" | sed -n '/^OXI-ESP-BEGIN/,/^OXI-ESP-DONE/p' | grep -vE "^OXI-ESP-(BEGIN|DONE)$|^oxiesp:" > "$WORK/esp.txt"
    grep "^oxiesp:" "$WORK/serial.txt" || true
    if diff "$WORK/reference.txt" "$WORK/esp.txt" >/dev/null; then echo "ESP32-S3 (QEMU) transcript IDENTICAL to the reference ($(wc -l < "$WORK/esp.txt") lines)"; else echo "DIFFERENT:"; diff "$WORK/reference.txt" "$WORK/esp.txt" | head -20; exit 1; fi ;;
  *) sed -n '2,9p' "$0"; exit 2;;
esac
