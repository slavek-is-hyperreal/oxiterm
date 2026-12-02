# awfy_richards: Are We Fast Yet Richards

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. **The upstream file is not committed** (its licence is not verified): run `bench/oxiperf/drivers/fetch_restricted_upstream.sh` first (the workflow does). There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 1` in the `server` profile, `1` for `--quick` (benchmark() runs (OS scheduler simulation, verified upstream-side)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_richards: port of the Are We Fast Yet Richards (upstream richards.js, pinned in upstream/PIN).
run(n) = n times benchmark() (one scheduler run, verified upstream-side: 23246 packets queued, 9297 holds);
the checksum counts the runs that verified.
Deviations (see the suite README): no `extends` and no interface-typed values, so the RBObject/TaskState/
TaskControlBlock chain is flattened (append is a function; the task-state flags live in TaskControlBlock;
TaskState is a plain three-flag value used only to initialise it), the four task data records are one
TaskData class holding the union of their fields, and upstream's `throw` in findTask becomes a null result.
The task functions stay closures over the scheduler, as upstream. Tracing (always off) is omitted.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.

## Licence and takedown

The upstream JavaScript of this benchmark carries no licence header; it points to terms of the original author (Mario Wolczko) that we could not retrieve. The upstream file is therefore **not** committed (it is fetched at measurement time, checked by SHA-256). The OxiScript translation in `main.oxs` is kept in the repository by the owner's decision (2026-12-02), as a benchmark port for research and comparison. **If you hold rights to the original and object to this translation, please open an issue in this repository's issue tracker on GitHub; it will be removed promptly.**
