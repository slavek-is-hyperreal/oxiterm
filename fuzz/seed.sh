#!/usr/bin/env bash
# Fills one seed directory per fuzz target from files tracked in git (stage 8.Fuzz). Plain `cp`, so
# binary files are never text-processed. Usage: fuzz/seed.sh <seed-root> [target...]
# libFuzzer reads the seed directory read-only (it is passed after the writable corpus directory).
set -euo pipefail
root=${1:?usage: seed.sh <seed-root> [target...]}
shift || true
cd "$(git rev-parse --show-toplevel)"
targets=("$@")
if [ ${#targets[@]} -eq 0 ]; then targets=(oxs_parse oxs_check oxs_manifest ui_wire riv_validate thtml_parse oxir_parse oxir_verify); fi
max=65536 # seeds above this are skipped (the targets run with -max_len)
for t in "${targets[@]}"; do
  case "$t" in
    oxs_parse|oxs_check) pat='\.oxs$' ;;
    oxs_manifest) pat='(^|/)oxi\.toml$' ;;
    thtml_parse) pat='\.thtml$' ;;
    oxir_parse|oxir_verify) pat='\.oxir$' ;;
    riv_validate) pat='\.riv$' ;;
    ui_wire) pat='NONE$' ;; # no files: two handcrafted empty lists below
    *) echo "unknown target $t" >&2; exit 2 ;;
  esac
  dir="$root/$t"
  mkdir -p "$dir"
  n=0
  while IFS= read -r f; do
    [ -f "$f" ] || continue
    sz=$(stat -c %s "$f")
    [ "$sz" -le "$max" ] || [ "$t" = riv_validate ] || continue
    cp "$f" "$dir/$(printf '%05d' "$n")-$(basename "$f")"
    n=$((n + 1))
  done < <(git ls-files | grep -E "$pat" || true)
  if [ "$t" = ui_wire ]; then
    printf '\x02\x00\x00\x00\x00' > "$dir/empty-v2"
    printf '\x03\x00\x00\x00\x00' > "$dir/empty-v3"
    n=2
  fi
  echo "$t: $n seeds"
done
