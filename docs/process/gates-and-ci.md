# Gates and CI: working rules

Owner decisions collected on 2026-11-30 and 2026-12-01. They apply to the lead and to every agent.

## Where gates run

* The full merge gate runs **only on GitHub** (`.github/workflows/gate.yml`): push the commit to a branch `gate/<name>` (`git push origin HEAD:gate/<name>`) and wait for that run (`gh run watch`). Never run `scripts/oxiscript-gate.sh merge` or `nightly` on the owner's machine: it is a shared 4-core machine and a local gate once ran for five hours on 2026-12-01 with a hung test nobody noticed.
* Locally only quick checks before pushing: the crate you changed (`cargo test -p <crate>`), `scripts/check-no-local-paths.sh`, `sites/build.sh --pages` for site changes.
* Performance measurements (OxiPerf) run only on GitHub runners (`.github/workflows/oxiperf.yml`, branches `perf/<date>`), never locally. Compare rows of one run only: runners differ.

## Branches: dev and main (owner 2026-12-04)

- `dev` holds the current work. Every finished and gated piece of work (agent results, fixes, docs) is merged into `dev` and pushed. Nothing stays only on the local machine.
- `main` holds releases only: what was released and tagged (`oxiscript-v*`, `v*`). It is the default branch, so visitors see the released state.
- A release goes through the branch `test` (owner 2026-12-05, replaces `release/<version>`): (1) merge `dev` into `test` and push; the push runs the release-candidate tests: CI, the full gate (`gate.yml`), OxiPerf (`oxiperf.yml`, plus the test machines of scripts/oxiperf-remote.sh) and the nightly-level fuzzing (`oxiscript-fuzz.yml`, `fuzz-coverage.yml` with the full time). (2) When all are green: one BAD ACTOR round over the whole release (everything since the last tag), Opus before a language or OxiUI version bump. (3) Fixes go to `dev` and back through `test`. (4) When `test` is green and the round is closed: merge `test` into `main`, tag on `main` (the tag starts `sites-deploy.yml`), merge `main` back into `dev`.
- CI (`ci.yml`) runs on pushes to `main` and `dev`. The nightly fuzz workflows check out `dev` on their scheduled runs.
- Site-only release (the sites change faster than the libraries): tag a `dev` commit `sites-v<YYYY.MM.DD>.<n>` after its gate is green. `sites-deploy.yml` builds the pages of that commit with the playground and runner wasm of the last `oxiscript-v*` release (the site never ships an unreleased compiler; course examples are checked against the released compiler), and deploys all three sites after the owner's approval in the `Cloudflare` environment (one click, also from the phone).
- Exception: blog posts (`sites/blog/posts/**`) are committed to `main` directly, because the blog publishes from `main` (the `OxiBlog` environment allows only `main`), and then merged into `dev`.
- Agents branch from `dev` and are merged into `dev`.

## Branch hygiene

* **Local measurements at night only** (owner 2026-12-03). OxiPerf and the GPU measurements normally run on GitHub. Exception: while the owner sleeps (start after 02:00, done by 05:30) they may run on his machine under control: a quiet machine (load average below about 0.5, no builds or agents running, otherwise the night is skipped), runs pinned to cores, warm-up, medians and confidence intervals, load, CPU temperature and governor recorded at start and end (a noisy run is marked unreliable), GPU work headless only (never a window or the display), hard time limits, raw data outside the repository and only the numeric report committed. The same hardware every night makes nights comparable with each other, which GitHub runs are not.
* **An OxiScript release is a full release** (owner 2026-12-03). Tagging `oxiscript-v*` also releases OxiUI: if any `oxiterm-*` crate or the OxiUI site changed since the last `v*` tag, bump the OxiUI version and tag `v*` in the same step; if nothing changed, OxiUI keeps its version. Either way the deploy of an `oxiscript-v*` tag publishes all three sites (OxiScript, OxiUI, home), so the OxiUI site is never left behind (on 2026-12-03 the Rive showcase sat on main for a day because only OxiScript was deployed).
* **Site-only changes get a short gate** (owner 2026-12-03). The gate's `scope` job diffs the branch against `main`: when every changed file is under `sites/`, only the `sites` job (full `sites/build.sh`: wasm bundles, pages, site and course checks) and `licences` (paths, docs, licences) run, minutes instead of 1.5 hours. Anything outside `sites/`, an empty diff or a missing merge base runs the full gate, and the full gate now includes `sites` too. Blog posts need no gate at all: `blog-publish.yml` builds and checks the site itself.
* A `gate/*` or `perf/*` branch exists only to trigger its run. Delete it on GitHub as soon as the run has finished and its result is recorded (`git push origin --delete gate/<name>`); at most one or two are visible at a time.
* Merges use `git merge --no-ff <branch> -m "<message>"`; no message, file or commit text contains a path of the owner's machine (CI: `scripts/check-no-local-paths.sh`).

## Nightly fuzzing

* `.github/workflows/oxiscript-fuzz.yml` runs the nightly level of the OxiScript gate (a fresh `OXI_FUZZ_SEED` per run, see below) split into parallel parts like the merge gate, one run per ref at a time (a newer run cancels the older one). A run that took over three hours in one job on 2026-12-01 was the reason.
* A red nightly is read from its uploaded logs (`gh run download <id>`); the README badge shows the last run only, so after a fix, start a manual run to clear it.

* **Seed convention (one for every randomized test).** Env `OXI_FUZZ_SEED`. Unset (merge gate, local `cargo test`): every generator keeps its fixed default seed, so runs are reproducible and identical to before. Set (nightly: the GitHub run id, also written to the step summary): every generator derives its seed from it mixed with its own test name, so different tests do not share a stream and each night explores new inputs. Range loops (`for seed in 0..n`) add a name-derived offset instead. The manual knobs `BA_SEED`, `OXI_SEED`, `FUZZ_SEED`, `LI_SEED` still override. The helper is `testsupport/fuzz_seed.rs`, included into a test binary with `#[path = "..."] mod fuzz_seed;` (no extra crate); a new generator calls `fuzz_seed::seed("<test name>", <old fixed seed>)` or `fuzz_seed::offset("<test name>")`.
* **Failures print the seed.** When a test that asked for a seed panics, a panic hook prints the effective seed and a line such as `OXI_FUZZ_SEED=<n> cargo test -p <crate> --release --test <t> -- <name>` right after the panic message, so it lands in the uploaded gate logs. Reproduce locally with that line (only the failing test, never the whole gate). A nightly that goes red on a new seed is a finding the fixed seeds were hiding: fix it or file it, do not mask it. The parser oracle takes the seed as `BA_SEED` (the gate passes `OXI_FUZZ_SEED` through it), so its repro also needs `BA_ITERS=3000 BA_NOCOMMENTS=1 BA_NOIMPORT=1` and `--ignored structured_roundtrip` (see `scripts/oxiscript-gate.sh`).
* The OxiUI crates (`oxiterm-fb`, `-gpu`, `-gui`, `-server`, `-proto`, `-core`) use the same helper, but the nightly workflow runs only the OxiScript gate, so for them `OXI_FUZZ_SEED` is a manual knob today.

## Background work of agents

* GitHub API budget: 5000 requests per hour for the whole account, shared by every agent (2026-12-02: five agents polling `gh run watch` with the default interval exhausted it). Wait for runs with `gh run watch <id> --interval 300` (or a loop with `sleep 300` and one `gh run view` per round), never the default 3 s interval, and never several watchers on the same run.

* An agent never waits for hours on its own background shells. If a step takes much longer than its last known duration, look at the process (CPU, children, log tail) and stop it if it is hung.
* When an agent has reported, it ends: no servers, monitors or browser runs left behind.
