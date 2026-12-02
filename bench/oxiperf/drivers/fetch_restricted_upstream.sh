#!/bin/bash
# Downloads the AWFY JavaScript files whose licence is not verified (richards.js, deltablue.js) from the
# pinned upstream commit into their suites' upstream/ directories (git-ignored, never committed), and checks
# their SHA-256. Run before an OxiPerf run that includes awfy_richards or awfy_deltablue (the workflow does).
set -euo pipefail
PIN=f35aed0a61171594804a44efe9d75f1f35360700
BASE="https://raw.githubusercontent.com/smarr/are-we-fast-yet/$PIN/benchmarks/JavaScript"
SUITES="$(cd "$(dirname "$0")/../suites" && pwd)"

fetch() { # suite file sha256
  local dir="$SUITES/awfy_$1/upstream"
  mkdir -p "$dir"
  curl -fsSL --retry 3 -o "$dir/$2" "$BASE/$2"
  echo "$3  $dir/$2" | sha256sum -c - >/dev/null || { echo "checksum mismatch: $2" >&2; exit 1; }
}

fetch richards richards.js abdd85fcae5f29071fea709ddf3460eaf892e6f5547599ea3c0ed4dd83f64dad
fetch richards benchmark.js 78f9885e38de580aac46dbdb65e78be4ac0974d7e2d2807dca8f77faae43eca7
fetch deltablue deltablue.js dd7401169151bb9f2dc54638334ae5f5ee0255061bb33fa8c505a92c7a3d37c5
fetch deltablue benchmark.js 78f9885e38de580aac46dbdb65e78be4ac0974d7e2d2807dca8f77faae43eca7
fetch deltablue som.js 0bafab9b216476b3ea13735b96ca8302015c35c04ad2119cd48d8a4b4c47212c
echo "fetched richards and deltablue upstream files at $PIN"
