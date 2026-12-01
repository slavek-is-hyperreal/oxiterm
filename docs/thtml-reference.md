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

OxiTerm supports nine tags (`<screen>` root plus 8 child tags). Using an unknown tag will cause a document parsing error.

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
| `<for>` | `each` | Name of a `List` state key. The `<for>` node's single template child is cloned once per list item; the literal `{item}` inside the template's text is replaced with that item's value. The list re-expands reactively when the state changes. |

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
