# Site audit 2026-12-01 (main at 248a323 + this work)

Scope: the three sites (slavekm.pl, oxiui.slavekm.pl, oxiscript.slavekm.pl), EN and PL; Latin only for build breakage.
Checks run: `sites/build.sh --pages` (sites check ok, course check ok), `sites/test/csp_browser.mjs` (276 pages, 0 failures), `sites/test/course_browser.mjs` (ok), screenshots at 1280 and 390 px (no horizontal scroll on the home pages, the OxiUI index or the gallery), every external href answered with HEAD.

| # | Page | Problem | Fix | Status |
|---|---|---|---|---|
| 1 | oxiui gallery | No Rive example | `rive` in GALLERY (build.mjs), i18n en/pl/la, same-origin `rive.js` / `rive.wasm` / licences / four `.riv` samples in the hashed media directory, client patched (no `oxiui/vendor/` paths), phone variant `examples/demos/rive_mobile.thtml`; App Server buttons replaced by built-in `set:`/`inc:` actions on the static site. Runtime is lazy (loaded only when a `.riv` node is on screen). CSP unchanged: `wasm-unsafe-eval` and `connect-src 'self'` were already in `cspApp()`; 0 violations | done, verified in Chromium 1223 (4 slots playing at 1280 px, 2 per row at 390 px) |
| 2 | all (stale bundles) | `sites/.build` wasm bundles dated 2026-11-26 (local mode 5.0 MB, playground and runner without 0.0.4 changes) | rebuilt pkg_local, pkg_play, pkg_run | done (not committed: `sites/.build` is ignored) |
| 3 | all demo pages | "downloads about 2 MB": the local bundle is now 9.8 MB raw, 3.5 MB gzip | text says 3.5 MB (EN, PL, LA); playground text 0.5 -> 0.3 MB | done |
| 4 | all (privacy) | The new local core links `host:storage@1` to `window.localStorage`; `check.mjs` failed ("nothing is stored in your browser" would have been false in principle) | build.mjs cuts the getter in the copied glue (the core sees "no storage"); check.mjs still rejects any other storage use and the getter | done |
| 5 | oxiui index, how-it-works, pipeline | Native window shown as "planned" / "not yet (5.3-5.7)"; ESP32 "after the compiler can run programs" (it can) | native window = thin client, merged 2026-12-01, "still new"; ESP32 waits for hardware (EN, PL) | done |
| 6 | oxiscript index, TS page, showcase | "A standard library ... planned, none ready", "tiny standard library", std listed as not yet | std exists (`std/math` ... `std/collections`); only packages, language server and devices are open | done |
| 7 | roadmap pages (both sites) | Status table stale: 5.3, 5.4, U.Rive, U.Scroll shown in review/todo; 8.Blog "in review"; 8.W2 and 8.2b without the merges; section 4 said "no OxiUI work in progress" with an old branch list | status tables set from `git log` evidence (f0025f6, f74ffe2, d82883a, fde8d35, fb0b57a, 5224098); U.ChatDemo in progress | done |
| 8 | public roadmaps EN/PL | "What works" / "What comes next" omitted native window, scroll boxes, Archaic, Rive, page scripts, native build path, `rust:` import, course, blog | added; speed numbers only called "preliminary, OxiPerf" (no figures) | done |
| 9 | oxiui `legacy` page | Said "OxiTerm" (O-27) | `docs/archaic.md` prose says OxiUI | done |
| 10 | la.json | New "how" table row missing (build failed) | mirrored from EN | done (Latin otherwise untouched) |
| 11 | external links | 14 GitHub blob/tree links, buycoffee.to, repo: 200. Sibling-site links to pages not yet deployed answer 404 today (blog, `/course/kids/k1-1/`, `/course/adults/a0-1/`, oxiui `/legacy/`) | none needed: they exist in the build | ok after deploy |
| 12 | PL | Banner "Tłumaczenie robocze, czeka na przegląd" is still shown (owner review not done) | left: owner decision | open (owner) |
| 13 | home | "About", Latin note and dedication are PLACEHOLDER texts, correctly hidden by the build gate | none | ok, owner to write |

## Could not verify (not guessed)
- The 11-19x native speed-up in CHANGELOG 0.0.4 ("preliminary") is not repeated on the sites; I did not re-measure OxiPerf.
- Polish wording beyond a scan: no ASCII-folded words found, terms match the glossary where checked; a native-speaker review is still the owner's.
- The OxiScript hero claim "statically and soundly typed" rests on the 8.T roadmap row ("sound checker"); not independently tested.
- Real Brotli sizes on Cloudflare (gzip numbers used).
- Rive demo visual check done headless only; the knight/lamp buttons were not clicked in a real browser session.
- Fonts: demo uses the bundled fonts; no third-party request was seen in the CSP run.

## Second pass (same day, after the interrupted run)
| # | Page | Problem | Fix | Status |
|---|---|---|---|---|
| 14 | oxiui gallery (phone) | Rive card in the 320 px iframe clipped the right-hand panels (Juice, Car) of `rive_mobile.thtml` | panels 16 -> 14 cells, images 12 -> 10 (`examples/demos/rive_mobile.thtml`); checked in `/gallery/` and `/pl/gallery/` at 390 px | done |
| 15 | test | `csp_browser.mjs` never opened the Rive demo | `demos/rive.thtml` and `demos/rive_mobile.thtml` added to the oxiui page list; gallery card also driven by hand under the real `_headers` (EN + PL, 1280 + 390): 0 CSP violations, 0 console errors | done |
| 16 | roadmap (both sites) | U.Rive and 8.Blog were shown `done` | both `in-progress` until their BAD ACTOR round is recorded (gate applies to all stages since 2026-11-24; f74ffe2 states it for U.Rive; no round for fde8d35 found in `git log --grep 'BAD ACTOR'` or docs) | done |
| 17 | all | Edits kept: native-window wording (added 1 December 2026), Rive player "about 1 MB" (measured 1.09 MB gzip -9, 2.9 MB raw) | | done |
| 18 | all built pages | Sweep of generated HTML: no human-facing "OxiTerm" (grep over all built HTML), PL legacy page carries the "page is in English" note, no stale 0.0.1-0.0.3 / 0.6 / 0.7.0 outside the changelog and release history; remaining "planned" = ESP32, Android shell, Telnet/serial legacy transports, LSP/packages, compiler-message translations (all true) | none needed | ok |
| 19 | all pages at 390 px | Sweep of 68 index pages of the three sites (EN + PL, without the 100+ generated error-code pages): 0 horizontal overflow | | ok |

Status of items 1-13 above is unchanged except: 11 is "ok after deploy" (sibling pages not live yet), 12 stays open (owner review of the PL translation), 13 is ok.
Checks after the last build: `sites check: ok`, `course check: ok (16 lessons, 125 runs)`, `csp_browser.mjs` 278 pages 0 failures, `course_browser.mjs` ok (one of three runs flaked on phone-en-kids-k1-1 "starter shows no failing check", the rerun passed, cause not found, course not touched in this work: open item, a phone check of that lesson is intermittent). Chromium headless shell 1223. Screenshots: /vectorlegis_ssd_pool/oxiterm/scratch/shots/.

## Could not verify (not guessed)
- The 11-19x native speed-up in CHANGELOG 0.0.4 ("preliminary") is not repeated on the sites; OxiPerf was not re-measured.
- Polish wording beyond a scan; a native-speaker review is the owner's.
- "statically and soundly typed" rests on the 8.T roadmap row; not independently tested.
- Real Brotli sizes on Cloudflare (gzip numbers used).
- Rive buttons (lamp, walk, attack) were not clicked in a real browser session; playback seen in headless screenshots only.
- Generated error-code pages (about 100) were covered by the CSP run but not by the 390 px overflow sweep.
