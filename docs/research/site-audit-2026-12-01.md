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
