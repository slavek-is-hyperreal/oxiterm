# BAD ACTOR rounds

Owner rule (2026-11-26, roadmap D-33/D-34): the BAD ACTOR is Claude: Opus for large stages and releases, Sonnet with Opus consultation for small changes. To save cost, several changes may be **collected into one round** and attacked by one Opus agent.

Rules:
- A change waiting for a round may be merged to `main` after its gate (`scripts/oxiscript-gate.sh merge` or the OxiUI gate) and a review, **but no release tag is made while any change in it is still waiting for its round.**
- A large stage that touches the runtime, memory, sandbox, capabilities or the compiler's safety checks gets its round before merge, unless the owner says otherwise.
- A round lists its changes (commit ranges), gets one report `docs/stages/rounds/<date>-<n>.md`, and every finding becomes a regression test.

Every brief for a round also contains the two documentation lines of [../process/documentation-is-done.md](../process/documentation-is-done.md#bad-actor-brief): "docs match code" (a false statement in a named document is a medium finding) and "`node scripts/check-docs.mjs` passes".

## Waiting for a round

| Change | Merged | Why it waits | Planned round |
|---|---|---|---|
| (nothing waiting) | | | |

Everything listed here before 2026-11-27 was covered by round 2026-11-27-1 (below).

## Rounds done

| Round | Changes | Model | Report |
|---|---|---|---|
| 8.M-link round 2 | gemini-rtlink d6b6afd | Opus | docs/stages/8.M-link/bad-actor-2.md (fixed in dab81b0, merged a17d1ef) |
| 2026-11-27-1 | 8.Spec+8.Sec+8.Fix, 8.Std v0 (Opus pass), OxiPerf v0, 0bd281a, d624ff5, 31e8075, demo CSS | Opus | [rounds/2026-11-27-1.md](rounds/2026-11-27-1.md): 0 high, 3 medium (R1-03, R1-04, R1-40), 10 low; fixes on branches gemini-fixspecsec 3de5e9e, ba-round1 a0ed1ab |
| 2026-11-27-2 | sites-deploy workflow c137360, fixes of round 2026-11-27-1 | Sonnet + Opus advisor | [rounds/2026-11-27-2.md](rounds/2026-11-27-2.md): 1 medium (R2-10), 4 low, 1 info; all fixed in 4ae4707 |
| 8.S1 + U.S1 | gemini-s1 f9b8d66 (merged bf955f8) | Opus | [8.S1/bad-actor.md](8.S1/bad-actor.md), fixes [8.S1/fixes.md](8.S1/fixes.md) |
| gui-fixes, U.Archaic A0-A5, U.Scroll + U.ChatDemo | 2026-11-30 | Opus | [gui-fixes](gui-fixes/bad-actor-2026-11-30.md), [U.Archaic](U.Archaic/bad-actor-2026-11-30.md), [U.Scroll](U.Scroll/bad-actor-2026-11-30.md) |
| 8.Widen | 74ba46d (merged e240781) | Opus | [8.Widen/bad-actor.md](8.Widen/bad-actor.md) |
| 8.Perf slice 1 | 4ff4e48 (merged 32aff7a) | Opus | [8.Perf/bad-actor.md](8.Perf/bad-actor.md) |
| 8.2b slice 1 | 0e4f189 (merged 5224098) | Opus | [8.2b/bad-actor-slice1.md](8.2b/bad-actor-slice1.md) |
| 8.N slice 1, rounds 1 and 2 | f139cb7, 69f1fce | Opus | [8.N/bad-actor-slice1.md](8.N/bad-actor-slice1.md), [8.N/bad-actor-slice1-r2.md](8.N/bad-actor-slice1-r2.md) |
| 8.Lim | 2787738 (merged 15ac7d5) | Opus | [8.Lim/bad-actor-2026-12-01.md](8.Lim/bad-actor-2026-12-01.md) (L-01..L-08 fixed) |
| 5.3 + 5.4 | 764a3cf (merged f0025f6) | Opus | [5.3/bad-actor-2026-12-01.md](5.3/bad-actor-2026-12-01.md) |
| 8.N slice 2 | merged 87cbc33 | Opus | [8.N/bad-actor-slice2.md](8.N/bad-actor-slice2.md) (no bypass, five low findings fixed) |
| 8.Draw + U.Rive (combined) | merged a3bef16 | Opus | [8.Draw/bad-actor.md](8.Draw/bad-actor.md) (2026-12-02: D-01..D-12, R-01) |
| 8.S5 R1 part b | AWFY F-1..F-4 fixes, S5-R1-22, StackBlur port (fd5878d) | Opus | [8.S5/bad-actor-r1b.md](8.S5/bad-actor-r1b.md): 2 high (BA-1 `u?.kind`, BA-2 switch over `T \| null`, both pre-existing on main, fixed), 1 low fixed (BA-6 StackBlur radius below 1), 3 low open (BA-3..BA-5) |
| 8.S5 R2 language fixes (BA-3..BA-5, S5-R1-06, S5-R1-16) | worktree-agent-a469013635621982f 9956ab6 | Opus | [8.S5/bad-actor-r2-lang.md](8.S5/bad-actor-r2-lang.md) (2026-12-04: 1 high BA-R2-02 never-typed operands panic/E0702, 1 medium BA-R2-01 field narrowed to null E0700, both pre-existing on main; 3 low BA-R2-03..05; all fixed in f4fc7aa on branch ba-r2-lang) |
| 7.2b OxiDE runner | oxide-runner 8d1f29e | Opus | [7.2b/bad-actor-oxide-runner.md](7.2b/bad-actor-oxide-runner.md) (3 medium OX-01..03 and 13 low-medium/low/info OX-04..16, all fixed in 0e1c16b; OX-17..20 open/info) |
| 8.3c slice 1 (compute-capable GpuContext) | gate/s83c 606dfbc | Opus | [8.3c/bad-actor.md](8.3c/bad-actor.md) (2026-12-03: 1 high C-01, 4 medium C-02/C-03/C-07/C-09, 6 low, 1 info; all fixed in 174c6d1 on branch ba-s83c, C-09 design part open for the owner) |
| 8.3c readback speed-up (threaded unpad, cached staging) | worktree-agent-a93b2a1ab3e042c91 e96035d | Opus | [8.3c/bad-actor.md](8.3c/bad-actor.md#bad-actor-readback-speed-up-2026-12-03) (2026-12-03: 1 medium R-01 thread spawn failure panicked every readback >= 8 MiB, 3 low R-02..R-04, 1 info R-05; all fixed in 12b4e20 on branch ba-gpu-readback) |
| 8.3c slice 2 (StackBlur GPU kernel, round R2 of 8.S5) | worktree-agent-a1bde9ee0a24e0bee ca2d8ac | Opus | [8.3c/slice2-stackblur.md](8.3c/slice2-stackblur.md#7-bad-actor-slice-2) (2026-12-04: 5 medium S2-01 chunk >= 2^31 wrote nothing, S2-02 made-up radius hung the kernel, S2-08..S2-10 honesty of the measurement doc; 4 low S2-03, S2-06, S2-07, S2-11; 4 info; all fixed on branch ba-r2-gpu) |
| 8.Std2 wave 1 (std/csv, std/encoding, std/random) | gate/std-csv, gate/std-encoding, gate/std-random (combined on ba-std2-w1) | Opus | [8.Std2/bad-actor-wave1.md](8.Std2/bad-actor-wave1.md) (2026-12-04: 3 medium CSV-1 Lf-mode CR LF, CSV-2 delimiter/quote overlap, CSV-3 unparse round-trip losses; 3 low CSV-4, CSV-8, GATE-1 clippy; 3 info; encoding and random clean against published vectors; all fixed on branch ba-std2-w1) |
| 8.Std2 std/regex (Thompson NFA + Pike VM) | gate/std-regex (branch gemini-std-regex) | Sonnet 5.5 (Gemini Neon session stopped on quota) | [8.Std2/bad-actor-std-regex.md](8.Std2/bad-actor-std-regex.md) (2026-12-05: 4 high RE-01 `Captures.span` trap on a huge group index, RE-02 inline flag lost after `\|`, RE-03 empty loop iterations differ from the crate and from the engine's own `find`, RE-05 pattern bombs burned 7M+ fuel before the NFA limit; 5 medium RE-04 `{n,m}` captures, RE-05b alternation compile O(K^2), RE-06e class set operations read as literals, RE-07 `${...}` templates, RE-08 per-search buffer rebuild; 1 medium open RE-13 patterns over ~2300 bytes run out of the default fuel before the 16384-byte cap; 4 low parser leniencies RE-06..06d; 3 info; seeded differential fuzz against the regex crate added, default seed, seeds 1-5 and 10-45 clean; all fixed on branch gemini-std-regex except RE-13, left to the owner) |
| 7.6 media clip (Lottie/Rive over the scroll status bar) | gate/media-clip | Sonnet | [7.6/bad-actor-media-clip.md](7.6/bad-actor-media-clip.md) (2026-12-05: 1 low MC-1 per-frame paint-order map built for every session even without media, fixed; MC-2..MC-4 info/accepted; both wire directions, resize, nested boxes, bars, pointer clipping and the SSH path checked) |
| 8.S5 R3 `std/js` | gemini-std-js b5849be | Gemini started (quota ran out), Claude finished | [8.S5/bad-actor-std-js.md](8.S5/bad-actor-std-js.md) (2026-12-05: 1 medium JS-1 `toJsString(2^-24)` applied the tie-to-even rule to a candidate outside the rounding interval and printed `5.960464477539062e-8`, which does not round-trip; 1 low JS-2 pinned table only printed; whitespace, `jsNumber`, `parseIntPrefix`, `parseFloatPrefix`, `jsRound`, `jsMod`, fuel linearity clean against spec-property oracles and a hard-coded anchor table; all fixed on branch gemini-std-js) |
| 8.Std2 `std/json` | gemini-std-json 89a59a3 (08685e5) | Gemini started (quota ran out), Claude finished | [8.Std2/bad-actor-std-json.md](8.Std2/bad-actor-std-json.md) (2026-12-05: 1 medium JSON-5 (OPEN, fix outside the module) hash-flooding of object keys makes parse O(n^2) (4000 colliding keys cost 36x benign fuel; the cause is plain FNV-1a low bits in `std/collections.Map`, fix outside the module, flagged to the lead), 4 low JSON-1 `parseBytes` bad-continuation offset, JSON-2 option-check order, JSON-3 docs, JSON-4 dead `SerTask.raw`; RFC 8259 y_/n_/i_, bit-exact floats, exponent and digit-count traps, 100k deep arrays and objects with `clone`/`equals`, differential fuzz vs `serde_json`, fuel/B linearity clean; JSON-1..4 fixed on branch gemini-std-json) |
| 8.S4a Laws level 1 (`oxi test`) | gemini-laws f5771cd | Sonnet + Opus advisor | [8.S4a/bad-actor-laws.md](8.S4a/bad-actor-laws.md) (2026-12-05: 7 medium L-01..L-07 (four purity bypasses, reproduce without `--fuel`, shrinking jumping to another failure, silent `when` starvation), 3 low; all fixed on branch gemini-laws; open: interface laws missing from the gate (G-01), local array building not pure (G-02), `oxi test` ignores the target (G-03)) |
| D-57 structural equality through `implements` | gemini-d57-eq a75d407 | Sonnet + Opus advisor | [D-57/bad-actor-eq.md](D-57/bad-actor-eq.md) (2026-12-05: 1 medium D57-01 hand-written `equals` with a derived `hash` broke `Map` lookups, fixed with `OXS-E0117`; 2 low and 2 info open; float refusal in `Hash`, generics, recursion, churn and the E0110 fix held) |
| Release round OxiScript 0.0.6 candidate / OxiUI 0.7.3 (cross-feature) | `oxiscript-v0.0.5..origin/dev` + `oxiperf-remote` | Opus | [release-0.0.6/bad-actor-release.md](release-0.0.6/bad-actor-release.md) (2026-12-05: 2 medium fixed, REL-01 law purity through the `equals`/`hash` that `===` runs, REL-02 exponential `oxi test` input generation; 1 high open for the owner, REL-03 the version rule gives 0.0.8, not 0.0.6; 2 low docs fixed; 2 info) |
| 8.IO slice 1 `host:clock@1` + `host:fs@1` | io-slice1 b4c969f | Opus | [8.IO/bad-actor-slice1.md](8.IO/bad-actor-slice1.md) (2026-12-06: 2 medium fixed, BA-IO-01 a grant of procfs let the program read the memory of `oxi` (`/proc/<pid>/mem`), BA-IO-02 the `write_file` temporary file was readable by others while replacing a private file; 5 low fixed (append through a hard link, unpaid scan fuel of a refused listing, free empty files and directories, read-only grant inside a read-write one now warned, default grant name leaked a symlink target), 1 docs; all on branch ba-io-slice1; path walk and symlink races held) |

Not yet attacked: 8.Blog (merged fde8d35; see the status table), U.Stream and the OxiUI items still `todo`.
