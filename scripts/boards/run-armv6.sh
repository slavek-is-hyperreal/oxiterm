#!/usr/bin/env bash
# Raspberry Pi 1 (ARMv6, armhf) simulation: cross-build OxiScript natively (w2c2 + the Bootlin armv6 gcc + the Rust host
# staticlib for arm-unknown-linux-gnueabihf) and run the result in user-mode QEMU (-cpu arm1176), comparing every transcript with
# the wasmi reference. Correctness only: QEMU-user timing means nothing. Not run in CI (yet).
#
#   scripts/boards/run-armv6.sh suite                    the native differential suite (tests/differential.rs) through QEMU, ~10 min
#   scripts/boards/run-armv6.sh prog FILE.oxs [--call NAME [i32:N ...]]...    one program: build for ARMv6, run, diff against wasmi
#
# Needs: scripts/boards/fetch-tools.sh armv6, `rustup target add arm-unknown-linux-gnueabihf`, a host cargo toolchain.
# Set CARGO_TARGET_DIR and TMPDIR to somewhere roomy (the native cache lives under TMPDIR).
set -euo pipefail
ulimit -c 0
. "$(dirname "${BASH_SOURCE[0]}")/armv6-env.sh"
cd "$REPO_ROOT"
for f in "$ARMV6_GCC" "$QEMU_ARM" "$W2C2_SRC/w2c2/w2c2"; do [ -x "$f" ] || { echo "missing $f: run scripts/boards/fetch-tools.sh armv6" >&2; exit 1; }; done
rustup target list --installed | grep -qx arm-unknown-linux-gnueabihf || { echo "run: rustup target add arm-unknown-linux-gnueabihf" >&2; exit 1; }

echo "== host staticlib for arm-unknown-linux-gnueabihf"
cargo build --release -p oxiscript-native-host --target arm-unknown-linux-gnueabihf
cargo build --release -p oxiscript-native --bin oxi-native
TD="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"

case "${1:-}" in
  suite)
    export OXI_REQUIRE_W2C2=1
    # Everything but the wall-clock test, with a generous timeout scale (QEMU is 5-30x slower than the real board).
    cargo test --release -p oxiscript-native --test differential -- --test-threads=2 --nocapture --skip runaway
    # The runaway test asserts "the 500 ms timer stops a spin loop in under 10 s": the scale must stay below 20.
    OXI_NATIVE_TIMEOUT_SCALE=4 cargo test --release -p oxiscript-native --test differential runaway
    ;;
  prog)
    shift
    f="${1:?usage: run-armv6.sh prog FILE.oxs [--call NAME [i32:N ...]]...}"; shift
    out="$("$TD/release/oxi-native" build "$f" -o "${TMPDIR:?set TMPDIR (never /tmp)}/oxi-armv6-exe" 2>/dev/null | tail -1)"
    readelf -h "$out" | grep -E "Machine|Class" ; readelf -A "$out" | grep -E "CPU_arch|FP_arch"
    "$TD/release/oxi-native" run "$f" "$@" --diff
    ;;
  *) sed -n '2,10p' "$0"; exit 2;;
esac
