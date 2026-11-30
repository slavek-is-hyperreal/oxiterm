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
# Pinned: bc3fd9ac23ea176555e2530503fffed13de48228 (merge of PR #203, 2026-11-10), licence MIT,
# Copyright (c) 2021 Bastian Mueller. To move the pin, change PIN here and in
# docs/stages/8.2b/implementation-slice1.md, then re-run the differential tests.
set -euo pipefail

PIN="bc3fd9ac23ea176555e2530503fffed13de48228"
URL="https://github.com/turbolent/w2c2"
DEST="${1:-${XDG_CACHE_HOME:-$HOME/.cache}/oxiscript/w2c2-src}"

if [ ! -d "$DEST/.git" ]; then
  mkdir -p "$(dirname "$DEST")"
  git clone --quiet "$URL" "$DEST"
fi
git -C "$DEST" fetch --quiet origin "$PIN" 2>/dev/null || true
git -C "$DEST" checkout --quiet "$PIN"

# Licence gate: refuse anything that is not the MIT text we reviewed.
if ! head -3 "$DEST/LICENSE" | grep -q "Copyright (c) 2021 Bastian Mueller" \
   || ! grep -q "Permission is hereby granted, free of charge" "$DEST/LICENSE" \
   || ! grep -q "THE SOFTWARE IS PROVIDED \"AS IS\"" "$DEST/LICENSE"; then
  echo "w2c2 LICENSE is not the MIT text reviewed for this pin: stop and re-check the licence (P-11)" >&2
  exit 1
fi

make -C "$DEST/w2c2" -j"${JOBS:-3}" >/dev/null
test -x "$DEST/w2c2/w2c2"
echo "w2c2 $PIN built: $DEST/w2c2/w2c2"
echo "export OXI_W2C2_SRC=$DEST"
