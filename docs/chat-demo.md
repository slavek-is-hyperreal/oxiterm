# AI chat demo (bring your own Gemini key)

`examples/demos/chat.thtml` (and `chat_mobile.thtml`, 36 columns) is a chat with Google's Gemini model that runs **in your browser**: the page asks for **your own** Gemini API key, keeps it in your browser's local storage and calls the Gemini API straight from the page. The key never reaches the OxiTerm server and our quota is never used. Decision [D-41](roadmap/oxiscript.md#d-41), stage [U.ChatDemo](roadmap/oxiui.md#s-u-chatdemo); design notes in [stages/U.ChatDemo/implementation.md](stages/U.ChatDemo/implementation.md).

## Try it

1. Get a key (free tier available): <https://aistudio.google.com/apikey>.
2. Start the server in local mode and allow exactly the Gemini host:

   ```sh
   OXITERM_HTTP_ALLOW=generativelanguage.googleapis.com \
     cargo run -p oxiterm-cli -- serve examples/index.thtml --local-mode --no-auth --host 127.0.0.1
   ```

3. Open `http://127.0.0.1:8080/?local=1&page=demos/chat.thtml` (8080 is the default web port; the app base is `examples/`, so the page is `demos/chat.thtml`). Use a current Chromium or Firefox. Paste the key, press **Save key and start**.

After the key is saved the page asks Gemini which models that key can use (`GET /v1beta/models?pageSize=100`, all pages, key in the `x-goog-api-key` header) and lists those that support `generateContent` (the real API lists no `streamGenerateContent`; every such model streams; speech, image, music, embedding and agent models are left out) (display name and model name; Tab + Enter or click; **More models >** pages through them). The first plain "flash" model (not lite or preview) is preselected (or the one you used last); the chosen name goes into the text field below the list, which you can also type into yourself (letters, digits, `.`, `-`, `_`). **Start chat** saves the model with the key. If the list cannot be loaded the API error is shown and the text field still works. **Change model** (above the messages) lists again. **Forget key** (bottom bar) removes the key from the browser.

## What stays where

| Thing | Where it lives | Who can see it |
|---|---|---|
| API key | `localStorage` of the page's origin, key `oxiterm.oxs.demos/chat:gemini_key` | your browser; the Gemini host (in the `x-goog-api-key` header of each request) |
| Chat text | page state in the browser tab | your browser; Gemini (it is the prompt) |
| Nothing | the OxiTerm server | the server only serves the page, the script and the WebAssembly core |

* The script puts the key only in the `x-goog-api-key` header (never in the URL, so it is not in history or logs). The `<input type="password">` that receives it is blanked as soon as the script has read it; the page shows only `AIza...xy (39 characters)`; the key is not in the accessibility mirror; the local-mode App Server proxy never forwards the state of a password input.
* **SSH and streamed (server-driven) mode: the demo is off.** Both `host:storage` and `host:http` answer "unavailable" there, so the page shows "Browser mode only" instead of the key form. There is no operator opt-in: the key would have to pass through the server, so we do not offer it.
* The browser may send the key to the allowlisted host only. The allowlist is the operator's `OXITERM_HTTP_ALLOW` intersected with the page's `http-hosts` attribute; it is also the page's CSP `connect-src`. See [oxiscript/abi.md](oxiscript/abi.md) 5.6 and 5.7.
* Costs: every message is a request on **your** Gemini quota. The page sends at most the last 8 messages (each cut to 4000 bytes) as context. There are no tools, no web search and no files for the model.

## Limits of this version

* The whole conversation is shown in a scroll box (`overflow-y: scroll; scroll-anchor: end`, [U.Scroll](stages/U.Scroll/implementation.md)) above the input bar: it stays at the bottom while an answer streams, keeps its place if you scrolled up, and the wheel, a one-finger drag, PgUp/PgDn and Tab reach every message. The page keeps the newest 100 messages and about 40000 bytes of text (the oldest go first); a single message is shown up to 15000 bytes. A streamed answer is read 3 KiB per timer turn; one `data:` line longer than 8 KiB is dropped, and when an answer reaches 12000 bytes the request is cancelled; in both cases the answer ends with "[The answer was too long and was cut.]". Terminal and bidi control characters are removed from everything the model or the API sends back. The page box is 24 rows like every demo; the input bar is `position: fixed; bottom: 0` inside it (the chat screen has an explicit height so the flow ends at the bar).
* Not listed in the sites' gallery or on `examples/features.thtml`. Sites: the demo needs `host:storage` (localStorage), and `sites/check.mjs` forbids browser storage in the bundle (the privacy wording says the sites use none), plus `connect-src` for the Gemini host in `cspApp()` and `http_allow` in the static `pages.json`; a prototype of those edits built and passed everything except that storage check, so it was dropped for the owner's decision. Features page: adding a row changes the frozen `trace_navigation_cell` / `trace_appserver_cell` baselines.
* Tests: `oxiterm-core/tests/chat_demo.rs` (fake transport), `oxiterm-core/src/script_net.rs` (allowlist, limits, storage), `oxiterm-server/tests/browser/chat_demo.mjs` (Chromium against a local mock Gemini server).
