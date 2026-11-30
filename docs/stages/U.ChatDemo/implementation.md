# Stage U.ChatDemo: AI chat demo with the visitor's own Gemini key

Decision [D-41](../../roadmap/oxiscript.md#d-41). User-facing description: [../../chat-demo.md](../../chat-demo.md). Reference for the two new capabilities: [../../oxiscript/abi.md](../../oxiscript/abi.md) 5.6 (`host:storage@1`) and 5.7 (`host:http@1`).

## 1. What was built

| Piece | Where |
|---|---|
| `host:storage@1` IDL | `oxiscript/oxiscript-abi/idl/storage.idl`, `idl::STORAGE_IDL` |
| `host:http@1` IDL | `oxiscript/oxiscript-abi/idl/http.idl`, `idl::HTTP_IDL` |
| Providers, allowlist, limits, request state machine | `oxiterm-core/src/script_net.rs` (new; no edits in `oxiscript-runtime/lower/ir/rc/perf`) |
| Wiring into the page script controller | `oxiterm-core/src/script.rs` (`PageScriptEnv`, `set_env`, `take_http_outbox`, `http_deliver`, pump/tick/deadline) |
| `http-hosts="..."` on `<script>` | `oxiterm-renderer` (`ScriptTag::http_hosts`) |
| Browser side: `localStorage` backend, `fetch` bridge | `oxiterm-web/src/local_wasm.rs`, `oxiterm-web/src/local.rs`, `oxiterm-server/assets/index.html` (`runLocalHttp`) |
| Operator list, `pages.json` field, CSP `connect-src` | `oxiterm-server/src/local_mode.rs` (`OXITERM_HTTP_ALLOW`), `oxiterm-server/src/web.rs` |
| The demo | `examples/demos/chat.thtml`, `chat_mobile.thtml`, `chat.oxs` |

## 2. Design

**One rule: the key travels browser -> Gemini only.** Both capabilities are *browser-local-mode capabilities*:

* The providers are always registered, so a script that imports them still starts. Without a host environment (`PageScriptEnv::default()`: server-driven and SSH sessions) every call answers status `19`. The script sets `mode = "unavailable"` and the page shows a notice; the key form (`bind-show="mode=local"`) is never visible. No operator opt-in for streamed mode was built (it would route the key through the server); the page says so.
* A page must list them (`caps="ui,storage,http"`); the default capability set is unchanged (`ui`, `log`).

**`host:http` is a queue, not I/O.** `request` validates and appends a `HttpOut::Fetch` to an outbox; the embedder (`LocalSession::take_http`, then the page's `fetch`) performs it and reports `HttpIn::{Head, Data, End, Error}` through `LocalSession::http_event`. The core turns reports into `OnEvent(req, kind, status)` callbacks delivered between turns by `tick`, exactly like timers (`next_deadline` returns "now" while one is queued). Because a callback payload is at most 4 KiB and a host function can be called twice by the out-buffer protocol, the body is **pulled** with the idempotent `read(req, offset)`.

**Allowlist, three layers** (details in abi.md 5.7): core policy (`HttpPolicy`: exact origin, https only, no IP literals / userinfo / trailing dot / non-ASCII / other ports, operator list intersected with the page's `http-hosts`, URL rebuilt from parsed parts); CSP `connect-src` generated from the same env list; browser bridge (`redirect: "manual"`, `credentials: "omit"`, no referrer, no cache, origin re-check, hard timeout). A 3xx head is never delivered (error 4, fetch aborted).

**Limits** (`HttpLimits`): 4 in flight, 30 requests / 60 s, 64 KiB request body, 512 KiB response, 120 s timeout enforced by the host clock in `expire` (so it is deterministic and testable with a fake clock), 16 headers.

**Lifecycle safety.** Request ids are `epoch << 31 | handle` (below 2^51: exact in a JS number); an instance has its own epoch, so an answer for a replaced instance is ignored. Dropping an instance (reload, navigation) pushes its unfinished ids to a `retired` list that `take_http_outbox` turns into `Cancel`s. Every closure handed to `request` is released exactly once: on a refused request, on the last event, or on `cancel`.

**Storage** (`AppStorage`): namespace = page id without `.thtml` / `_mobile`, prefix `oxiterm.oxs.<ns>:`, caps 128 B key / 16 KiB value / 64 keys / 64 KiB per app, browser failures wrapped (private mode: in-memory fallback, `persistent() == false`).

**The page.** `chat.oxs` (about 680 lines) writes its own JSON (escape; a string-aware scanner that extracts every `"text"` member and decodes `\uXXXX` including surrogate pairs) and an SSE line buffer that survives chunks cut anywhere. It uses `streamGenerateContent?alt=sse` with the key in `x-goog-api-key`; the model name (editable, default `gemini-2.5-flash`) is restricted to `[A-Za-z0-9._-]` because it goes into the URL path; the last 8 messages (each at most 4000 bytes) are sent; errors are mapped to clear sentences (bad key, 401/403, unknown model, 429 quota, 5xx, network, timeout, redirect), the API's own message is appended cut to 160 bytes with the key redacted; on any failure the typed text goes back to the input. Page state written: `mode`, `screen`, `status`, `key_hint`, `persist_note`, `m1`..`m6`; the key itself is never in page state (`key_input` is blanked as soon as it is read; `key_hint` shows first 4 and last 2 characters). All actions (`save_key`, `forget`, `send`) are script `on_action` handlers, so none of them is ever dispatched to an App Server.

Layout: header, the first screen (intro, link `open:https://aistudio.google.com/apikey`, password input, model input, save button), or the conversation (six message slots `m1..m6`, newest at the bottom) with a **fixed bottom bar** (`position: fixed; bottom: 0; z-index: 3`) holding the input, Send and Forget key. There is no list setter in `host:ui@1`, hence fixed slots instead of `<for>`.

Extra hardening found while tracing the key: the local-mode events proxy builds its state snapshot from every bound key; `scan_page` now drops keys bound by `type="password"` inputs (`local_mode.rs`).

## 2b. Findings about the 8.S1 local mode (fixed or noted here)

* **Fixed:** `oxiterm-server/assets/index.html` built the page index for `LocalApp` without `scripts`, so no `<script src>` page ever got its `.oxs` in the browser ("failed to load script: blocked"; only native tests had run page scripts in local mode). It now passes `scripts`, and logs the script error to the console (`LocalApp::script_error`).
* **Noted:** running any page script (also `examples/oxs-counter`) crashes the old `chromium_headless_shell-1187` renderer ("V8 process OOM (Zone)"); Chromium 1223 is fine. `chat_demo.mjs` uses `chromium-1223` when present (`PLAYWRIGHT_CHROMIUM` overrides). Not investigated further: a real-browser check of 8.S1 on old Chromium builds is still open.
* `position: fixed; bottom: 0` anchors to the **parent box**, not to the viewport (fixed = absolute in the parent); the bar therefore lives inside the 24-row page box.

## 2c. Model list: what the real API sends (2026-11-30, owner's key)

`GET /v1beta/models?pageSize=100` answered 200 with 31 KB, **65 models in one page, no `nextPageToken`**, pretty printed. Per model: `name`, `version`, `displayName`, `description` (up to 129 characters), `inputTokenLimit`, `outputTokenLimit`, `supportedGenerationMethods`, `temperature`, `topP`, `topK`, `maxTemperature`, `thinking`. Only 49 offer `generateContent`; **none lists `streamGenerateContent`** (it is implied), so the first version, which filtered on `streamGenerateContent`, found nothing, and its byte-by-byte JSON walk (~300 fuel per byte) ran past the 10M fuel limit of one call: the production banner "Script error". A copy of the real answer is the fixture `oxiterm-core/tests/fixtures/gemini_models_real.json` (it contains no key).

Fix: the list is requested as a stream and read from a timer, 3 KiB per turn (`pumpList`), each slice split on the `"models/` marker (a marker after a backslash is text, not a model), at most 4 KiB carried over, 200 models kept, 5 pages; about 1M fuel per turn. A broken or empty answer ends in "type a model name" with the text field working. `host:http`: finished requests are no longer reaped when an event is delivered (a script may read the body after the last event). The diagnostic banner is now out of the flow (`position: absolute`, top left, as wide as the page) and, in the local mode (an environment is plugged in), states the reason instead of "Script error".

## 3. Tests

| Test | What it covers |
|---|---|
| `oxiterm-core/src/script_net.rs` unit tests (26) | allowlist: exact host, suffix/prefix look-alikes, case, trailing dot, userinfo (all four placements), IP literals (dotted, hex, decimal, short, IPv6), other ports, bad ports, http/other schemes, backslash/space/fragment/control/CRLF, IDN (Unicode refused, punycode accepted, homoglyph), strict entries, loopback flag, page list only narrows, headers (forbidden, CRLF, non-ASCII, duplicates, count, size), redirects (301/302/303/307/308 never surface), response size, timeouts + cancel, in-flight and rate limits, cancel, stale epoch ids, dropped instance retires fetches, data before head, idempotent `read` with char-boundary chunks, storage namespaces (incl. `_mobile` sharing and foreign keys), quotas, key count, failing backend |
| `oxiterm-core/tests/chat_demo.rs` (8) | the real page + script on an `EventLoop` with a fake transport: server-driven mode (nothing stored, nothing sent, `mode=unavailable`), http without operator list, page/operator lists must both name the host, key entry -> stored -> request (URL, header, JSON body, escaping, history) -> streamed answer split mid-line / mid-escape / surrogate pair -> forget (storage cleared, fetch cancelled), mobile variant shares the key, API errors (400 bad key, 429, 404, 503, key redaction), network error / redirect / host-side timeout, navigation aborts in-flight requests |
| `oxiterm-server` unit tests | `OXITERM_HTTP_ALLOW` normalisation + `pages.json` field, CSP `connect-src`, password keys not in the proxy snapshot |
| `oxiscript-abi` | both IDLs parse with the expected wasm signatures |
| `oxiterm-server/tests/browser/chat_demo.mjs` | Chromium against a local mock Gemini server (CORS preflight, SSE with pauses and mid-line cuts) behind a recording proxy: key entry, stored in `localStorage`, message, answer visible while still streaming, reload keeps the key, forget; no request to the OxiUI server contains the key; key not in the ARIA mirror |

## 4. Not done / left

* **U.Scroll**: no stick-to-bottom or box scrolling. The newest six messages are shown, each cut to its last 500 bytes; a long conversation does not scroll.
* **Sites gallery: NOT DONE.** Needs (a) `chat` in `GALLERY` + i18n (en/pl/la), (b) `scripts` and `http_allow` in the static `app/pages.json`, (c) `connect-src https://generativelanguage.googleapis.com` in `cspApp()` for the oxiui site, and (d) an owner decision: the bundle then contains `localStorage` and `sites/check.mjs` check 7 ("no Web Storage", privacy wording) fails. A prototype of a-c built and passed all other checks; it was reverted.
* **`examples/features.thtml` row: NOT DONE**: it changes the frozen traces `trace_navigation_cell` and `trace_appserver_cell` (not blessed). The mobile features page is already full (24 rows).
* **Operator opt-in for streamed mode**: deliberately not built (see 2).
* `host:ui@1` cannot set lists, so messages are six fixed slots; when `host:ui` grows list state the page can use `<for>`.
* No model-list call: the model is a text field with a default; an unknown model gives a clear error.
* Gemini's API shape (SSE, `x-goog-api-key`, `candidates[].content.parts[].text`, error JSON) is from the public documentation and is only exercised against the mock here: the owner's real-key trial is the first contact with the live API.

## Streaming reads after the BAD ACTOR of 2026-11-30

The answer is no longer drained in one callback (32 KiB reads in a loop). `onEvent` reads one slice of at most 3 KiB inline and queues the rest on a 1 ms timer (`pumpStream`, like `pumpList`); the newline search runs on the slice only (`split`), a pending line is capped at 8 KiB (longer: dropped to the next newline, note shown), and at 12000 bytes of answer the request is cancelled and the answer is closed with a visible note. `cleanBytes` strips C0/C1/DEL and bidi controls from every decoded JSON string. See [../U.Scroll/bad-actor-2026-11-30.md](../U.Scroll/bad-actor-2026-11-30.md).
