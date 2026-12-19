# THTML — Terminal HTML Language Reference

THTML (Terminal HTML) is OxiTerm's declarative markup language used to build server-side rendered TUI (Terminal User Interface) applications. It is a subset of XML with a strict tag structure and a small, specialized dictionary of attributes.

---

## 1. Document Structure

Every THTML document is parsed into a tree of nodes, where the default, implicit root is the `<screen>` node. An optional `<style>` block containing TCSS styling rule definitions can appear anywhere in the document (usually at the beginning).

```html
<!-- Optional style block -->
<style>
  .btn { border-style: single; border-color: #4ade80; }
  .header-text { fg: #38bdf8; height: 1; }
</style>

<!-- UI components tree -->
<box style="flex-direction: column; width: 80; height: 24; bg: #0f172a;">
  <text class="header-text">Welcome to OxiTerm!</text>
</box>
```

Files must not contain elements specific to browser HTML, such as `<!DOCTYPE>`, `<html>`, `<head>`, or `<body>`.

**Client modes.** The same file is rendered for three kinds of clients: a terminal or the browser cell canvas (cells; the default), a display-list GUI client (`?gui=1`; a web client opts in with the `0x12` capability message, bit 0 = display list, bit 1 = wire v3 with proportional glyph runs; see [ARCHITECTURE.md](ARCHITECTURE.md) section 7b) and browser local mode (`?local=1`, the core runs in the page). GUI-only TCSS lives in `@media (render: gui)` blocks and is ignored by terminals; the THTML markup itself does not change between modes.

---

## 2. Supported Tags

OxiTerm supports nine tags (`<screen>` root plus 8 child tags), plus the table tags `<table>`, `<tr>`, `<th>`, `<td>` (see §14). Using an unknown tag will cause a document parsing error.

| Tag | Role | Children | Notes |
|---|---|---|---|
| `<screen>` | Implicit root | Any | Created automatically by the parser, never written directly. |
| `<box>` | Layout container | Any | Equivalent to HTML `<div>`. Operates as a Flexbox container by default. |
| `<text>` | Inline text | None (text only) | Displays text content. Supports Unicode, double-width characters (CJK), and emojis. Wraps onto multiple rows with `wrap: word` (see TCSS reference). |
| `<input>` | Text field | None | Used to collect user input. Requires the `bind-value` attribute. |
| `<button>` | Interactive button | None (text only) | Focusable keyboard node; triggers the action defined in `event-htmx`. |
| `<img>` | Image or animation | None | Displays SVG, PNG, JPG files, Lottie animations (`.json`) and Rive animations (`.riv`, see §4a). |
| `<video>` | Video player | None | Play video files smoothly in the background. Requires `ffmpeg` in the system. |
| `<for>` | Loop template | One template child | Repeats its child once per element of a `List` state value named by the `each` attribute (see §4). |
| `<diagram>` | Diagram renderer | None | Renders Mermaid flowcharts as character cell grids with `minimap`, `crop`, or `fit` modes (see §12). |
| `<table>`, `<tr>`, `<th>`, `<td>` | Table | `<tr>` in `<table>`, `<th>`/`<td>` in `<tr>` | Rows and cells with columns that line up, per-cell classes and alignment, a data-bound form fed from a `List` state key, a sticky head row. Lowered to boxes and text by the parser; the whole of §14. |
| `<canvas>` | Pixel drawing surface | None | A picture the page's OxiScript program draws (`host:canvas@1`). Parsed as an `<img>` with the reserved source `canvas:`. At most one per page (see §4b). |
| `<script lang="oxs">` | Page script | None (source text or `src`) | Not a node: removed from the markup before parsing, never laid out or drawn. Runs an OxiScript program against the page's state (see §4c). |

> [!NOTE]
> Any tag can be self-closing (ending with `/>`, e.g. `<img />`, `<diagram />`, `<text bind-state="msg" />`). A self-closing tag contains no children or inner text content, so `<text />` is useful with `bind-state`, while `<for />` is semantically invalid because `<for>` requires a child template.

---

## 3. Universal Attributes

The following attributes can be applied to any node type:

| Attribute | Value Type | Description |
|---|---|---|
| `id` | Text | Unique identifier of the node in the tree. Used by the CSS `#id` selector. |
| `class` | Text (space-separated) | TCSS style classes. Applied in the order they appear in the stylesheet. |
| `style` | TCSS Style | Inline style declarations (semicolon-separated). Have the highest priority in the cascade. |
| `event-htmx` | Action text | Action (or sequence of actions) triggered when the element is clicked or when `Enter` is pressed. |
| `bind-state` | State key | Reactively displays the current value of the associated key from `StateManager` as text content. |
| `bind-show` | Condition text | Conditionally hides/shows the node. Hidden nodes are completely removed from the layout. |
| `draggable` | `"true"` / `"false"` | Enables mouse pointer dragging for the element. |
| `drag-handle` | `"true"` / `"false"` | Designates the node as an explicit drag handle for itself or an ancestor draggable container. |
| `drag-bounds` | `"parent"` (default) / `"none"` | Where a dragged element may go. `parent` keeps it fully inside its parent on all four sides (left/top >= 0, the element including its own margins ends at most at the parent edge; an unsized wrapper that is too small to hold it is skipped and the nearest ancestor that fits is used, the page at last; an explicitly sized parent that is smaller than the element pins it to 0). `none` only keeps left/top >= 0. |
| `drag-state-x` | State key | State key (Int) reactively updated with the horizontal position or offset during dragging. |
| `drag-state-y` | State key | State key (Int) reactively updated with the vertical position or offset during dragging. |
| `event-drag-end` | Action text | HTMX action(s) triggered when the pointer is released after a drag operation. |
| `bind-width` | State key | Reactively synchronizes the element's width (in terminal columns) with the state value. Seamlessly triggers CSS/spring transitions if declared. |
| `bind-height` | State key | Reactively synchronizes the element's height (in terminal rows) with the state value. Seamlessly triggers CSS/spring transitions if declared. |
| `bind-top` | State key | Reactively synchronizes the top offset inset with the state value. |
| `bind-left` | State key | Reactively synchronizes the left offset inset with the state value. |
| `bind-opacity` | State key | Reactively synchronizes opacity (0.0 to 1.0) with the state value. |
| `bind-z-index` | State key | Reactively synchronizes the stacking context layer (`z-index`) with the state value. |

---

## 4. Tag-Specific Attributes

| Tag | Attribute | Description |
|---|---|---|
| `<img>`, `<video>` | `src` | **Required.** Relative path to the resource file (relative to the directory containing the `.thtml` file). Paths are checked for Path Traversal attack attempts. |
| `<img>`, `<video>` | `style` / TCSS | **Required.** Must declare explicit `width` (>0) and `height` (>0) inline or via TCSS class. Omission triggers a parsing error. |
| `<img>`, `<video>` | `alt` | Textual description of the media element. It is the accessible label in `--a11y` mode and in the ARIA mirror (`0x37`) that GUI web clients (`?gui=1`) get, where the media node has role `img`; it is not painted. |
| `<img>` (`.riv`) | `artboard`, `state-machine`, `animation`, `fit`, `rive-inputs` | Rive playback, see §4a. |
| `<input>` | `placeholder` | Helper text displayed in the field when the input buffer is empty. |
| `<input>` | `name` | Machine name of the input field, used as a label in the Accessibility Tree. |
| `<input>` | `bind-value` | State key in `StateManager` where the typed text is saved **in real-time** (on every keystroke). |
| `<input>` | `type` | Input type. When set to `"password"`, each character is displayed as a mask glyph (`*`) in the terminal. The actual value stored under `bind-value` is always the raw text, never masked. |
| `<for>` | `each` | Name of a `List` state key. The `<for>` node's single template child is cloned once per list item; the literal `{item}` inside the template's text is replaced with that item's value. The list re-expands reactively when the state changes. The template itself is never drawn (an absent or empty list shows nothing), and the generated items stack in a column by default; a `for { flex-direction: row; }` rule makes them a row. |
| `<table>` | `rows`, `row-action`, `max-col` | Data binding and column cap, see §14. |
| `<th>`, `<td>` | `align`, `width` | `align="left\|right\|center"`; `width` is a fixed column width in cells (§14). |
| `<canvas>` | `width`, `height` | Size of the drawing surface in **pixels**, not cells (default 160 x 100, see §4b). The box in cells comes from `style` / TCSS. |
| `<canvas>` | `alt` | Accessible label, and the text fallback `[canvas: alt]` on archaic levels (default `drawing`). |
| `<script>` | `lang`, `src`, `caps`, `state-keys`, `http-hosts` | Page script, see §4c. `lang="oxs"` is required; give `src` or an inline body. |

### 4a. Rive animations (`<img src="x.riv">`)

The GUI web client (`?gui=1`) and browser local mode (`?local=1`) play real `.riv` files with the official runtime
(`@rive-app/canvas` 2.50.0, MIT, vendored at `/oxiui/vendor/`, loaded lazily the first time a `.riv` node is on
screen). Cell mode (the default web client), SSH and every other output keep a terminal fallback: the procedural
toggle widget drawn in half-block cells. The same fallback is drawn for a `.riv` that fails the server's header
check (a stub, a truncated or oversized file, a file of another format version).

```html
<img src="assets/rive/light_switch.riv" state-machine="Switch" rive-inputs="On=lamp" fit="contain"
     alt="A light switch" style="width: 14; height: 6;" />
```

| Attribute | Meaning |
|---|---|
| `artboard` | Artboard to show (default: the file's default artboard). |
| `state-machine` | State machine to run. Without it the artboard's first linear animation plays. |
| `animation` | Linear animation to loop when no `state-machine` is named. |
| `fit` | `contain` (default), `cover`, `fill`, `fit-width`, `fit-height`, `none`, `scale-down`. |
| `rive-inputs` | State-machine inputs bound to page-state keys: `Input=key; Other=key2` (at most 16). The server (App Server, `event-htmx` replies, OxiScript, `POST /sessions/{id}/patch`) changes the key, the animation follows. A boolean input takes a `true`/`false` (or 0/non-0) value, a number input a number, a trigger fires whenever its key changes (not at load). |

Pointer events (hover, press, release) inside the node go to the state machine itself, so a Rive listener (a click
that flips a switch) works without any round trip. Input values are applied only when they *change*, so a click
inside the animation is not undone by the next frame carrying the old key value.

Rules and limits:

* A bound key is sent to the browser only when a page could show it anyway: never a `_`-prefixed (reserved) key, never a
  key a `type="password"` input binds, only a boolean or a number (a `"true"` / `"3"` string counts), and only while
  the node is on screen (hidden by `bind-show`, scrolled out of a box or off the page: nothing is sent). Keys must be plain identifiers
  (`A-Z a-z 0-9 _ . -`, up to 64 characters).
* Files: only from the app directory, at most 4 MiB, and the header must pass `oxiterm_proto::riv::validate`
  (magic `RIVE`, file-format major version 7, a sane property table, and a body that starts with the `Backboard` object every exported file starts with; so a hand-made stub with a valid-looking header is refused too). Anything else is not sent to the browser.
* No network from the runtime: the wasm is loaded from the page's own origin (`oxiui/vendor/rive.wasm`), the runtime's CDN
  fallbacks, threaded build and script network access are switched off, and the page's `connect-src` does not allow others.
* `prefers-reduced-motion: reduce` in the browser, or the operator's `OXITERM_STRICT_MOTION=1`, shows a static frame:
  nothing plays and no input value is applied (strict mode additionally sends none; in local mode the server puts the flag in `pages.json` and the page enforces it, since the core runs in the browser there).
* Samples to try: `examples/assets/rive/` (rive-runtime test files, MIT; `examples/demos/rive.thtml` plays all four).

### 4b. Canvas (`<canvas>`)

A `<canvas>` is a picture the page's OxiScript program draws pixel by pixel (lines, rectangles, circles, text,
single pixels) through the `host:canvas@1` interface; the full API is in `docs/oxiscript/abi.md` section 5.8 and
`oxiscript/oxiscript-abi/idl/canvas.idl`. The page needs a script (§4c) whose `main` takes a `Canvas`.

```html
<script lang="oxs" src="canvas-ball.oxs" caps="canvas" />
<canvas width="320" height="200" alt="A bouncing ball drawn by an OxiScript program"
        style="width: 64; height: 25;" />
```

(The whole page is `examples/canvas-ball.thtml`, the program `examples/canvas-ball.oxs`.)

| Attribute | Meaning |
|---|---|
| `width`, `height` | Size of the **drawing surface in pixels**, not cells. A missing or unparsable value is 160 (width) or 100 (height); each side is then clamped to 1..=640 (so `0` becomes `1`) and the area to 307200 pixels by shrinking the height (`640 x 640` becomes `640 x 480`). The program reads the result with `canvas.width()` / `canvas.height()`. |
| `style` / TCSS `width`, `height` | Size of the **box in cells**, like an image. Each side you leave out is filled in from the pixel size (below), so a `<canvas>` never needs a TCSS size. |
| `alt` | Accessible label (the node has role `img`, as for `<img>`) and the text fallback of archaic levels (default `drawing`). |

Rules and limits:

* **Pixels versus cells.** `width="320"` says how many pixels the program can draw on; `style="width: 64"` says how
  many columns the picture takes on screen. They are independent: the surface is scaled to the box. Without a TCSS
  size the box is one column per 4 pixels (`pixel width / 4`, clamped to 8..=64) and rows at half that ratio, because a
  half-block cell shows 1 x 2 pixels: `ceil(cols * pixel height / (2 * pixel width))`, clamped to 1..=64. So a
  `<canvas/>` is 40 x 13 cells, `320 x 200` is 64 x 20 and `640 x 640` (a 640 x 480 surface) is 64 x 24.
* **One canvas per page.** A second `<canvas>` is a parse error (`at most one <canvas> per page`); the canvas belongs
  to the page's one script. A page whose script never draws shows a black box.
* **Only `<canvas>` names the canvas.** `canvas:` is a reserved `src` scheme. An author-written `src="canvas:"` on any
  element (`<img>` or another tag) is refused when the page is validated: ``THTML Validation Error: `canvas:` is a
  reserved src scheme; use the <canvas> element``.
* **Not in a `<for each>`.** A `<canvas>` inside a `<for each>` template is refused when the template is expanded
  (`a <canvas> cannot be repeated by a <for> template (one canvas per page)`); every clone would cost a full downsample
  of the surface on each render.
* **Capability.** Capabilities are asked for, never taken: the default set of a page script is `ui` and `log` only, so
  a drawing page must name `canvas` in `caps` (for example `caps="ui, log, canvas"`). A script whose `main` takes a
  `Canvas` on a tag without `canvas` in `caps` (no `caps` at all, or `caps="ui"`) is refused at load with `OXS-E0400`.
  An explicit `caps` list replaces the default, so `caps="canvas"` alone (as in `canvas-ball.thtml`) leaves the script
  without `ui` and `log`.
* **Frames.** The program registers `canvas.on_frame(cb)`; the page host delivers a frame about every 33 ms (30 per
  second), `frame` counting from 0, and republishes the picture only when something was drawn. Same program, same
  pixels on every host.
* **Limits per frame** (one guest entry: `main` or one callback): at most 4096 draw calls, 16 x the canvas area in
  charged pixels, `text` at most 256 characters at scale 1..=8. Anything over is dropped and counted
  (`canvas.dropped()`), never a trap. The pixel cost is also charged as fuel (one unit per 4 pixels) inside the page
  script's normal budget (§4c).

What each client shows:

| Output | Result |
|---|---|
| SSH and the web clients (cell client, `?gui=1`, `?local=1`) at the modern level A0 | The surface reduced to `cols x 2*rows` pixels with an integer box filter and printed as half blocks (foreground = upper pixel, background = lower). The picture is part of the cells, so every client shows it. |
| Archaic levels A1 to A5 (`docs/archaic.md`) | No picture: the text `[canvas: alt]` in printable ASCII, cut to the box (other characters become `?`). The page script keeps running. |
| Before the first frame, or when nothing was drawn | A black box. |

Pixel-exact output to a browser `<canvas>` is not provided yet; browsers receive the same half-block cells.

### 4c. Page scripts (`<script lang="oxs">`)

An OxiScript program attached to the page runs next to it, in the same session (in the browser in local mode),
reads and writes page-state keys, answers `event-htmx` actions and runs timers. The language is documented under
`docs/oxiscript/`; the page-side interface is `host:ui@1` (`docs/oxiscript/abi.md` section 5.5). The counter page
`examples/oxs-counter.thtml` with `examples/oxs-counter.oxs` is a complete example.

```html
<script lang="oxs" src="clicks.oxs" caps="ui" state-keys="clicks" />
<box event-htmx="click"><text bind-state="clicks">0</text></box>
```

```oxs
import { Ui } from "host:ui";

function bump(ui: Ui): void {
  const cur = ui.get_i64("clicks");
  let next: i64 = 1i64;
  if (cur.kind === "ok") {
    next = cur.value + 1i64;
  }
  ui.set_i64("clicks", next);
  ui.request_render();
}

export function main(ui: Ui): void {
  ui.set_i64("clicks", 0i64);
  ui.on_action("click", (_action: string) => {
    bump(ui);
  });
}
```

| Attribute | Meaning |
|---|---|
| `lang` | **Required**, must be `"oxs"` (anything else is a parse error). |
| `src` | Path of the `.oxs` file, relative to the page; `.oxs` only, at most 512 KiB, no hidden path segments, no symlinks. Give `src` **or** an inline body (`<script lang="oxs">...</script>`), not both and not neither. A `</script>` inside a string, template or comment of the body does not end it. |
| `caps` (alias `allow`) | Comma-separated capabilities the page grants: `ui`, `log`, `canvas`, `storage`, `http` (also `host:ui`, `host:ui@1`, ...). Omitted: `ui` and `log` only (a drawing page must name `canvas`). A list **replaces** that default, and a script whose `main` takes an interface that is not granted is refused at load with `OXS-E0400`. `storage` and `http` must always be named (local mode only, see below). |
| `state-keys` (alias `keys`) | Comma-separated page-state keys the script may see and write beyond its own (see below). |
| `http-hosts` (alias `hosts`) | Comma-separated hosts `host:http@1` may reach (see below). |
| `rust` | Comma-separated Rust crate names the script may import with `rust:` (`rust="regex, json"`); letters, digits and `_ - . /` only (anything else fails the page parse). This is the page's conscious opt-in, like `[rust] crates` in `oxi.toml` (see `docs/oxiscript/grammar.md`); without it a `rust:` import is refused (`OXS-E0412`). The operator can forbid linked crates for every page with the environment variable `OXITERM_FORBID_RUST_CRATES` (any value but empty, `0`, `false`), whatever the tag says. |

Attribute values must be quoted. Any other attribute (for example `limits=`) fails the whole page parse (`unknown
attribute ... on <script> tag`), so a page cannot raise its own limits. At most **one** script per page: a second tag
is not a parse error but shows the diagnostic banner `OXS-E0433: a page has 2 <script lang="oxs"> tags; at most one is
supported` (the number is the tag count) and nothing runs.

Rules and limits:

* **State.** `ui.get_*` / `ui.set_*` (`i64`, `bool`, `str`) work on page-scoped keys, which are copied to the page
  state so `bind-state`, `bind-show`, `bind-width` and `<for>` see them. State from outside (App Server patches,
  `event-htmx` actions, `<input bind-value>`, drag keys) is **not** visible to the script unless `state-keys` lists
  the key (the list also confines `set_*`; outside it the status is `2`, denied) or, when `state-keys` is omitted, the
  script declares it with `ui.watch(key)` / `ui.on_change(key, cb)`. Keys that start with `_` (session metadata such
  as `_username`, `_app_token`) are always denied. Quotas per page: 256 keys, 64 KiB of state, 16384-byte strings,
  64 timers, 64 actions, 64 watchers; over a quota the status is `18`.
* **Actions.** An element's `event-htmx="name"` goes to `ui.on_action("name", cb)` and/or an `@host export function
  name()` of the script (optionally with one `string` argument), ahead of the App Server. If the page declares a
  script that is not alive (it trapped, or failed to load) every action except page navigation is swallowed and the
  banner stays: nothing falls through to the App Server with the page state.
* **Timers and `on_change`.** `set_timeout`, `set_interval` (a nested re-arm waits at least 4 ms) and `on_change` are
  delivered between turns, never inside another call; a turn runs at most 64 callbacks and 30,000,000 fuel.
* **Write order.** The last write in the defined event order wins. Within a step, queued input events run first in
  arrival order, then `tick` (`on_change` callbacks, then due timers). A script turn writes back only the keys it set,
  never ones it did not touch, and `on_change` never fires for the script's own writes. Server and local mode run
  the same sequence.
* **Hot reload.** Editing the `.thtml` or the referenced `.oxs` reloads the script: the new program replaces the old
  atomically (old timers, watchers and closures are dropped, page state is kept). If it does not compile or its
  start-up fails, the previous program keeps running and a red banner (`#oxs-diagnostic-banner`) at the top of the
  page shows the error. A trap at run time poisons the instance and shows the banner too; the session lives on.
* **Budget (8.Lim).** A page script runs with the shared-host defaults: 10,000,000 fuel per call, 30,000,000 per
  pump, 16 MiB of memory, no wall clock. `@limits(...)` on `main` may ask for **less**. Asking for more, or for
  `fuel: "unlimited"`, is refused at load with `OXS-E0432` (on a reload the old instance stays). Page scripts never
  get unlimited fuel.
* **`storage` and `http` (browser local mode only).** `host:storage@1` keeps small strings in the browser's
  `localStorage` (key at most 128 bytes, value 16 KiB, 64 keys and 64 KiB per page namespace). `host:http@1` sends
  HTTPS requests to an allowlist: the operator's `OXITERM_HTTP_ALLOW` intersected with the page's `http-hosts`; a
  page with no `http-hosts` reaches nothing, redirects are never followed, at most 4 requests are in flight, 30 per
  minute, 64 KiB request and 512 KiB response. In a server session or over SSH both answer status `19`
  (unavailable). See `docs/oxiscript/abi.md` sections 5.6 and 5.7 and `examples/demos/chat.thtml`.
* **Where it runs.** In a server session the script runs in that session's core, in `?local=1` in the browser, with
  the same state and frames. Local mode ships every page and script it indexes to the browser: keep secrets out of
  scripts.

---

## 5. `event-htmx` Actions

The `event-htmx` attribute supports a single action or a sequence of actions. Instructions are executed from left to right. Both **semicolon** (`;`) and **comma** (`,`) can be used as instruction separators.

| Action Format | Effect | Example |
|---|---|---|
| `inc:key` | Increments the integer state (Int) value by 1 | `event-htmx="inc:counter"` |
| `dec:key` | Decrements the integer state (Int) value by 1 | `event-htmx="dec:counter"` |
| `toggle:key` | Flips the boolean state (Bool) value | `event-htmx="toggle:sidebar_open"` |
| `set:key=value` | Sets the state (Str) to the specified text | `event-htmx="set:tab=settings"` |
| `append:key=value` | Appends the specified text value to a list state (List) | `event-htmx="append:logs=new_event"` |
| `clear:key` | Resets state to the default value for its type (`0`, `false`, `""` or `[]`). **No-op if the key does not already exist in the state** — it does not create a new entry. | `event-htmx="clear:counter"` |
| `open:URL` | Opens the URL in the system default browser. **Web sessions only** — on SSH sessions this action is silently ignored (a warning is logged). Only `http` and `https` schemes are permitted; other schemes are rejected. | `event-htmx="open:https://example.com"` |
| `file.thtml` | Switches the current application screen to another `.thtml` file | `event-htmx="dashboard.thtml"` |
| `custom_action` | Dispatches action and state payload to the external App Server, receiving optional state patches | `event-htmx="validate_form"` |
| `action1;action2` | Executes multiple actions sequentially | `event-htmx="set:tab=x;inc:views"` |

> [!NOTE]
> Navigating to another `.thtml` page **preserves** all state collected in the session `StateManager` cache. Similarly, custom actions dispatched to the App Server can return JSON state patches to update active session states in real-time.

---

## 6. `bind-show` Conditions

The `bind-show` attribute is used to reactively hide interface elements. Nodes whose conditions evaluate to `false` are completely excluded from Taffy layout calculations (they consume no space in the terminal).

| Condition Syntax | Condition is `true` when: |
|---|---|
| `bind-show="key"` | The associated key has a boolean value of `true`, a non-zero integer (Int != 0), a non-empty string (Str != "" and Str != "false"), or a non-empty list. |
| `bind-show="key=value"` | The text representation of the state value under this key is exactly equal to `"value"`. If the state value is a `List`, the condition is satisfied if the list contains the element `"value"`. |
| `bind-show="key=false"` | The associated key value is falsy or **the key does not exist in the state**. |
| `bind-show="key=true"` | The associated key value is truthy. If the key does not exist, `false` is returned. |

> [!IMPORTANT]
> If a state key does not exist in the session cache, all condition formats (except `key=false`) evaluate to `false` by default. Using `bind-show="menu=false"` allows a panel to be visible by default at session startup, before the state is initialized by any actions.

---

## 7. Layout & Sizing Model

### 7.1 Box model: border-box

OxiTerm calculates element dimensions using the **border-box** model (`engine.rs` uses Taffy's default `BorderBox`). This means declared `height` and `width` include the **border and padding**, not just the inner content.

Consequence for borders: an element with `border-style` reserves 1 row for the top border and 1 row for the bottom border:

| Declaration | Border Rows | Content Rows |
|---|---|---|
| `border-style: single; height: 3` | 2 | **1** |
| `border-style: single; height: 5` | 2 | 3 |
| `border-style: single; height: 1` | 2 | **−1 → collision** |

> [!WARNING]
> An element with a border **cannot** have `height: 1` or `height: 2` — borders alone consume 2 rows, leaving no space for content and causing border lines to collide with adjacent elements. The minimum sensible height for a bordered element is `height: 3` (1 content row). The same rule applies to width: `width` with a border must be $\ge 2 + \text{content width}$.

Similarly for width: a class like `.btn { border-style: single; padding-left: 1; padding-right: 1; }` consumes 2 (border) + 2 (padding) = 4 columns before content appears.

### 7.2 Rigidly Sized Containers Must Fit Children

A container with an explicit `height` (e.g., `height: 7`) **does not expand** when its contents are taller — children will overflow outside its borders. Authors must calculate the total height:

```
container height ≥ top_border(1) + Σ(children heights + their margins) + bottom_border(1)
```

Example: A bordered bar containing a progress row (`height: 1`), margin (`margin-top: 1`), and a row of `.btn` buttons (`height: 3`):
```
border(1) + progress(1) + margin(1) + buttons(3) + border(1) = 7
```
Such a container must have `height: 7`, no less.

> [!IMPORTANT]
> Remember that `.btn` (and any bordered element) occupies **3 rows**, not 1. The most common layout error is counting a button row as 1 row. If you do not want to calculate heights manually, omit `height` or use `flex: 1` — the container will adapt to its content automatically.

### 7.3 Text Width and Wrapping

By default (`wrap: none`), a `<text>` node gets a width equal to its character glyph count and **never shrinks** — in a narrow container, it pushes the parent or overflows past the right border. This is intentional (it prevents clickable text from collapsing into 1 column), but means long unwrapped text breaks the layout.

With `wrap: word`, text breaks across multiple lines, but **only at spaces (word boundaries)** — the longest single word determines the minimum width and is not broken.

| Scenario | Behavior |
|---|---|
| Short text, `wrap: none` | Single line, width = glyph count |
| Long text with spaces, `wrap: word` | Wraps at spaces onto multiple lines |
| Long **single token** without spaces (e.g., URL), `wrap: word` | **Does not wrap** — tokens longer than container overflow right border |

> [!WARNING]
> `wrap: word` will not break a long URL or single token without spaces — wrapping occurs only at spaces (word boundaries). To fit a long token, **constrain the container** (e.g., give the parent an explicit `width` smaller than available space) so that the token has visible margins. Do not expect `wrap: word` to break tokens automatically.

### 7.4 Page Vertical Budget

The document root typically has a fixed height (e.g., `height: 24` for a standard terminal). Sections with rigid `height` sum up; a section with `flex: 1` (which sets `flex-grow: 1.0`, `flex-shrink: 1.0`, and `flex-basis: 0`) absorbs the remainder. If the sum of rigid sections + minimum height of the `flex` section exceeds root height, the page will scroll (`PgDn`/`PgUp` indicators appear).

Recommended pattern: **Persistent sections** (header, footer) receive rigid `height`, while the **content area** receives `flex: 1`, allowing it to grow to fill available space without manual height calculation.

---

## 8. State Types

`StateManager` stores typed state values. The table below illustrates how different types are rendered on screen by the `bind-state` attribute:

| State Type | Internal Rust Type | Representation by `bind-state` | Example Output |
|---|---|---|---|
| **Int** | `i64` | Numeric notation | `42` |
| **Bool** | `bool` | Word form: `true` or `false` | `true` |
| **Str** | `String` | Raw string contents | `Hello world` |
| **List** | `Vec<String>` | List of values enclosed in square brackets | `[item1, item2, item3]` |

> [!WARNING]
> State keys whose names begin with `_` are **reserved for internal use**. Any attempt by an App Server to write to a reserved key via a state patch is silently rejected with a warning in the server log. Do not use `_`-prefixed keys in THTML bindings or App Server patches.
>
> **Engine-injected reserved keys:**
>
> | Key | Value | Description |
> |---|---|---|
> | `_username` | `String` | Username of the authenticated user (SSH key/password/header). |
> | `_auth_method` | `String` | Authentication method used (`SshKey`, `SshPassword`, `TrustedHeader`, `Guest`). |
> | `_is_web` | `"true"` / `"false"` | Injected at session start. `"true"` for WebSocket (browser) sessions, `"false"` for SSH terminal sessions. Use with `bind-show` to deliver different UI to web vs. SSH clients: `bind-show="_is_web=true"`. |

---

## 9. Interacting with `<input>` Fields

The data entry flow in input fields is as follows:
1. The user moves focus to the `<input>` field using the `Tab` key or arrow keys.
2. The user starts typing. Character by character, the input content is **instantly saved** in the state under the key defined in the `bind-value` attribute. Other elements bound to the same key via `bind-state` will react in real-time to each keystroke.
3. The `Backspace` key deletes the last character from the buffer and updates the state.
4. The `Enter` key commits the field and triggers the action defined in the `event-htmx` attribute (if any).

Example binding input with reactive text:
```html
<input bind-value="email" placeholder="Enter your email..."
       style="height: 1; border-style: single; border-color: #38bdf8;"/>
<text bind-state="email" style="fg: #94a3b8; height: 1;"/>
```

---

## 10. Comments

Standard HTML comments are completely skipped when parsing the document tree:
```html
<!-- This comment will be stripped and will not end up in the DOM tree -->
```

---

## 11. Pointer Drag & Floating Window Attributes

OxiTerm supports interactive mouse dragging for floating windows, modals, toolbars, and splitters through declarative HTML attributes:

| Attribute | Value Type | Description |
|---|---|---|
| `draggable` | `"true"` \| `"false"` | Declares this element as draggable. When clicked and moved, the pointer is captured until release. |
| `drag-handle` | `"true"` \| `"false"` | Designates a sub-element (such as a window title bar or grip) as the drag handle. If an element or any child declares `drag-handle="true"`, dragging only initiates when the mouse press occurs inside a drag handle. |
| `drag-bounds` | `"parent"` (default) \| `"none"` | `parent`: the dragged element stays fully inside its parent on all four sides, also after the parent is resized. The element's own margins count as part of it. An unsized wrapper that is too small to hold it is skipped and the nearest ancestor that fits (the page at last) bounds it; an explicitly sized parent that is smaller pins it to 0. `none`: free movement except left/top >= 0. |
| `drag-state-x` | State key | State key in `StateManager` (`Int`) dynamically synchronized with the horizontal delta or coordinate during pointer motion. |
| `drag-state-y` | State key | State key in `StateManager` (`Int`) dynamically synchronized with the vertical delta or coordinate during pointer motion. |
| `event-drag-end` | Action text | HTMX action sequence executed when the mouse button is released after dragging (e.g. to persist layout state or notify the backend). |

### Example: Floating Draggable Window

```html
<box class="window" draggable="true"
     style="position: absolute; left: 10; top: 4; width: 40; height: 12; z-index: 50; border-style: rounded; border-color: #38bdf8; bg: #1e293b;">
  <!-- Title bar acting as drag handle -->
  <box drag-handle="true" style="height: 1; bg: #0284c7; fg: #ffffff; justify-content: space-between; padding-left: 1; padding-right: 1;">
    <text style="fg: #ffffff;">Draggable Window</text>
    <text event-htmx="toggle:win_open" style="fg: #fca5a5;">[x]</text>
  </box>
  <box style="padding: 1; flex-direction: column;">
    <text style="fg: #e2e8f0;">Window contents inside absolute box.</text>
  </box>
</box>
```

---

## 12. Diagram Element (`<diagram>`)

The `<diagram>` tag renders Mermaid flowchart diagrams as character cell grids:

```html
<diagram src="../assets/flow.mmd" alt="System Architecture" preview="minimap" style="width: 40; height: 12;" />
```

### Attributes

| Attribute | Required | Values | Description |
|---|---|---|---|
| `src` | Yes | Path | Path to `.mmd` Mermaid source file relative to the directory of the page that contains the tag (like `<img src>`), e.g. `../assets/flow.mmd` from `demos/diagram.thtml`; it must stay inside the app base (traversal, absolute paths, URLs and encoded `..` are refused). |
| `alt` | Yes | String | Alternative text description for accessibility and header title. |
| `width` | Yes | Number / Style | Explicit width in character cells (required via style or inline). |
| `height` | Yes | Number / Style | Explicit height in character cells (required via style or inline). |
| `preview` | No | `minimap` \| `fit` \| `crop` | Preview rendering mode (default: `minimap`). |
| `preview-anchor` | No | Node ID | Target node ID to center crop window on (allowed ONLY with `preview="crop"`). |

---

## 13. Data Safety and Sanitization

OxiTerm ensures that input provided by THTML files and user interaction does not disrupt terminal output or lead to rendering errors:
* **Styles (`style="..."`):** Any ANSI escape sequences are detected and stripped using regex. This prevents injection attacks with destructive terminal control codes.
* **Action Attributes (`event-htmx`, `bind-state`, `bind-show`):** All control characters and symbols like brackets, quotes, and backslashes (`(`, `)`, `'`, `"`, `<`, `>`, `\`, `` ` ``) are removed. Only alphanumeric characters, spaces, equal signs, and URL-safe characters are allowed.

---

## 14. Tables (`<table>`)

A table is `<table>` of `<tr>` of `<th>`/`<td>`. The parser lowers it to ordinary boxes and text, so every client (cells, SSH, archaic, GUI, local mode) draws the same thing and nothing changes on the wire. Design and limits: `docs/stages/U.Table/spec.md`.

```html
<style>
.pass { color: #4ade80; }
.fail { color: #ffffff; background-color: #b91c1c; }
th { color: #94a3b8; }
</style>
<table>
  <tr><th>target</th><th>add</th><th align="right">ms</th></tr>
  <tr><td>avx2</td><td class="pass">PASS</td><td align="right">12.4</td></tr>
  <tr><td>sse2</td><td class="fail">FAIL</td><td align="right">104.25</td></tr>
</table>
```

**Structure.** Only `<tr>` inside `<table>`, only `<th>`/`<td>` inside `<tr>`. A cell holds text (or `<text>`/`<button>` children). `<thead>`, `<tbody>`, `<tfoot>`, `<caption>`, `<colgroup>`, `<col>`, a `<tr>` or cell outside its parent, a nested `<table>`, more than 64 cells in a row and more than 20,000 cells in a table are parse errors with a message. Leading rows made only of `<th>` are the head: they stay in place when the table scrolls.

**Columns.** Column `n` is as wide as its widest cell (display width, wide characters count 2), at most `max-col` cells (table attribute, default 40, range 4..=200; a longer cell is cut with `~`, its full text stays in the accessibility tree). A `<th width="12">` or a TCSS `width` on a header cell fixes that column. When the columns do not fit the table `width` (or the viewport), the widest columns are narrowed to a common level, never below 4 cells, and their text is clipped to the cell. Give a table inside a padded box an explicit `width`. Cells have one column of right padding (the gap) and a `th` is bold; override with `td { padding-right: 2; }` and `th { font-weight: normal; }`.

**Alignment and colour.** `align="right"` (or `center`) on a cell. Rules select `table`, `tr`, `th`, `td`, classes and ids like any node (a `box` rule does not touch table nodes). A cell class colours the whole cell: `color` goes to its text, `background-color` fills the cell. `tr:hover` works (the row is one box). Archaic levels A3 to A5 are monochrome (A1 has 256 colours, A2 16): keep the verdict in the text (`PASS`/`FAIL`), use colour for emphasis only.

**Scrolling.** `height` and `overflow-y: scroll|auto` on the `<table>` scroll the body under a fixed head (wheel, touch, keys, scrollbar and `scroll-anchor: end` as in [U.Scroll](roadmap/oxiui.md#s-u-scroll)); without them the table grows with its rows.

**Rows from state.** `<table rows="builds" row-action="open_build">` keeps its static rows (the head, fixed rows) and appends one row per item of the `List` state key `builds`, so an App Server fills it through `POST /sessions/{id}/patch` (limits: 100 keys, 64 KiB per string, 1000 items; array items arrive stringified, JSON strings as plain text, objects and arrays as JSON text). An item is one of:

* a JSON object `{"id":"b-1042","class":"failed","cells":["b-1042","core",{"t":"FAIL","c":"fail","a":"r"},4]}`: `id` (clickable row), `class` (row), `cells` (a string, number, bool, null or `{"t":text,"c":class,"a":"l|r|c"}`);
* a JSON array of cells (the same elements), no id, no class;
* a plain string, cells separated by a tab character.

An item that is none of these is shown as a one-cell row with its text. Generated cells take `align` from the head cell of their column. Rows whose item text is unchanged keep their nodes, so a patch that appends a build at the top and changes one status rebuilds one row. At most 1000 generated rows and 20,000 cells; the rest is replaced by a row `(+N rows not shown)`.

**Row action.** `row-action="open_build"` makes every row with an `id` clickable and sends `open_build:<id>` to the App Server (an event-htmx action like any other); `row-action="set:selected={id}"` puts the id where `{id}` stands, and `{id}` is only allowed right after an `=`. Without `{id}` the action must not end in a built-in verb (`inc`, `dec`, `toggle`, `set`, `append`, `clear`, `open`): `row-action="toggle"` would make the row id a state key, so it is a parse error (write `toggle:key={id}`-style templates or an App Server action). The id is `[A-Za-z0-9_-]` up to 64 characters, so data can never choose the verb, a state key or a page; a row without a valid id is not clickable. Classes from data are `[A-Za-z0-9_-]`, at most 3 per cell, and only select rules the page itself defines. Cell text is plain text: control and bidirectional characters are replaced or dropped.

**Accessibility.** The tree gets `table`, `row`, `columnheader` and `cell` roles (ARIA mirror frames keep version 1; a clickable row stays a `row` with `"action": true`); `--a11y` prints one line per row with ` | ` between cells.

**Not supported:** column or row spans, captions, sorting, horizontal scrolling, a sticky first column, nested tables. Send rows in the order wanted.

Example page: `examples/demos/table.thtml` (build list, PASS/FAIL matrix, benchmark comparison).

## 15. Charts (`<chart>`)

A chart is one element drawn by the UI: bars, a line or a one-row sparkline. It is a single box with no child nodes (nothing on the wire changes), drawn with block and braille characters in cell mode and vector paths in GUI mode. Design and limits: `docs/stages/U.Chart/spec.md`.

```html
<chart type="bar" orient="h" names="A,B" labels="sort,json,matmul" values="12,30,7;10,35,9.9"
       ref="25" ref-label="limit" unit="ms" style="width: 60; height: 8;"/>
<chart type="line" series="times" unit="s" style="width: 60; height: 10;"/>
<chart type="spark" series="last50" style="width: 50;"/>
```

**Attributes.** `type` `bar` (default) / `line` / `spark`; `orient` `v` / `h` (bars); static data `values="1,2,3;4,5,6"` (series split by `;`, `-` is a gap) with `labels` and `names`; bound data `series="key"` and `label-key="key"` (below); `ref`, `ref-label` (a reference line, for example `ref="1"` for a ratio), `min`, `max`, `unit`, `colors`, `legend` `auto`/`on`/`off`, `alt` (accessible name). A bad attribute is a parse error. `chart` is a TCSS selector; `style="width: ..; height: .."` sizes the box.

**Size.** Bars and lines default to 12 rows high; a sparkline is one row. A chart in a row container needs a `width`. Plan the height from the data: horizontal bars with two series take one row per category (30 benchmarks: `height: 34`: legend row, 30 rows, axis, tick row); with other series counts, series rows plus a gap row per category; vertical bars hold about `(width - 8) / (series + 1)` categories. Bars that do not fit are counted (`+N more`). Smaller than 12 x 4 cells shows `chart too small`.

**Data from state.** `series="key"` binds a `List` state key (App Server `POST /sessions/{id}/patch`, `append:key=value` actions). Either every item is one number (a single series, newest last; `-` is a gap), or every item is a series: a JSON array of numbers, `{"name":"engine A","values":[..],"labels":[..]}`, or numbers separated by comma, semicolon or space. `label-key="when"` is a second list with one label per point. Limits: 8 series, 2000 points per series (bars keep the first points, lines and sparklines the newest), labels 40 cells; NaN, infinity and values beyond 1e15 are gaps; control characters and bidi marks are removed from labels. A table cell can be a sparkline: `{"cells":["b-1",{"spark":[3,5,4],"w":20}]}` in a `<table rows>` item. A `<chart series>` inside `<for>` is refused.

**Archaic levels and accessibility.** At A3 to A5 (and lines at A2) the box shows the numbers as text, cut to the box height with `(+N more lines)`; give the chart enough rows if the paper must show everything. The accessibility tree has an `img` named by the same numbers (`--a11y` prints them), updated by every patch.

**Not supported:** stacked bars, areas, scatter, log scales, tooltips, zoom, a real time axis.

Example page: `examples/demos/chart.thtml` (30 benchmarks, live build durations, sparklines).
