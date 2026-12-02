# Gates and CI: working rules

Owner decisions collected on 2026-11-30 and 2026-12-01. They apply to the lead and to every agent.

## Where gates run

* The full merge gate runs **only on GitHub** (`.github/workflows/gate.yml`): push the commit to a branch `gate/<name>` (`git push origin HEAD:gate/<name>`) and wait for that run (`gh run watch`). Never run `scripts/oxiscript-gate.sh merge` or `nightly` on the owner's machine: it is a shared 4-core machine and a local gate once ran for five hours on 2026-12-01 with a hung test nobody noticed.
* Locally only quick checks before pushing: the crate you changed (`cargo test -p <crate>`), `scripts/check-no-local-paths.sh`, `sites/build.sh --pages` for site changes.
* Performance measurements (OxiPerf) run only on GitHub runners (`.github/workflows/oxiperf.yml`, branches `perf/<date>`), never locally. Compare rows of one run only: runners differ.

## Branch hygiene

* A `gate/*` or `perf/*` branch exists only to trigger its run. Delete it on GitHub as soon as the run has finished and its result is recorded (`git push origin --delete gate/<name>`); at most one or two are visible at a time.
* Merges use `git merge --no-ff <branch> -m "<message>"`; no message, file or commit text contains a path of the owner's machine (CI: `scripts/check-no-local-paths.sh`).

## Nightly fuzzing

* `.github/workflows/oxiscript-fuzz.yml` runs the nightly level of the OxiScript gate (seeds from the date) split into parallel parts like the merge gate, one run per ref at a time (a newer run cancels the older one). A run that took over three hours in one job on 2026-12-01 was the reason.
* A red nightly is read from its uploaded logs (`gh run download <id>`); the README badge shows the last run only, so after a fix, start a manual run to clear it.

## Background work of agents

* GitHub API budget: 5000 requests per hour for the whole account, shared by every agent (2026-12-02: five agents polling `gh run watch` with the default interval exhausted it). Wait for runs with `gh run watch <id> --interval 300` (or a loop with `sleep 300` and one `gh run view` per round), never the default 3 s interval, and never several watchers on the same run.

* An agent never waits for hours on its own background shells. If a step takes much longer than its last known duration, look at the process (CPU, children, log tail) and stop it if it is hung.
* When an agent has reported, it ends: no servers, monitors or browser runs left behind.
