#!/bin/sh
# Rebuild capsules/calc.wasm from capsules/calc.c. Needs clang with the wasm32 target and wasm-ld (LLVM 15 or newer).
set -eu
cd "$(dirname "$0")"
CLANG="${CLANG:-clang}"
"$CLANG" --target=wasm32 -O2 -nostdlib -ffreestanding -mbulk-memory -Wl,--no-entry -Wl,--export-memory -Wl,--strip-all -o capsules/calc.wasm capsules/calc.c
