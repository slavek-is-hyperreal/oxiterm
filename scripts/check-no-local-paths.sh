#!/usr/bin/env bash
# Fails when a tracked file names a path of the owner's machine (pool names, home directory).
# Owner 2026-12-01: local paths must not be published. Use $SCRATCH, $PLAYWRIGHT_CORE, <repo> or os.tmpdir().
set -euo pipefail
cd "$(dirname "$0")/.."
pat='/vectorlegis_ssd_pool|/home/slavekm|/my_data/'
if git grep -nE "$pat" -- . ':!*.lock' ':!scripts/check-no-local-paths.sh'; then
  echo "error: local machine paths in tracked files (see above)" >&2
  exit 1
fi
echo "no local paths: ok"
