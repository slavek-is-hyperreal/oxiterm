#!/usr/bin/env bash
# C compiler wrapper for the Raspberry Pi 1 (BCM2835, ARM1176JZF-S: ARMv6K, VFPv2, hard float, glibc).
# Used as OXI_CC / the Rust linker by scripts/boards/run-armv6.sh. Needs the Bootlin toolchain from fetch-tools.sh.
set -euo pipefail
. "$(dirname "$0")/lib.sh"
exec "$ARMV6_GCC" -march=armv6zk -mfpu=vfp -mfloat-abi=hard "$@"
