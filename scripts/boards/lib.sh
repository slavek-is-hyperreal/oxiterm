# Shared paths of scripts/boards/*. Sourced, not run.
#   OXI_BOARDS_TOOLS   where fetch-tools.sh puts the third-party tools (default ~/.cache/oxiscript/boards). Never in the repo.
HERE_BOARDS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$HERE_BOARDS/../.." && pwd)"
BOARDS_TOOLS="${OXI_BOARDS_TOOLS:-${XDG_CACHE_HOME:-$HOME/.cache}/oxiscript/boards}"
ARMV6_TC="$BOARDS_TOOLS/armv6-toolchain/armv6-eabihf--glibc--stable-2026.08-1"
ARMV6_GCC="$ARMV6_TC/bin/arm-buildroot-linux-gnueabihf-gcc"
ARMV6_SYSROOT="$ARMV6_TC/arm-buildroot-linux-gnueabihf/sysroot"
QEMU_ARM="$BOARDS_TOOLS/qemu-user/usr/bin/qemu-arm-static"
W2C2_SRC="$BOARDS_TOOLS/w2c2-src"
ESP_IDF_DIR="$BOARDS_TOOLS/esp-idf"
ESP_TOOLS="$BOARDS_TOOLS/idf-tools"
ESP_QEMU_DIR="$BOARDS_TOOLS/qemu-esp"
