# Deploying the three sites to Cloudflare (Workers with static assets)

Three static sites, three Cloudflare **Workers with static assets** (not Pages projects; see "How the sites are deployed" below). Nothing here needs a server of ours. The lead deploys with `wrangler` after the build and the checks; the owner's gates are listed in the next section. Stage U.Sites in [../docs/roadmap/oxiui.md](../docs/roadmap/oxiui.md) tracks what is still open (header semantics under Workers, Lighthouse numbers, the home deploy).

| Site | Output directory | Custom domains | Content |
|---|---|---|---|
| Home | `sites/dist/home` | `slavekm.pl` and `www.slavekm.pl` | the owner's home page (neutral project overview; the About block is off until the owner writes it) |
| OxiUI | `sites/dist/oxiui` | `oxiui.slavekm.pl` | live demo, gallery, docs, roadmap |
| OxiScript | `sites/dist/oxiscript` | `oxiscript.slavekm.pl` | playground, TypeScript page, tour, course landing |

Each directory is self-contained (own copy of the OxiUI wasm bundle, so "view this page in OxiUI" works on every site and no site depends on another at runtime).

## Languages: Polish and English only for now

The first publication is **PL + EN**. Latin (`la`) is written and kept in `sites/i18n/la.json` (draft, awaiting the owner's review) but is **not built by default**: no `/la/` pages, no Latin in the switcher, `sitemap.xml` or `hreflang`, and the in-memoriam dedication and the note about Latin are not rendered. `sites/check.mjs` fails the build if Latin leaks into a default build.

To enable Latin later, after review: build with `SITES_LANGS=pl,en,la sites/build.sh`, fill in the placeholders in `sites/i18n/*.json` (`home.latinNote`, `home.dedication.*`) first.

## Owner review gates (nothing is published as reviewed until you say so)

- **Polish is a draft.** `sites/i18n/pl.json` has `"meta": { "status": "draft" }`, so every PL page shows the "Tłumaczenie robocze, czeka na przegląd" banner. The Polish copy was written by an agent. After you have read it, change `"status": "draft"` to `"reviewed"` in `sites/i18n/pl.json` and rebuild; the banner disappears. (English is the source language and carries `"source"`; Latin stays `"draft"`.)
- **Home page "About".** The About block on `/` and `/pl/` is behind the flag `home.about` and is **off**: no biography is invented. Write the text in `sites/i18n/en.json` and `pl.json` (`home.pages.index.blocks`, the two blocks with `"flag": "home.about"`, replacing the `[PLACEHOLDER ...]` / `[DO UZUPEŁNIENIA ...]` text), then build with `SITES_FLAGS=home.about sites/build.sh`.
- **Placeholder guard.** `sites/check.mjs` fails the build if `[PLACEHOLDER` or `[DO UZUPE` appears in any output file. `SITES_ALLOW_PLACEHOLDERS=1` switches the guard off (private previews only; never upload that build).
- **Links to `AGENTS.md` and `docs/oxiscript/llms.txt`** on GitHub `main` are checked against the working tree by `sites/check.mjs` like every other repo link (slice 8.D is merged).

## Build (on your machine)

Cloudflare's build image has no Rust/wasm toolchain, so build locally and upload the output directories. Requirements: Rust with the `wasm32-unknown-unknown` target, `wasm-pack` (it downloads `wasm-opt` and a matching `wasm-bindgen` on first use), Node 18+.

```
sites/build.sh                 # wasm (release, size-optimised) + all pages + checks + cargo test of the playground
sites/build.sh --pages         # only pages (reuse sites/.build/pkg_*), after editing text or CSS
sites/build.sh --preview       # build, then serve http://localhost:8081 (home), :8082 (oxiui), :8083 (oxiscript)
node sites/check.mjs           # link/i18n/HTML checks alone (also run by build.sh)
```

Preview note: links between the three sites point to the real domains (they are absolute). To keep them local, build with `ORIGIN_HOME=http://localhost:8081 ORIGIN_OXIUI=http://localhost:8082 ORIGIN_OXISCRIPT=http://localhost:8083 node sites/build.mjs`.

## Cloudflare setup (once per domain)

1. **Deploy** with wrangler (section "How the sites are deployed" below): the first deploy of each Worker creates it; the `routes` entry of `sites/deploy/<site>.wrangler.jsonc` with `custom_domain: true` attaches `oxiui.slavekm.pl`, `oxiscript.slavekm.pl` or `slavekm.pl` (home: `slavekm.pl`; `www.slavekm.pl` is the optional redirect of step 4) and makes Cloudflare create the DNS record and the certificate (a few minutes). Wait until the domain is active before testing.
2. **Remove the dead redirect first.** The domain `slavekm.pl` currently has a redirect rule and possibly a conflicting DNS record. Before adding the custom domains, check ALL of these places for anything that touches `slavekm.pl`, `www`, `oxiui` or `oxiscript` (a leftover one keeps winning over Pages and the site "does not deploy"):
   - zone **Rules, Redirect Rules**: delete the rule that redirects these hosts to the dead demo;
   - **Bulk Redirects**: these live at the **account** level (Account home, Bulk Redirects), not in the zone: open the lists and the Bulk Redirect rules and remove entries for these hosts;
   - **Page Rules** (older accounts; zone, Rules, Page Rules): delete forwarding rules for these hosts;
   - **Workers & Pages, Workers**: any Worker **route** (zone, Workers Routes) or Worker custom domain on these hostnames other than the ones in `sites/deploy/*.wrangler.jsonc`: remove it;
   - zone **Rules, Origin Rules / Configuration Rules / Transform Rules**: nothing there may rewrite or redirect these hosts.
   Then **DNS**:
   - **Delete only** the `A`, `AAAA` and `CNAME` records for `@`, `www`, `oxiui`, `oxiscript` (the old Mikrus host).
   - **Keep everything else.** In particular keep: **`MX`** (mail), **`TXT`** (SPF `v=spf1 ...`, DKIM selectors such as `*._domainkey`, DMARC `_dmarc`, and any domain-verification records such as Google/Search Console, GitHub, Microsoft), **`CAA`** (an existing CAA that does not allow the CA Cloudflare uses, for example `letsencrypt.org`, `pki.goog`, `digicert.com`, `ssl.com`, blocks the Pages certificate; if issuance fails, add those CAA records or remove the restrictive one deliberately), `NS`, `SRV`, and any record that is not a web record for the four names above.
3. The **apex** `slavekm.pl` works because the zone's DNS is on Cloudflare (CNAME flattening); do not create an `A` record or a redirect for the apex by hand. The custom-domain route fails if an old `A`/`AAAA`/`CNAME` for that name still exists: delete only that record (see step 2).
4. Optional: a redirect `www.slavekm.pl` to `slavekm.pl` (Rules, Redirect Rules, `www` host, 301) so there is one canonical address; the pages already declare `<link rel="canonical">` to the bare domain.
5. Keep the "no trackers" promise true: in the zone leave **Web Analytics** off (it injects a beacon script), keep **Email Address Obfuscation** and **Rocket Loader** off (both inject scripts), and do not enable Cloudflare "Browser Insights" for the Workers.

## How the sites are deployed (2026-11-26)

They run as **Cloudflare Workers with static assets** (not Pages projects): `oxiscript` (created from the dashboard), `oxiui` and later `slavekm-home` (created by wrangler). Configs: `sites/deploy/<site>.wrangler.jsonc` (assets directory, `404-page` handling, custom domain route). After `sites/build.sh`, one command per site (the owner logs in once with `npx wrangler@4 login`):

```
npx wrangler@4.86.0 deploy --config sites/deploy/oxiui.wrangler.jsonc
npx wrangler@4.86.0 deploy --config sites/deploy/oxiscript.wrangler.jsonc
npx wrangler@4.86.0 deploy --config sites/deploy/home.wrangler.jsonc
```

The custom domain route makes Cloudflare create the DNS record and certificate; it fails if an old `A`/`AAAA`/`CNAME` for that name still exists (delete only that record). `_headers` works the same for Workers static assets.

## Headers, MIME and caching (already in each `_headers`)

- `*.wasm` is served as `application/wasm` (needed for streaming compilation).
- `/assets/<hash>/*`, `/app/<hash>/*` and `/play/<hash>/*` are content-hashed and `immutable` for a year; HTML is `max-age=0, must-revalidate`, so a new deploy shows up at once and old wasm is never mixed with new JS.
- `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin`, a `Permissions-Policy` that denies camera, microphone, geolocation, sensors, payment, USB and display capture.
- **Content-Security-Policy**, strict and without `'unsafe-inline'`: own origin only (`default-src 'self'`), no inline script or style, `object-src 'none'`, `base-uri 'none'`, `form-action 'none'`, `frame-ancestors 'self'` (the pages can only be framed by themselves, e.g. the demo iframe). `'wasm-unsafe-eval'` is granted only to `/app/*` (the OxiUI client) and to the OxiScript playground page (`/` and `/pl/` of oxiscript). The copied 7.1 client keeps its script and style in hashed files under `/app/<hash>/`, so it uses the same strict policy plus `blob:` for media and workers.
- **The `_headers` rules were written for Cloudflare Pages semantics, which merge the headers of every matching rule** (same header name from several rules is joined, not replaced; recalled, not re-verified; **not yet verified under Workers static assets**, stage U.Sites), so a path must match exactly one rule that sets `Cache-Control` (hashed directories get one explicit rule each, HTML pages their own revalidate rule; `check.mjs` enforces it); two different CSPs on one path would both be enforced (their intersection). So the CSP is attached to explicit, non-overlapping paths (one rule per HTML page plus `/app/`), never to `/*`. `sites/check.mjs` fails if two different policies apply to a path. If you add a page, rebuild: `_headers` is generated.
- `sites/test/csp_browser.mjs` serves `dist/` with these rules applied and opens every page, the live demo and the playground in headless Chromium (needs `playwright-core`, set `PLAYWRIGHT_CORE`); it fails on any CSP violation or console error.

### HSTS (one switch in Cloudflare, after the sites work over HTTPS)

Not a `_headers` line: set it in the dashboard, zone `slavekm.pl`, **SSL/TLS, Edge Certificates, HTTP Strict Transport Security (HSTS)**. Recommended start: enable, `max-age` 6 months, **Include subdomains: on** only if every subdomain of `slavekm.pl` (including mail or other hosts) is HTTPS-only, **No-Sniff: on**. Leave **Preload off**. Warning: once browsers have seen HSTS they refuse plain HTTP for the whole period, and **preload** (submitting to hstspreload.org) is effectively irreversible for months because browsers ship the list; enabling it for `slavekm.pl` would also force every present and future subdomain to HTTPS. Turn on includeSubDomains/preload only deliberately, never as a default. Also enable **Always Use HTTPS** (SSL/TLS, Edge Certificates) and keep the SSL mode on **Full (strict)**.

## After deploy

- Open each site, start the live demo (OxiUI) and press Check in the playground (OxiScript).
- Run PageSpeed Insights (pagespeed.web.dev) for each URL; Lighthouse was not available on the build machine, so the numbers in docs/stages/8.W/implementation.md are page weights only.
- Submit `https://<site>/sitemap.xml` in Search Console if you want indexing sooner.

## What changes later

- Run is live: the page loads a second wasm bundle (`/play/<hash>/oxiscript_runner*`, built by `sites/build.sh` with the `run` feature of `oxiscript-playground`) inside a Web Worker (`/assets/<hash>/runner-worker.js`, same origin, covered by the page CSP) on the first press of Run. No CSP change was needed.
- Latin: see above.
- **Course and reference pages (8.W2).** Lessons are data files in `sites/course/<level>/<nn>-<slug>/` (`en.md`, `pl.md`, `starter.oxs`, `solution.oxs`, `checks.oxs`; levels in `sites/course/levels.json`), turned into pages by `sites/course/pages.mjs`. The reference pages (changelog, standard library, differences from TypeScript, one page per reason code, `/llms.txt`) are generated from `CHANGELOG.md`, `docs/oxiscript/std.md`, the AGENTS.md template core, `codes.txt` and `llms.txt`. The generated sections are covered by ONE `_headers` rule per language directory (`/course/*`, `/reference/*`, `/pl/course/*`, ...): Cloudflare allows only 100 rules. **Course v2 (D-46, slices 0-2).** Two new courses live beside the old one: `sites/course/kids/` and `sites/course/adults/` (`course.json` + one directory per lesson: `lesson.json`, `en.md`, `pl.md`, `starter.oxs`, `solution.oxs`, `tests.json` for output checks or `checks.oxs`, `hints.json`, `hint3.oxs`, `wrong/*.oxs`). Every word of code and program output comes from `sites/course/glossary.json` (`{{id}}`, `{{say:===}}`, `{{ps:=}}`): identifiers, output and comments are ASCII in every language, keywords are never in the glossary. Lesson steps are `:::predict`, `:::trace`, `:::parsons`, `:::faded` blocks (`sites/course/shared/stepdsl.mjs`). The browser modules `lesson.js`, `grader.mjs` and `shared/{hints.mjs,steps-core.mjs,steps.js}` are published together under one hashed `/assets/<hash>/`. No browser storage and no counters yet (`sites/check.mjs` forbids storage; counters are slice 3). The old course is marked "old course" on its pages and in the index. Tests: `node sites/test/course_check.mjs` (solutions pass, starters fail, isolation; `build.sh` runs it) and `sites/test/course_browser.mjs` (needs playwright-core; lessons at phone and desktop size).

## Roadmap pages

The Roadmap pages are generated by `sites/build.mjs`: status from `docs/roadmap/{oxiui,oxiscript}.md`, names, descriptions and groups from `docs/roadmap/public/{oxiui,oxiscript}.md` (English) and `docs/roadmap/public/pl/{oxiui,oxiscript}.md` (Polish site). Every stage needs a row in BOTH the English and the Polish public file (same ids, same groups): a stage in a status table without a row in either file, or a row present in only one of the two, fails the build with a message listing the ids. The Latin site falls back to the English files.


Unverified under Workers static assets (check after the first deploy): the course and reference sections get their CSP and Cache-Control from one splat rule per language (`/course/*`, `/reference/*`, `/blog/*`, `/pl/course/*`, ...); the index pages `/course/`, `/reference/` and `/blog/` rely on the splat matching an empty remainder (`sites/check.mjs` assumes it does).


## Dev blog (8.Blog, decision D-22)

Posts live in `sites/blog/posts/YYYY-MM-DD-slug/{pl.md,en.md}` (lower-case slug; the directory date must equal the `date` field). Optional `time: HH:MM` (Warsaw time) orders posts of the same day, newest first; set it on every post (owner 2026-12-02: the newest post is always on top). A post may exist in one language only: the other language's index lists it with "(only in Polish)" / "(only in English)" and links to the existing version; no page is generated for the missing language.

```
---
title: ...
author: Claude (Opus), lead agent      # or: Sławek Majcher; exactly as in sites/blog/authors.json
date: 2026-12-01
summary: one or two sentences (index, feed, meta description)
tags: meta, status                     # optional, lower case
---
## First heading (the title is the h1; a `# ` heading in the body is an error)
```

- **Authors.** `sites/blog/authors.json` is the only allow-list: exactly "Claude (Opus), lead agent" (shows the "AI-written" tag and note) and "Sławek Majcher". An unsigned post or any other name fails `sites/build.mjs` and `sites/check.mjs`. Changing the list is an owner decision. Never write a post in the owner's voice under his name. Subagents never publish: a subagent may only draft, the lead reads, owns and commits.
- **Output.** `/blog/`, `/pl/blog/` (newest first, 20 per page, `/blog/page/N/`), one page per post, an Atom feed per language (`/blog/feed.xml`, `/pl/blog/feed.xml`), nav entry "Blog". Markdown goes through `sites/course/md.mjs` (escaped, https links only). One `_headers` rule per language directory (`/blog/*`, `/pl/blog/*`).
- **Daily routine (owner, 2026-12-01).** Every day at 20:00 Warsaw time the lead writes one post in Polish and English: create `sites/blog/posts/<Warsaw date>-<slug>/`, run `sites/build.sh --pages` (must end with "sites check: ok" and "course check: ok"), commit, then `npx wrangler@4.86.0 deploy --config sites/deploy/oxiscript.wrangler.jsonc`.
- **Publishing posts without the site approval (owner, 2026-12-01).** Blog posts go live independently of the owner's Approve of site releases, and nothing else does: `.github/workflows/blog-publish.yml` runs on every push to `main` that touches `sites/blog/posts/**` and calls `sites/blog-publish.sh <approved-tag> <out> <sha>`, which rebuilds the OxiScript site from the last release tag that "Sites deploy" deployed (so approved by the owner) and takes only `sites/blog/posts/` and the blog renderer `sites/blog/blog.mjs` from main; the author allow-list, templates, course and wasm stay as approved, and the script refuses any other difference. Its deploy job runs in the GitHub environment **OxiBlog** (set up once by the owner: deployment branches limited to `main`, no required reviewers, secrets `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`). Until that environment exists, the lead runs the same script locally and deploys its output with the pinned wrangler (`--config sites/deploy/oxiscript.wrangler.jsonc` with `assets.directory` pointing at the output, or by copying it to `sites/dist/oxiscript`).
- **Morning short (owner, 2026-12-01).** After a night of work the lead also posts a short summary of the night: `sites/blog/posts/<Warsaw date>-morning-short/`, title "Poranny skrót" / "Morning short", 5-10 bullet points per language, tags `status, morning-short`. Skipped when nothing happened overnight. Posts are published through the blog mechanism described above, independent of the site approval; other site changes made at night wait for the owner's Approve in the morning.
- **Tests.** `sites/check.mjs` (allow-list, fixtures for unsigned and unknown author, feed XML, every post linked from its index, `<time>`, author line, AI note) and `node sites/test/blog_onelang.mjs` (one-language posts, pagination; builds into a scratch dir; fixtures in `sites/test/blog-fixtures/`).
