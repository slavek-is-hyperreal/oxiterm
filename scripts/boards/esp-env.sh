# Sourced: the environment of every ESP-IDF call. Everything stays under $OXI_BOARDS_TOOLS (nothing in ~/.espressif, ~/.cache, /tmp).
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export IDF_PATH="$ESP_IDF_DIR"
export IDF_TOOLS_PATH="$ESP_TOOLS"
export PIP_CACHE_DIR="$BOARDS_TOOLS/pip-cache"
export XDG_CACHE_HOME="$BOARDS_TOOLS/home/cache"
export IDF_CCACHE_ENABLE=0
export ESP_QEMU_BIN="$ESP_QEMU_DIR/qemu/bin"
