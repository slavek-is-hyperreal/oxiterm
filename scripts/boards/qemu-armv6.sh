#!/usr/bin/env bash
# Runner for OXI_NATIVE_RUNNER: user-mode QEMU emulating an ARM1176 (Raspberry Pi 1). Correctness only; timing is meaningless.
# usage: qemu-armv6.sh EXE [driver arguments...]
set -euo pipefail
. "$(dirname "$0")/lib.sh"
exec "$QEMU_ARM" -cpu arm1176 -L "$ARMV6_SYSROOT" "$@"
