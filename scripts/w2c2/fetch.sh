#!/usr/bin/env bash
# Fetch and build w2c2 (https://github.com/turbolent/w2c2, MIT) at the pinned commit.
#
#   scripts/w2c2/fetch.sh [DEST]        DEST defaults to ~/.cache/oxiscript/w2c2-src
#
# w2c2 is NOT vendored into this repository (P-11): it is fetched, checked and built on demand. After
# it succeeds:
#
#   export OXI_W2C2_SRC=DEST             # the checkout; the translator is DEST/w2c2/w2c2
#   cargo build -p oxiscript-native-host # liboxiscript_native_host.a, linked into every native exe
#
# Pinned: bc3fd9ac23ea176555e2530503fffed13de48228 (merge of PR #203, 2026-11-10), tree e3af415..., licence MIT,
# Copyright (c) 2021 Bastian Mueller. To move the pin, change PIN, PIN_TREE and LICENSE_SHA256 here and in
# docs/stages/8.2b/implementation-slice1.md, then re-run the differential tests.
set -euo pipefail

PIN="bc3fd9ac23ea176555e2530503fffed13de48228"
PIN_TREE="e3af4155c48d02f21b390d56a8d4abf6be85d00d"                 # git rev-parse PIN^{tree}
LICENSE_SHA256="79d538f8948781c1085ee6177f215f44ff0bd3f91b5decd8bb47fa6644f86d8f"   # the reviewed MIT text
URL="https://github.com/turbolent/w2c2"
DEST="${1:-${XDG_CACHE_HOME:-$HOME/.cache}/oxiscript/w2c2-src}"

# No hooks of the checkout run; nothing here trusts what is already in DEST.
G=(git -c core.hooksPath=/dev/null -C "$DEST")

if [ ! -d "$DEST/.git" ]; then
  mkdir -p "$(dirname "$DEST")"
  git -c core.hooksPath=/dev/null clone --quiet "$URL" "$DEST"
fi
# A failed fetch is acceptable only when the pinned commit is already here.
if ! "${G[@]}" fetch --quiet origin "$PIN" 2>/dev/null; then
  "${G[@]}" cat-file -e "$PIN^{commit}" 2>/dev/null || { echo "cannot fetch $PIN and it is not in $DEST" >&2; exit 1; }
fi
"${G[@]}" checkout --quiet "$PIN"

# Integrity gates: exact commit, exact tree, no local modification (tracked or untracked), exact LICENSE.
[ "$("${G[@]}" rev-parse HEAD)" = "$PIN" ] || { echo "HEAD is not the pinned commit" >&2; exit 1; }
[ "$("${G[@]}" rev-parse 'HEAD^{tree}')" = "$PIN_TREE" ] || { echo "tree hash differs from the pin" >&2; exit 1; }
if [ -n "$("${G[@]}" status --porcelain)" ]; then
  echo "the w2c2 checkout is modified (git status is not clean): refusing to build it" >&2
  exit 1
fi
if [ "$(sha256sum "$DEST/LICENSE" | cut -d' ' -f1)" != "$LICENSE_SHA256" ]; then
  echo "w2c2 LICENSE is not the MIT text reviewed for this pin: stop and re-check the licence (P-11)" >&2
  exit 1
fi

make -C "$DEST/w2c2" -j"${JOBS:-3}" >/dev/null
test -x "$DEST/w2c2/w2c2"
echo "w2c2 $PIN built: $DEST/w2c2/w2c2"
echo "export OXI_W2C2_SRC=$DEST"
