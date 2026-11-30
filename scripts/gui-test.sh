#!/usr/bin/env bash
# Runs the oxiterm-gui window tests (roadmap 5.3 / 5.4).
#
#   scripts/gui-test.sh                 under Xvfb with Mesa lavapipe (what CI does; never touches a real display)
#   scripts/gui-test.sh --real-display  on the CURRENT X display with the real GPU (owner's consent only;
#                                       windowed, never fullscreen, every window is closed when the run ends)
#
# Extra arguments are passed to `cargo test` after `--`.
set -euo pipefail
cd "$(dirname "$0")/.."
ulimit -c 0

mode=xvfb
if [ "${1:-}" = "--real-display" ]; then mode=real; shift; fi

: "${CARGO_BUILD_JOBS:=2}"
export CARGO_BUILD_JOBS
export OXI_GUI_WINDOW_TESTS=1
export WINIT_UNIX_BACKEND=x11
unset WAYLAND_DISPLAY WAYLAND_SOCKET

run() { cargo test -p oxiterm-gui --test window -- --test-threads=1 --nocapture "$@"; }

if [ "$mode" = xvfb ]; then
  icd=$(ls /usr/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -n 1)
  [ -n "$icd" ] || { echo "lavapipe ICD not found (apt install mesa-vulkan-drivers)"; exit 1; }
  export VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd" WGPU_BACKEND=vulkan
  exec xvfb-run -a -s "-screen 0 1280x800x24" bash -c "$(declare -f run); run \"\$@\"" _ "$@"
else
  : "${DISPLAY:?--real-display needs DISPLAY}"
  export WGPU_BACKEND=vulkan
  run "$@"
fi
