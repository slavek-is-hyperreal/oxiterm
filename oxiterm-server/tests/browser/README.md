Phone-fix browser checks (not part of `cargo test`; Playwright is not a repo dependency).

Start a server (`oxiterm-cli serve examples/index.thtml --host 127.0.0.1 --port 2299 --web-port 8187 --no-auth`), then
`PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core OXI_BASE=http://127.0.0.1:8187/ node <script>`:

* `e2e.mjs [gui] [w h]`: overflow, tap navigation, IME focus inside the tap, `page=` never contains `..`, history back.
* `scroll.mjs <cell|gui> w h [page]`: swipe sends WheelDown only, tap still clicks.
* `press.mjs [gui]`: slow tap focuses the IME, long-press drag wire events.
* `fit.mjs w h` (`OXI_EXAMPLES=<dir>`, `DPR=2`): GUI mode, every ARIA element inside the canvas on every mobile page.
* `drag.mjs <cell|gui> go <hx> <hy>` (+ `FINAL=-1`) then `python3 emoji.py cell`: fast window drag vs a fresh full frame.
Chromium needs a short user-data dir; `lib.mjs` uses and deletes `/tmp/oxi-mob`.
* `chat_demo.mjs [--shots dir]` (U.ChatDemo): needs no server of yours; it starts a local mock Gemini server, `target/debug/oxiterm-cli` (build it first, after the wasm bundles) on free 127.0.0.1 ports with `OXITERM_HTTP_ALLOW=<mock>` and a recording proxy in front, then drives key entry -> stored -> streamed answer -> reload -> forget and checks that no request to the OxiUI server carries the key. Page scripts need a current Chromium: the old `chromium_headless_shell-1187` crashes on wasmi ("V8 process OOM"); the script uses `~/.cache/ms-playwright/chromium-1223` when present, `PLAYWRIGHT_CHROMIUM=<chrome>` overrides. Uses `TMPDIR`, kills what it starts by PID.
* `rive_gate.mjs [--shots dir] [--mode gui|local|both] [--reduced] [--strict]` (U.Rive): starts a fake App Server and `oxiterm-cli serve examples/index.thtml --local-mode` itself (`OXITERM_CLI=<binary>`, default `target/debug/oxiterm-cli`), plays `demos/rive.thtml` in streamed GUI and local mode and checks all four samples paint, a server-side key change and a click move the state machine, no request leaves the origin, the runtime is not loaded for a stub-only page; `--reduced` (reduced motion) and `--strict` (`OXITERM_STRICT_MOTION=1`) expect static frames. Chromium 1223 headless shell only.
* `tab_session.mjs`: starts a fake App Server, `oxiterm-cli serve examples/index.thtml --local-mode` (`OXITERM_CLI=<binary>`) and a page of another origin itself; checks which page loads resume a session (reload, reconnect) and which start one (link, new, opened and duplicated tab), the `opened` event of `?act=`, and that another page can neither frame nor steer the page. Chromium 1223 headless shell only.
