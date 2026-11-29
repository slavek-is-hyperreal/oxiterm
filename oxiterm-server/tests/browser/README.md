Phone-fix browser checks (not part of `cargo test`; Playwright is not a repo dependency).

Start a server (`oxiterm-cli serve examples/index.thtml --host 127.0.0.1 --port 2299 --web-port 8187 --no-auth`), then
`PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core OXI_BASE=http://127.0.0.1:8187/ node <script>`:

* `e2e.mjs [gui] [w h]`: overflow, tap navigation, IME focus inside the tap, `page=` never contains `..`, history back.
* `scroll.mjs <cell|gui> w h [page]`: swipe sends WheelDown only, tap still clicks.
* `press.mjs [gui]`: slow tap focuses the IME, long-press drag wire events.
* `fit.mjs w h` (`OXI_EXAMPLES=<dir>`, `DPR=2`): GUI mode, every ARIA element inside the canvas on every mobile page.
* `drag.mjs <cell|gui> go <hx> <hy>` (+ `FINAL=-1`) then `python3 emoji.py cell`: fast window drag vs a fresh full frame.
Chromium needs a short user-data dir; `lib.mjs` uses and deletes `/tmp/oxi-mob`.
