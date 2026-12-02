# Launch readiness (internal)

Owner decision 2026-12-01: no broad public launch yet. First a **quiet show** to a small trusted group, then a **real launch** when the checklist below is green. This file is internal (not built into the websites); it lives in the repository, so it is readable on GitHub.

Status words: `done`, `in progress`, `todo`. Each line names the stage that owns it.

## Step 1: quiet show (target: a few days after the 2026-11-30 night merges)

Audience: a few trusted people, a Polish developer community, the owner's university. Goal: feedback, not reach.

| Item | Owner stage | Status |
|---|---|---|
| Night 2026-11-30 BAD ACTOR findings fixed and merged (U.Archaic A-08 password at A5, U.Scroll S-01/S-08 chat trap fallback, gui-fixes, 8.N R2) | U.Archaic, U.Scroll, gui-fixes, [8.N](oxiscript.md#s-8-n) | done (merged: U.Archaic f4cc281 with A-08 fixed in f4392b3, U.Scroll d82883a with S-01 b9765b7/ed061ff and S-08 ac3054b, gui-fixes "Fixes (2026-12-01)" in its report, 8.N slice 1 167bb32 and slice 2 87cbc33; the R2-01 fix is only inferred from the watchdog test named in the slice 2 notes) |
| Sites deployed with the readable reference pages (std, Differences from TypeScript) | U.Sites | done (v0.7.1, 2026-12-01) |
| Course lesson 0.1 no longer promises a fix button that does not exist (quick text fix until the v2 course) | [8.W2](oxiscript.md#s-8-w2) | todo |
| Dev blog post: what OxiScript and OxiUI are, why, honest "alpha" status | owner + lead (each signs as themselves) | done (lead, 2026-12-01; daily posts since) |
| Feedback channel chosen (GitHub Discussions or issues template) | U.Sites | todo |

## Step 2: real launch (target: second half of December or January)

Two audiences, two demos: Show HN / programming communities for the language; Home Assistant forum and r/homeassistant for the panel (see `docs/research/smart-home-entry.md` when it lands).

| Item | Owner stage | Status |
|---|---|---|
| Course v2: first levels live (children K1, adults survey + A0), counters with notice and opt-out | [8.W2](oxiscript.md#s-8-w2), D-46 | todo (plan done: `docs/research/course-plan-v2.md`) |
| One-command install (`oxi` binary or script) and an "OxiScript in 10 minutes" page for programmers | 8.S2 / U.Sites | todo |
| Playground: live output while running, `oxi test` runs laws | 8.W2 follow-ups | todo |
| `${f64}` in template literals fixed (passes the checker, traps at run time today) | 8.M-link leftovers | done (works since 8.M-link, a17d1ef; pinned down and tested 2026-12-01, CHANGELOG "`${f64}` / `${f32}` text") |
| Honest README per project: what works, what does not, limits, security model | U.Docs | todo |
| Short demo video (under 1 minute) per audience | owner + lead | todo |
| Panel demo: ESP32-S3 4.3" board showing an OxiUI page with a camera via [U.Stream](oxiui.md#s-u-stream) (board arrives after 2026-12-10) | U.Screens, U.Stream | todo |
| Native window (5.3/5.4) merged, memory measured in release on real hardware | [5.3](oxiui.md#s-5-3), [5.4](oxiui.md#s-5-4) | done (merged, 86 MB RSS in release on the R7; the 15-25 MB target of O-6 is open) |
| Licence check green in CI (`cargo deny`), permissive only (MPL-2.0 per crate allowed) | U.CI | done in the merge gate (`gate.yml` job `licences`, `deny.toml`); the same check in `ci.yml` is still todo |
| No open critical or high BAD ACTOR finding on main | all | todo |
| Sites, playground and course work on a phone (desktop-mode trap documented) | U.Sites | done (re-check before launch) |

## After the launch

Answer every issue within a day for the first two weeks; collect friction into `docs/owner-questions.md` and the course counters; first revision of the course from the counters after two weeks.
