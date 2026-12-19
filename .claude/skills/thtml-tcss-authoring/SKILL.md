---
name: thtml-tcss-authoring
description: Write or edit THTML markup and TCSS styles for OxiTerm terminal UI applications. Use this skill whenever you touch a .thtml file, write a <style> block, debug a layout that renders wrong (overlapping borders, text spilling past a frame, elements the wrong height, clicks that miss their target), or are asked to build any screen, panel, page, form, or dashboard for OxiTerm — even if the request never says "THTML" or "TCSS". THTML looks like HTML and TCSS looks like CSS, but both are much smaller than they appear and both fail silently, so do not rely on web intuition.
---

# Authoring THTML and TCSS

THTML is a declarative markup language rendered server-side to a fixed character grid. TCSS is its styling language. Both **resemble** HTML/CSS closely enough that the resemblance is the main hazard: web habits produce documents that parse cleanly, render wrong, and give you no error.

Read this whole file before writing markup. The exhaustive reference lives in `docs/thtml-reference.md` and `docs/tcss-reference.md` — consult them for detail, but where this skill and those docs disagree, check the parser source: the skill was derived from it, and the docs were corrected against it on 2026-11-26 (spring order, `position` default, units, self-closing tags), so the two now agree on the points listed in §2.2.

---

## 1. The silent-failure rule

This is the single most important fact about TCSS. In `oxiterm-renderer/src/parser/tcss.rs`:

- An **unrecognised property** triggers a `tracing::warn!("Unknown TCSS property: {}", key)` and is **discarded**.
- A **malformed integer value** triggers a warning and becomes **`0`**.

So properties not in TCSS like `display: flex`, `gap: 2`, `text-align: center` are discarded. (`overflow-y` and `scroll-anchor` DO exist, see "Scroll boxes" below; `overflow-x` does not.) (Exceptions: `font-weight` and `font-style` work in both modes as bold/italic; `font-family`, `font-size`, `line-height` and `border-radius` are GUI-only and silently ignored in the terminal, see docs/tcss-reference.md.) And `height: auto` fails integer parsing and becomes `height: 0`, collapsing the element to nothing.

### Scroll boxes (`overflow-y`, `scroll-anchor`)

A `<box>` with `overflow-y: scroll` (or `auto`) scrolls its own content (wheel, one-finger drag, PgUp/PgDn, Tab-focus reveals); `scroll-anchor: end` keeps it at the bottom while content is added and the user has not scrolled up. Same in cells, GUI, SSH and local mode. Rules that bite:

- The box needs a **height** (`height: N`, or `flex: 1` in a parent with a height). Without one it grows to its content and nothing scrolls. An explicit-height scroll box does not shrink in a crowded parent.
- The **last column inside the box is the scrollbar** (reserved always for `scroll` and `auto`): content is laid out one column narrower. Do not put a border-less `width: 100%`-style fill that you expect to touch the edge.
- Content past the box is not painted and not clickable. Do the row arithmetic so the box ends above whatever follows it (a `position: fixed` bar sits where the flow ends: give the screen's boxes explicit heights so the flow ends at the row you want).
- Each message should be its own `<text wrap: word>` child; the box lays all of them out at natural height once.
- A 100-slot conversation is 100 `<text bind-state="mN" bind-show="mN">` lines (`examples/demos/chat.thtml`); there is no list setter for page scripts.
- Offsets are not script-visible. Do not rely on a script reading or setting the scroll position.

**Therefore: only use properties from the table in §2. If you want a property that is not in that table, it does not exist, and you must achieve the effect with explicit integers instead.**

---

## 2. TCSS: the complete property set

These are all of them. There are no others.

| Property | Values | Notes |
|---|---|---|
| `width` | integer (columns) | Omit for content-sizing. |
| `height` | integer (rows) | Omit for content-sizing. **Never write `auto`.** |
| `fg` / `color` | color | Text colour. |
| `bg` / `background-color` | color | Background colour. |
| `position` | `static` (default), `relative`, `absolute`, `fixed` | `absolute` positions relative to closest ancestor; `fixed` anchors to screen origin. |
| `top` / `bottom` | integer (rows) | Inset offsets for positioned elements. |
| `left` / `right` | integer (columns) | Inset offsets for positioned elements. |
| `z-index` | integer | Stacking context order (higher draws above lower; hit-testing checks highest z-index first). Default `0`. |
| `opacity` | float (0.0 to 1.0) | Multiplies rendering opacity (1.0 default). |
| `transition` | comma-separated specs | E.g. `transition: opacity 300ms ease-out, width 200ms spring`. Easings: `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier(x1,y1,x2,y2)`, `spring` / `spring(stiffness, damping, mass)` (defaults 100, 10, 1). |
| `flex-direction` | `row` (default), `column` | Any other value silently becomes `row`. |
| `align-items` | `flex-start` (default), `flex-end`, `center`, `stretch` | Cross axis. |
| `justify-content` | `flex-start` (default), `flex-end`, `center`, `space-between`, `space-around` | Main axis. |
| `padding` | integer | All sides. |
| `padding-top`/`-right`/`-bottom`/`-left` | integer | |
| `margin` | integer | All sides. |
| `margin-top`/`-right`/`-bottom`/`-left` | integer | |
| `border` | color | Enables the border, default `single` chars. |
| `border-style` | `single`, `double`, `rounded` | Any other value silently becomes `single`. |
| `border-color` | color | |
| `flex` | positive float (e.g. `1`, `2.0`) | Flex-grow factor (maps to `flex-grow: N`, `flex-shrink: 1.0`, `flex-basis: 0`). |
| `wrap` | `word` | Anything other than `word` means no wrapping. |

Colors: named (`black red green yellow blue magenta cyan white` — exactly these eight), hex `#rrggbb`, a 0–255 ANSI palette index, or `reset` / `transparent`.

No units in layout properties (`width`, `height`, `margin`, `padding`, `gap`, `top`, `left`, ...): `10px`, `50%`, `2em` there all parse to `0`. Units are accepted only by the GUI-only properties (inside `@media (render: gui)`): `px`/`dp`/`em`/`%`/`ch`/`lh` in `font-size` and `line-height`, `px`/`dp` in `border-radius`; the terminal ignores them.

### 2.1 Any border property turns the border on

`border`, `border-color`, and `border-style` each construct the border if it is absent. Setting `border-color: #334155` purely "for the colour" switches the border on and charges you its 2 rows and 2 columns. If you do not want a frame, do not mention borders at all.

### 2.2 Known authoring pitfalls

- **`height: auto`** — recommended in some early notes, but `auto` is not an integer and parses to `0`. Omit `height` for content-sizing instead.
- **`flex: <N>`** — expands element to fill available space along the container's main axis. If you need explicit row/column control without flexbox distribution, compute the height/width explicitly (§3.2).

---

## 3. Layout: the border-box budget

This is where almost every authoring error happens.

### 3.1 Borders cost 2 rows and 2 columns

The engine uses Taffy's default **border-box** sizing. A declared `height` *includes* the border. So:

| Declaration | Border rows | Content rows |
|---|---|---|
| `border-style: single; height: 3` | 2 | 1 |
| `border-style: single; height: 5` | 2 | 3 |
| `border-style: single; height: 1` | 2 | **−1 → borders collide with neighbours** |

**A bordered element cannot be shorter than 3 rows.** The most common single mistake in this codebase is a button class written as `height: 1` because the label is one line; a bordered button occupies **3 rows**. Padding adds on top: `border-style: single; padding-left: 1; padding-right: 1` consumes 4 columns before any character appears.

### 3.2 A container with an explicit height does not grow

If you write `height: 7` and the children need 9 rows, the children overflow past the frame. Nothing warns you. Do the arithmetic:

```
container height = top border (1)
                 + Σ (each child's height + its vertical margins)
                 + bottom border (1)
```

**Worked example** — a footer bar holding a one-row progress line, a 1-row gap, and a row of bordered buttons:

```
border          1
progress row    1
margin-top      1
button row      3   ← bordered, so 3 not 1
border          1
─────────────────
total           7   → height: 7, and not one row less
```

The reverse also applies: a parent's declared height is a hard ceiling for its children's *sum*, and the page root's height is a hard ceiling for the sum of its sections. Overrun makes the page scroll (`PgDn` indicator) instead of fitting.

`flex: <N>` exists (§2.2) but is easy to get wrong inside a rigid-height tree, so when a "fill the rest" region must be exact, size it by hand: take the root height, subtract every rigid sibling's height and margins, and write the remainder as an integer. Redo that arithmetic every time you add or resize a sibling.

### 3.3 Text width and wrapping

- Default (`wrap: none`): a `<text>` node's width equals its glyph count and it **never shrinks**. In a narrow container it pushes the parent or overflows the right border. This is deliberate — shrinking would collapse clickable labels to one column and break their hit boxes — but it means long unwrapped text destroys layouts.
- `wrap: word`: breaks **only at spaces**. The longest single token sets the minimum width.
- A long token with no spaces — a URL, a hash, a file path — **will not break**, with or without `wrap: word`. There is no character-level wrapping mode. To display one, either constrain the parent's `width` so the token is visibly clipped, or restructure so the token is not displayed in full.

---

## 4. THTML: the complete tag set

Nine tags (implicit `<screen>` plus 8 authorable tags) plus the table tags `<table>`, `<tr>`, `<th>`, `<td>` and `<chart>`. An unknown tag is a **parse error** (this one does fail loudly).

| Tag | Purpose | Notes |
|---|---|---|
| `<screen>` | implicit root | Created by the parser. Never write it. |
| `<box>` | container | Flexbox container, like a `<div>`. |
| `<text>` | text | Text content only, no element children. |
| `<input>` | text field | Needs `bind-value`. |
| `<button>` | focusable button | Text only. |
| `<img>` | image / Lottie / Rive | Needs `src` **and** `width` **and** `height`. A `.riv` also takes `artboard`, `state-machine`, `animation`, `fit` and `rive-inputs="Input=key; Other=key2"` (state-machine inputs driven by page-state keys; real playback only in the GUI client and local mode, cells and SSH show a toggle widget; see `docs/thtml-reference.md` §4a). A key bound this way is never a `_` key or a password key and only a boolean/number is sent. |
| `<video>` | video | Same requirements; needs `ffmpeg` present. |
| `<for>` | loop | Exactly one template child; `each` names a List state key; `{item}` in the child's text is substituted. |
| `<diagram>` | diagram | Mermaid flowchart; needs `src`, `alt`, `width`, `height`. |
| `<table>` | table (`docs/thtml-reference.md` §14) | `<table>` of `<tr>` of `<th>`/`<td>`, nothing else (`<thead>`, nested tables, spans are errors). Columns line up by content width (`max-col`, default 40, longer cells are cut with `~`); `align="right"` on cells; a cell `class` colours the whole cell (selectors are `table`/`tr`/`th`/`td`, a `box` rule does not match); leading all-`<th>` rows are the sticky head when the table has `height` + `overflow-y: scroll`. Data-bound: `<table rows="builds" row-action="open_build">` appends one row per item of a List state key (JSON object `{"id","class","cells":[...]}`, JSON array, or tab-separated string); row id and classes are `[A-Za-z0-9_-]`; `{id}` is only allowed after `=`, and a `row-action` without `{id}` must not end in a built-in verb (`inc`/`dec`/`toggle`/`set`/`append`/`clear`/`open`). Colour is lost on archaic A3-A5 (monochrome), so keep PASS/FAIL in the text. Example: `examples/demos/table.thtml`. |
| `<chart>` | chart (`docs/thtml-reference.md` §15) | One box, no children; data in attributes. `type` bar/line/spark, `orient` v/h, static `values="1,2;3,4"` + `labels` + `names`, or bound `series="key"` (List key: one number per item, or one series per item as JSON array / `{name,values,labels}` / numbers) and `label-key`; `ref` reference line, `unit`, `min`/`max`, `colors`, `alt`. Give it a `width` in a row container and enough `height` (30 benchmarks x 2 engines horizontal = 34 rows). NaN/inf/huge become gaps; 8 series, 2000 points. A3-A5 print the numbers instead of a picture. Example: `examples/demos/chart.thtml`. |
| `<canvas>` | pixel drawing surface | A picture an OxiScript page script draws (`host:canvas@1`, `docs/thtml-reference.md` §4b). Gotchas: `width`/`height` attributes are **pixels** of the surface (default 160 x 100, each side 1..=640, area at most 307200), while `style="width: 64; height: 25;"` is the **box in cells**; with no TCSS size the box is one column per 4 px (8..=64) and rows at half that ratio (`<canvas/>` = 40 x 13 cells). **At most one per page** (a second is a parse error), and it only shows something when the page's `<script>` takes a `Canvas` in `main`. Do not write `src="canvas:"` on any element (a reserved scheme, refused at validation). A `<canvas>` inside `<for each>` is refused. The script must list `canvas` in `caps` (`caps="ui, log, canvas"`); the default caps are `ui,log` and a script taking a `Canvas` without it is `OXS-E0400`. Cell clients show half blocks, archaic levels A1-A5 only the text `[canvas: alt]`, so give it an `alt`. Example: `examples/canvas-ball.thtml`. |
| `<script lang="oxs">` | page script (not a node) | OxiScript program for the page (`docs/thtml-reference.md` §4c): `src="x.oxs"` **or** an inline body, `lang="oxs"` required, only attributes `lang`, `src`, `caps` (alias `allow`), `state-keys` (alias `keys`), `http-hosts` (alias `hosts`), `rust` (any other, e.g. `limits=`, fails the parse). At most one per page (a second shows a red banner `OXS-E0433`, nothing runs). `caps` **replaces** the default `ui,log` (a script that takes a `Canvas` needs `canvas` in `caps`, otherwise `OXS-E0400`); optional `rust="regex, json"` opts the page in to Rust crates (the operator can forbid it with `OXITERM_FORBID_RUST_CRATES`); `storage`/`http` must be named and only work in local mode. `state-keys="a, b"` is the list of outside state keys (App Server, `event-htmx`, inputs) the script may read and write; without it the script sees only keys it declares with `ui.watch` / `ui.on_change` and its own, and `_` keys are never visible. A dead script swallows every non-navigation action. Example: `examples/oxs-counter.thtml`. |

**Any** tag may self-close — the parser's self-closing branch (`thtml.rs:225`) is not restricted by tag name, so `<text bind-state="k"/>` is valid. (Older versions of `docs/thtml-reference.md` claimed only `<img>` and `<input>` may do this; the doc is corrected, the code never had that restriction.) A self-closed tag has no children and no text, so self-closing `<text>` is only useful with `bind-state`, and self-closing `<for>` is always a mistake.

`<img>`/`<video>` without `src`, or with `width`/`height` missing or zero, is a **hard parse error** with a message naming what is missing. This is intentional — the grid cannot lay out an unknown-size box.

### 4.1 Universal attributes

`id`, `class`, `style`, `event-htmx`, `bind-state`, `bind-show`, `draggable`, `drag-handle`, `drag-bounds`, `drag-state-x`, `drag-state-y`, `event-drag-end`.

- `draggable="true"`: enables mouse pointer dragging.
- `drag-handle="true"`: marks an element (e.g. title bar) as the drag handle.
- `drag-bounds="parent|none"`: default `parent` keeps the dragged element fully inside its parent on all four sides; `none` only stops it at left/top 0.
- `drag-state-x="key"` / `drag-state-y="key"`: binds delta or position coordinates directly into `StateManager` (Int) as dragging occurs.
- `event-drag-end="action"`: dispatches action when dragging finishes on mouse release.

`event-htmx` may hold several actions separated by `;` or `,`, executed left to right:

| Form | Effect |
|---|---|
| `inc:key` / `dec:key` | ±1 on an Int |
| `toggle:key` | flip a Bool |
| `set:key=value` | set a Str |
| `append:key=value` | push onto a List |
| `clear:key` | reset to the type's zero value — **no-op if the key does not yet exist** |
| `open:URL` | open in the system browser; **web sessions only**, silently ignored over SSH; `http`/`https` only |
| `something.thtml` | navigate to another page, preserving all session state |
| `any_other_string` | dispatched to the App Server (see the `oxiterm-app-integration` skill) |

An important consequence: a non-`open:`, non-`.thtml` action is applied locally **and** dispatched to the App Server. Built-in actions like `set:tab=x` reach the App Server too.

### 4.2 `bind-show`

Hidden nodes are removed from layout entirely — they occupy no rows.

| Form | True when |
|---|---|
| `bind-show="key"` | truthy: `true`, non-zero Int, non-empty Str other than `"false"`, non-empty List |
| `bind-show="key=value"` | the value stringifies to `value`, or the List contains it |
| `bind-show="key=true"` | truthy; **false if the key is absent** |
| `bind-show="key=false"` | falsy **or the key is absent** |

A missing key makes every form false except `key=false`. So `bind-show="logged_in=false"` is the way to make an element visible before any state has been set — the standard idiom for a login screen that must appear on first paint.

### 4.3 Reserved state keys

Keys beginning with `_` are engine-owned; App Server patches that target them are rejected with a log warning. Read them, never write them.

| Key | Value |
|---|---|
| `_username` | authenticated username |
| `_auth_method` | `SshKey`, `SshPassword`, `TrustedHeader`, `Guest` |
| `_is_web` | `"true"` for browser sessions, `"false"` for SSH |

`_is_web` is how you branch on transport, which matters because the two transports have genuinely different capabilities (§5).

---

## 5. Web and SSH are not the same target

The same document renders to a browser canvas and to a terminal, and they differ in ways that change design decisions:

- **`open:` works only on web.** Over SSH it is ignored.
- **The web canvas has no text selection.** A user cannot select or copy text from it. Anything the user must copy — a URL, a token, a code — has to be *clickable* on web. On SSH the terminal's own selection handles copying, so plain text is fine there.
- Emoji and CJK occupy two columns; the layout accounts for this, but see §6.

Use `bind-show="_is_web=true"` / `="_is_web=false"` to give each transport the affordance it can actually support, rather than picking one and degrading the other.

### 5.1 Mobile variants

`pathsafe::resolve_variant` looks for `<stem>_mobile.thtml` beside the requested file and serves it to mobile viewports, falling back to the base file when absent. If you add a page and mobile matters, add the `_mobile` sibling; every page in `examples/` has one.

### 5.2 Diagram element (`<diagram>`)

The `<diagram>` tag renders Mermaid flowcharts to character cell grids.
Required attributes: `src`, `alt`, `width`, `height`.
Optional preview modes: `preview="minimap"` (default), `preview="fit"`, `preview="crop"`.
`preview-anchor="node_id"` is allowed ONLY when `preview="crop"`.

```html
<diagram src="../assets/flow.mmd" alt="System Flowchart" preview="minimap" style="width: 40; height: 12;" />
```

---

### 5.3 Proportional text in GUI mode (`.mono`)

The pages in `examples/` are proportional in the browser GUI and monospace in the terminal. Convention: the root element carries `class="page-sans"`, and the style block ends with `@media (render: gui) { .page-sans { font-family: sans-serif; } }` followed by `.mono { font-family: monospace; }` (the terminal ignores both). Add `mono` to every element that relies on column alignment or a monospace look: code samples and command lines (`ssh ...`), key-hint footers (`[Q] Exit  [Tab] ...`), space-aligned tables, ASCII art, progress bars. Fonts inherit, so `mono` on a container is enough. Only add `class` values and style rules for this, never wrap or reorder elements (TUI output, a11y labels and trace baselines must not move). Never select fonts by tag, a tag rule beats an inherited `.mono`. Inputs stay monospace anyway. Tests that need the monospace GUI path read the frozen copy in `oxiterm-server/tests/traces/pages/examples_mono/`, not `examples/`.

## 6. Glyph choice in clickable labels

Ambiguous-width characters — `←` `→` `×` and the box-drawing set — count as one column in the layout model but may render two columns wide in a client font. When one sits in a clickable label, the visible text shifts off its hit box and **clicks miss**.

Use ASCII for anything interactive: `<` not `←`, `>` not `→`, `x` not `×`. The focus-ring markers in the engine are ASCII `>` and `<` for exactly this reason.

`oxiterm check` emits a warning when it finds ambiguous-width characters in a clickable label. Read the warnings; do not just check the exit code.

---

## 7. Verification before you claim it works

`oxiterm check <file>` validates parse structure: tag names, nesting, closing tags, and the `<img>`/`<video>` size requirement. It also warns about ambiguous-width clickables. For `<canvas>` it catches a second canvas per page; for `<script>` it catches a missing or wrong `lang`, an unknown attribute, both or neither of `src` and an inline body, and an unclosed tag. It does **not** open the `.oxs` file: a missing source, a compile error, `OXS-E0400` (a capability that `caps` does not grant), a second `<script>` or a state key outside `state-keys` only show up when the page loads (red banner). Check the program itself with `cargo run -p oxiscript-cli --bin oxi -- check file.oxs`.

**It does not validate layout at all.** It will happily pass a file with `height: 1` on a bordered box, a container too small for its children, `flex: 1` on every section, and `height: auto` collapsing an element to nothing. A clean `check` says the document parses, not that it renders.

So after `check` passes, do this by hand:

1. **Re-derive every explicit height.** For each container with a declared `height`, sum its children's heights plus vertical margins plus 2 if it is bordered. Compare. Fix mismatches.
2. **Grep your own diff for phantom properties.** `grep -nE '(display|gap|overflow-x|text-align)\s*:' <file>` should return nothing (`overflow-y` and `scroll-anchor` are real). GUI-only properties (`font-family`, `font-size`, `line-height`, `border-radius`) are fine but change nothing in the terminal, so never rely on them for TUI layout.
3. **Grep for `height: auto` and `width: auto`.** Should return nothing.
4. **Check every bordered element is at least 3 rows tall.**
5. **Confirm every `<text>` that could be long has either `wrap: word` plus a bounded parent width, or a guarantee of being short.**
6. **Look at it.** Render the page and actually view it, over both transports if the change touches interaction. Every significant layout bug in this project's history was found by a human clicking or looking, not by a passing test: reattach rendering, pixel hairlines, collapsed hit boxes, the one-column `<text>`. A test suite that passes is not evidence the screen is right.

If you cannot render it, say so plainly rather than implying the layout is verified.

---

## 8. A correct skeleton

```html
<style>
  /* bordered button: 3 rows, never 1 */
  .btn { border-style: single; border-color: #4ade80;
         height: 3; padding-left: 1; padding-right: 1;
         align-items: center; justify-content: center; }
  .row1 { height: 1; }
  .muted { fg: #94a3b8; height: 1; }
</style>

<!-- root: 24 rows = header 3 + body 18 + footer 3 -->
<box style="flex-direction: column; width: 80; height: 24; bg: #0f172a;">

  <box style="height: 3; border-style: single; border-color: #334155;
              align-items: center; justify-content: space-between;
              padding-left: 1; padding-right: 1;">
    <text style="fg: #4ade80; height: 1;">Panel</text>
    <!-- ASCII '<', not '←' — this is clickable -->
    <text class="muted" event-htmx="index.thtml">&lt; Back</text>
  </box>

  <!-- body: no border, padding 1 → 16 content rows.
       used: text 1 + margin 1 + btn 3 = 5. slack 11. -->
  <box style="height: 18; flex-direction: column; padding: 1;">
    <text bind-state="status" class="row1"/>
    <box class="btn" style="margin-top: 1;" event-htmx="refresh">
      <text style="fg: #4ade80; height: 1;">Refresh</text>
    </box>
  </box>

  <box style="height: 3; border-style: single; border-color: #334155;
              align-items: center; padding-left: 1;">
    <text class="muted">[Tab] move  [Enter] activate  [Q] quit</text>
  </box>

</box>
```

Every height in that file is an integer someone can add up, which is the whole discipline.
