# Sourced by run-armv6.sh and by hand: the environment that makes oxiscript-native cross-build for the Raspberry Pi 1
# and run the result in user-mode QEMU. Needs fetch-tools.sh first.
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export OXI_W2C2_SRC="$W2C2_SRC"
export OXI_CC="$HERE_BOARDS/arm-cc.sh"
export OXI_NATIVE_RUNNER="$HERE_BOARDS/qemu-armv6.sh"
export OXI_NATIVE_TIMEOUT_SCALE="${OXI_NATIVE_TIMEOUT_SCALE:-20}"
export CARGO_TARGET_ARM_UNKNOWN_LINUX_GNUEABIHF_LINKER="$HERE_BOARDS/arm-cc.sh"
export OXI_NATIVE_HOST_LIB="${CARGO_TARGET_DIR:-$REPO_ROOT/target}/arm-unknown-linux-gnueabihf/release/liboxiscript_native_host.a"
