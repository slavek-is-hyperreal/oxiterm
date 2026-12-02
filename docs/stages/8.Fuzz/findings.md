# 8.Fuzz findings

Format per finding: target, how found, minimised input (or its path in the test), status (fixed with commit or
open with reproduction), regression test.

## First local runs (2026-12-02, 60 s per target, ASan, debug assertions on)

| Target | Executions | Coverage (cov / ft) | Result |
|---|---|---|---|
| `oxs_parse` | 24,603 (403/s) | 8939 / 40047 | no finding |
| `oxs_check` | 8,136 (133/s) | 15889 / 65097 | no finding |
| `oxs_manifest` | 641,809 (10,521/s) | 3192 / 11335 | no finding |
| `ui_wire` | 3,098,768 (50,799/s) | 1104 / 2672 | no finding |
| `riv_validate` | 4,619,218 (75,724/s) | 125 / 330 | no finding |
| `thtml_parse` | 5,231 (85/s) | 7874 / 18427 | no finding |

No crash, panic, timeout or out-of-memory in the first minute of any target. `thtml_parse` and `oxs_check` are
slow per input (the seed files are large), so one minute only covers the seeds and a little more; the nightly
runs (20 minutes, corpus kept between nights) are where findings are expected.

## Open findings

None.

## Harness notes

- `oxs_manifest`: `manifest::note` keeps every distinct note in a process-global list (right for the one-shot
  CLI). The target calls `manifest::clear_notes()` after every input; without it a long run slows down and grows
  (a harness artefact, not a finding).
- `oxs_parse` checks idempotence of the formatter only for sources without comments and imports (known-red 8.P
  areas) and does not check AST equality across a format round trip (spans; no span-free comparison yet).
- Compiled with debug assertions and overflow checks (cargo-fuzz default): an arithmetic overflow that is
  wrapped or absent in a release build still counts as a finding here.
- The crash path of the workflow (artifact upload, failing the job) has not been exercised by a real finding.
