#!/usr/bin/env bash
# Fetch the third-party board-simulation tools (never vendored: P-11, owner 2026-12-09). Everything goes under
# $OXI_BOARDS_TOOLS (default ~/.cache/oxiscript/boards); nothing is installed system-wide, nothing needs root.
#
#   scripts/boards/fetch-tools.sh armv6     Raspberry Pi 1: Bootlin armv6 glibc toolchain, qemu-user (Debian .deb, extracted), w2c2
#   scripts/boards/fetch-tools.sh esp       ESP-IDF (pinned tag + commit), its Xtensa toolchain, Espressif's QEMU fork
#   scripts/boards/fetch-tools.sh all
#
# Every archive is checked against a pinned SHA-256 before it is unpacked. Licences: GCC/binutils/glibc (GPL/LGPL, Bootlin build),
# QEMU (GPL-2.0), ESP-IDF (Apache-2.0), w2c2 (MIT). The tools are used as separate programs and never linked into or shipped with
# OxiScript; none of their code is in this repository.
set -euo pipefail
ulimit -c 0
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
DL="$BOARDS_TOOLS/dl"; mkdir -p "$DL"

BOOTLIN_NAME="armv6-eabihf--glibc--stable-2026.08-1"
BOOTLIN_URL="https://toolchains.bootlin.com/downloads/releases/toolchains/armv6-eabihf/tarballs/$BOOTLIN_NAME.tar.xz"
BOOTLIN_SHA256="b766622e0338afac3cc1ce000f717231b2ea9902544e27ee973be79b79caa814"   # also published next to the tarball (.sha256)
# Debian 12 (bookworm) still ships truly static qemu-user binaries (trixie moved them into the dynamic qemu-user package).
QEMU_USER_DEB="qemu-user-static_7.2+dfsg-7+deb12u18+b3_amd64.deb"
QEMU_USER_SHA256="c3e3ba2bd87f8c5b9a5da5ef21b5a3b82d7c63b89dd448d9ddaa4eabc5b6e402"   # equals the SHA256 field of the bookworm Packages index
# The Debian pool drops a point release once a newer one lands; snapshot.debian.org keeps it. Same hash either way.
QEMU_USER_URLS=("https://deb.debian.org/debian/pool/main/q/qemu/$QEMU_USER_DEB"
                "https://snapshot.debian.org/archive/debian/20261201T000000Z/pool/main/q/qemu/$QEMU_USER_DEB")

ESP_IDF_TAG="v5.5.6"
ESP_IDF_COMMIT="880a203ae603d08a94d06aa01e0d6761958e5e9e"
ESP_QEMU_TAG="esp-develop-9.2.2-20261109"
ESP_QEMU_ASSET="qemu-xtensa-softmmu-esp_develop_9.2.2_20261109-x86_64-linux-gnu.tar.xz"
ESP_QEMU_SHA256="fbc3bffa9fa71192847969a627a584aabe2e86d85bed4902a096ff06c2b8a815"

fetch() { # url sha256 file
  local url="$1" sha="$2" f="$DL/$3"
  if [ -f "$f" ] && [ "$(sha256sum "$f" | cut -d' ' -f1)" = "$sha" ]; then return 0; fi
  curl -fsSL --retry 3 -o "$f.part" "$url"
  [ "$(sha256sum "$f.part" | cut -d' ' -f1)" = "$sha" ] || { echo "SHA-256 mismatch for $url" >&2; rm -f "$f.part"; return 1; }
  mv "$f.part" "$f"
}

do_armv6() {
  fetch "$BOOTLIN_URL" "$BOOTLIN_SHA256" "$BOOTLIN_NAME.tar.xz"
  if [ ! -x "$ARMV6_GCC" ]; then mkdir -p "$BOARDS_TOOLS/armv6-toolchain"; tar -xf "$DL/$BOOTLIN_NAME.tar.xz" -C "$BOARDS_TOOLS/armv6-toolchain"; fi
  local ok=0 u
  for u in "${QEMU_USER_URLS[@]}"; do
    if fetch "$u" "$QEMU_USER_SHA256" "$QEMU_USER_DEB"; then ok=1; break; fi
  done
  [ "$ok" = 1 ] || { echo "cannot fetch $QEMU_USER_DEB with the pinned hash" >&2; exit 1; }
  if [ ! -x "$QEMU_ARM" ]; then mkdir -p "$BOARDS_TOOLS/qemu-user"; dpkg-deb -x "$DL/$QEMU_USER_DEB" "$BOARDS_TOOLS/qemu-user"; fi
  "$REPO_ROOT/scripts/w2c2/fetch.sh" "$W2C2_SRC"
  "$ARMV6_GCC" --version | head -1; "$QEMU_ARM" --version | head -1
}

do_esp() {
  mkdir -p "$ESP_TOOLS" "$BOARDS_TOOLS/pip-cache" "$BOARDS_TOOLS/home"
  if [ ! -d "$ESP_IDF_DIR/.git" ]; then
    git -c core.hooksPath=/dev/null -c advice.detachedHead=false clone --quiet --depth 1 --branch "$ESP_IDF_TAG" --shallow-submodules --recurse-submodules --jobs 4 https://github.com/espressif/esp-idf "$ESP_IDF_DIR"
  fi
  [ "$(git -C "$ESP_IDF_DIR" rev-parse HEAD)" = "$ESP_IDF_COMMIT" ] || { echo "ESP-IDF HEAD is not the pinned commit" >&2; exit 1; }
  fetch "https://github.com/espressif/qemu/releases/download/$ESP_QEMU_TAG/$ESP_QEMU_ASSET" "$ESP_QEMU_SHA256" "$ESP_QEMU_ASSET"
  if [ ! -x "$ESP_QEMU_DIR/qemu/bin/qemu-system-xtensa" ]; then mkdir -p "$ESP_QEMU_DIR"; tar -xf "$DL/$ESP_QEMU_ASSET" -C "$ESP_QEMU_DIR"; fi
  # ESP-IDF's own installer downloads the Xtensa compiler (checked against the hashes in its tools.json) into IDF_TOOLS_PATH.
  ( . "$HERE_BOARDS/esp-env.sh"
    python3 "$ESP_IDF_DIR/tools/idf_tools.py" install --targets esp32s3 2>&1 | tail -5
    python3 "$ESP_IDF_DIR/tools/idf_tools.py" install-python-env 2>&1 | tail -3 )
}

case "${1:-}" in
  armv6) do_armv6;;
  esp) do_esp;;
  all) do_armv6; do_esp;;
  *) sed -n '2,8p' "$0"; exit 2;;
esac
echo "tools under $BOARDS_TOOLS: $(du -sh "$BOARDS_TOOLS" | cut -f1)"
