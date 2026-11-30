#!/usr/bin/env bash
# Runs the oxiterm-gui window tests (roadmap 5.3 / 5.4).
#
#   scripts/gui-test.sh   under Xvfb with Mesa lavapipe (what CI does; never touches a real display)
#
# Extra arguments are passed to `cargo test` after `--`.
set -euo pipefail
cd "$(dirname "$0")/.."
ulimit -c 0

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" OXI_GUI_WINDOW_TESTS=1 OXI_GUI_XVFB=1 WINIT_UNIX_BACKEND=x11
unset WAYLAND_DISPLAY WAYLAND_SOCKET

# Window tests run ONLY under Xvfb with lavapipe (owner rule 2026-11-30: no window on the real display).
icd=$(ls /usr/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -n 1)
[ -n "$icd" ] || { echo "lavapipe ICD not found (apt install mesa-vulkan-drivers)"; exit 1; }
export VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd" WGPU_BACKEND=vulkan
run() { cargo test -p oxiterm-gui --test window -- --test-threads=1 --nocapture "$@"; }
exec xvfb-run -a -s "-screen 0 1280x800x24" bash -c "$(declare -f run); run \"\$@\"" _ "$@"
