# TCSS — Terminal CSS Styling Reference

TCSS (Terminal CSS) is the styling language used in OxiTerm to control the layout, spacing, and colors of THTML elements. Its syntax directly mirrors standard CSS, but is adapted to the terminal character grid and the graphical constraints of text-based environments.

---

## 1. Syntax and Cascade

Styling can be defined in two ways:
1. In a `<style>` block placed inside the THTML document.
2. Directly on nodes using the `style` attribute (inline styles).

### Selector Grammar

TCSS supports simple selectors (tag, class, ID), an optional `:hover` pseudo-class, and comma-separated selector lists:

```ebnf
selector-list   := selector ( ',' selector )*
selector        := simple-selector ( ':' pseudo-class )?
simple-selector := '.' ident          (* class selector *)
                 | '#' ident          (* ID selector *)
                 | tag                (* tag selector: box, text, button, input, img, video, diagram, screen *)
pseudo-class    := 'hover'            (* case-insensitive; unrecognized pseudo-classes are parsed and ignored *)
ident           := [A-Za-z0-9_-]+
tag             := [A-Za-z0-9]+
```

Example:

```css
.btn, button { bg: #1e293b; fg: #e2e8f0; }
.btn:hover, button:hover { bg: #38bdf8; fg: #0f172a; }
#submit:hover { border-color: #4ade80; }
```

* **`:hover` matching:** `:hover` matches the deepest hit-tested node under the pointer **and all of its ancestors** up to `<screen>` (so hovering text inside a `.card` triggers `.card:hover`). It works in both backends: terminals enable SGR any-event mouse tracking (`1003h` + `1006h`) behind the session's input throttle, and the web client sends throttled pointer move events even with no button pressed (clearing hover on `mouseleave`).
* **Unrecognized pseudo-classes** (e.g. `:focus`, `:active`) are parsed and silently ignored without stopping the rest of the stylesheet.
* **No combinators or compound selectors:** descendant (`a b`), child (`a > b`), attribute (`[type=...]`), and compound (`button.btn`) selectors are not supported.

### Selectors and Specificity (Cascade Priority)

Styles are applied in ascending specificity order (from weakest to strongest):
1. **Tag Selector** `(0, 0, 1)`: e.g., `text { fg: green; }`
2. **Class Selector** `(0, 1, 0)`: e.g., `.btn { bg: blue; }`
3. **Tag + `:hover`** `(0, 1, 1)`: e.g., `button:hover { bg: cyan; }`
4. **Class + `:hover`** `(0, 2, 0)`: e.g., `.btn:hover { bg: cyan; }`
5. **ID Selector** `(1, 0, 0)`: e.g., `#main { width: 80; }`
6. **ID + `:hover`** `(1, 1, 0)`: e.g., `#main:hover { border-color: cyan; }`
7. **Inline Styles** `(1, 0, 0, 0)`: e.g., `<box style="height: 3;">` (defined directly in the node's `style` attribute).

Subsequent rules with the same priority overwrite previous ones (determined by the order of appearance in the file). `:hover` rules inside `@media (render: tui)` or `@media (render: gui)` apply only in that render mode.

### Render-Mode Conditions (`@media (render: ...)`)

Rules can be restricted to one render backend with a media block in the `<style>` section:

```css
.card { border-style: rounded; padding: 1; }

@media (render: gui) {
  .card { border-radius: 8px; }
  /* box-shadow is not supported: it is ignored silently, like any unknown property */
}
@media (render: tui) {
  .card { bg: #1a1b26; }
}
```

* **Modes:** `tui` (terminal cells, the default for `THTMLParser::parse`) and `gui` (`THTMLParser::parse_with_mode(.., RenderMode::Gui)`). Whitespace and case around `render`, `:` and the value are ignored.
* **Cascade:** rules inside a block keep their source position, so an unconditional rule before or after the block wins or loses by the usual order-of-appearance rule.
* **Unknown queries are skipped:** any other query (`screen`, `(render: hologram)`, `(render: tui) and ...`) skips the whole block silently and parsing continues after its closing `}`.
* **No nesting:** `@media` inside `@media` is not supported.
* **GUI-only properties:** `border-radius` is parsed (see below) but only display-list (GUI) clients draw it; `font-family`, `font-size` and `line-height` are parsed, inherited and used for layout and painting (see the font rows in section 2; Phase 6 is done); `box-shadow` is ignored like any unknown property. They do not affect the other declarations of the same rule, even when the value contains commas, parentheses or quotes.

---

## 2. Supported Properties

| Property | Allowed Values | Description |
|---|---|---|
| `width` | Integer | Element width expressed as the number of terminal columns. |
| `height` | Integer | Element height expressed as the number of terminal rows. |
| `fg` \| `color` | Color | Text color (foreground). |
| `bg` \| `background-color` | Color | Background color. |
| `flex-direction` | `row` (default), `column` | The direction in which child elements are laid out in a Flexbox container. |
| `align-items` | `flex-start` (default), `flex-end`, `center`, `stretch` | Alignment of child elements cross the main axis. |
| `justify-content` | `flex-start` (default), `flex-end`, `center`, `space-between`, `space-around` | Spacing of child elements along the main axis. |
| `padding` | Integer | Inner padding (all sides) expressed in character cells. |
| `padding-top` \| `padding-right` \| `padding-bottom` \| `padding-left` | Integer | Detailed inner padding for individual sides. |
| `margin` | Integer | Outer margin (all sides) expressed in character cells. |
| `margin-top` \| `margin-right` \| `margin-bottom` \| `margin-left` | Integer | Detailed outer margins for individual sides. |
| `border` | Color | Enables a border around the element with the specified color and default style (`single`). |
| `border-style` | `single`, `double`, `rounded` | The character style used to draw the border (Unicode box drawing characters). |
| `border-color` | Color | Specifies or overrides the border color. |
| `border-radius` | Length >= 0 (cells, `px`, `dp`) | GUI only: corner radius of the fill and border (see the `@media` section). Ignored in the terminal. |
| `font-family` | Comma list, quoted or bare | **GUI only.** The first name that maps to a bundled face wins: `monospace`, `ui-monospace`, `oxi-mono`, `Noto Sans Mono` select the mono face; `sans-serif`, `system-ui`, `ui-sans-serif`, `oxi-sans`, `Noto Sans` select the proportional face; `serif` also selects it (no serif face is bundled). Names are case-insensitive. A list with no known name is ignored and the inherited family stays. Inherited. |
| `font-size` | `px`, `dp`, `ch`, `lh`, `em`, `%` | **GUI only.** `ch`/`lh` are the GUI reference cell (9.6 x 20 px); `em` and `%` are relative to the inherited size. A bare number, zero and negative values are ignored. Default 16px. Inherited. |
| `line-height` | `normal`, number, `em`, `%`, `px`, `dp`, `ch`, `lh` | **GUI only.** A number, `em` or `%` is a multiplier of the node's own font size (`normal` = 1.25, so 20px at the default size); a length is absolute. Inherited. |
| `font-weight` | `normal`, `bold`, `bolder`, `lighter`, 1 to 1000 | 600 and above is bold. Works in the terminal too (bold cells). Inherited. |
| `font-style` | `normal`, `italic`, `oblique` | `italic` and `oblique` give italic cells, in the terminal too. Inherited. |
| `flex` | Number > 0 (e.g. `1`, `2.5`) | Flex shorthand. Sets `flex-grow` factor, `flex-shrink: 1.0`, and `flex-basis: 0`. Expands element along container's main axis. |
| `wrap` | `word` | Enables word-wrapping of `<text>` content to the element's width. With `wrap: word` (and a constrained width) the text flows onto multiple rows at word boundaries; without it text stays on a single row. |
| `position` | `static` (default), `relative`, `absolute`, `fixed` | Positioning model. `absolute` removes element from normal flow, positioned relative to nearest positioned ancestor. `fixed` positions relative to viewport origin and does not expand scroll range. |
| `top` \| `right` \| `bottom` \| `left` | Integer | Offset in character cells used with positioned elements. |
| `z-index` | Integer | Stacking context layer order. Higher values are painted on top of lower values and take precedence in mouse hit-testing. |
| `overflow-y` (also `overflow`) | `visible` (default), `hidden`, `scroll`, `auto` | What a `<box>` does with content taller than itself. `hidden` clips it. `scroll` and `auto` clip it and let the user scroll it (see section 5b): both reserve the last column inside the box for a scrollbar, which `auto` draws only while the content overflows. The box needs a height (`height`, or `flex` in a fixed-height parent). |
| `scroll-anchor` | `auto` (default), `end` | On a scrolling box: `end` keeps the view at the bottom while content is added, as long as the view is at the bottom. A view the user scrolled up never moves. |
| `opacity` | Decimal `0.0` - `1.0` | Opacity factor of element. |
| `transition` | `<prop> <duration> [easing] [delay]` | Declares smooth animated transitions on property changes (e.g. `transition: width 300ms ease-out, left 200ms spring(120, 12, 1);`). |

---

## 3. Defining Colors

In TCSS, colors can be defined in four ways:

| Color Format | Description | Example |
|---|---|---|
| **CSS Color Name** | A basic color name (automatically mapped to TrueColor RGB) | `fg: red;`, `bg: blue;` |
| **Hex RGB** | 7-character hexadecimal string (24-bit TrueColor) | `fg: #ff5500;`, `bg: #0f172a;` |
| **0-255 Number** | Index from the 256-color ANSI palette (useful fallback for older terminals) | `fg: 46;` (bright green), `bg: 234;` (dark gray) |
| **Reset / Transparent** | Restores the default terminal color or makes the background transparent | `fg: reset;`, `bg: transparent;` |

### Supported Named Colors (CSS Color Names)
OxiTerm recognizes exactly the following color names:
* `black` (RGB 0, 0, 0)
* `red` (RGB 255, 0, 0)
* `green` (RGB 0, 255, 0)
* `yellow` (RGB 255, 255, 0)
* `blue` (RGB 0, 0, 255)
* `magenta` (RGB 255, 0, 255)
* `cyan` (RGB 0, 255, 255)
* `white` (RGB 255, 255, 255)

---

## 4. Drawing Borders

Enabling a border on an element is done using the `border` or `border-color` properties. The border occupies **exactly 1 character cell** of width and height on the element's edges.

### Border Styles (`border-style`):
To draw borders, OxiTerm uses Unicode box drawing semigraphics characters:

* **`single`** (default):
  ```text
  ┌──────┐
  │      │
  └──────┘
  ```
* **`double`**:
  ```text
  ╔══════╗
  ║      ║
  ╚══════╝
  ```
* **`rounded`**:
  ```text
  ╭──────╮
  │      │
  ╰──────╯
  ```

---

---

## 5. Positioning and Stacking Contexts (`position`, `z-index`)

OxiTerm supports standard CSS positioning paradigms:

* **`position: static`** (default): Element participates in normal flexbox layout flow.
* **`position: relative`**: Element participates in flex layout and acts as a positioned reference container for absolute descendants.
* **`position: absolute`**: Element is taken completely out of document flow and positioned relative to the nearest positioned ancestor (or the screen root). Insets (`top`, `left`, `right`, `bottom`) define coordinates in character cells.
* **`position: fixed`**: Element is positioned directly relative to the terminal viewport and is excluded from the document scroll height calculation (preventing fixed desktop bars or headers from causing scroll overflow).

### Layering and Hit-Testing (`z-index`)
* Elements with a higher `z-index` are drawn on top of elements with a lower `z-index`.
* **Hit-Testing Invariant:** Clicks and pointer interactions are evaluated in reverse visual paint order (`paint_order.rev()`). This ensures that floating windows, popups, and dropdown menus with high `z-index` receive clicks first, even when covering elements underneath.

### 5b. Scrolling boxes (`overflow-y`, `scroll-anchor`)

`overflow-y: scroll` (or `auto`) on a `<box>` makes it a scroll container, the same in the terminal (SSH and web cell mode), in GUI mode and in local mode:

* **Layout.** The content is laid out once at its natural height (it does not shrink to fit); the box keeps the height you gave it, clips the content to its inside (inside the border and padding, minus the scrollbar column) and shows a window of it. Scrolling never re-solves the layout; a change of the offset only moves the window. A page that is taller than the box does not grow with the hidden content, and a box with an explicit `height` does not shrink in a crowded parent.
* **Scrollbar.** One column inside the right edge of the box: a dim track and a lighter thumb (cells in the terminal, rounded in GUI mode). Drawn after the content, so it is on top of it.
* **Input.** The wheel and a one-finger drag over the box scroll that box (3 rows per notch). The innermost scrollable box under the pointer that can still move that way takes the notch; when it is at its end (or there is none), the next box outwards does, and at last the page (browser behaviour). Page-Up / Page-Down scroll a box by one view minus a line, also while a text input has the focus: the box that holds the focus, else the box under the pointer, else (when the page itself cannot move that way) the first box of the page. Arrow Up / Down scroll a box by one line when the pointer is over it (or the focus is in it) and it holds nothing focusable; otherwise they move the focus as always. When the focus moves into a box (Tab), the box scrolls just enough to show the focused node.
* **Hit testing and painting.** Content outside the box is not painted and cannot be clicked, hovered or focused by the pointer; the focus ring is drawn only while its row is inside the box; the ARIA mirror lists the visible part only (a node cut by the box edge is reported as its visible part).
* **`scroll-anchor: end`.** The box starts at the bottom and follows its content when it grows, as long as it is at the bottom. When the user scrolls up, new content does not move the view; scrolling back to the bottom re-attaches it. It is the layout of a chat transcript above a fixed input bar.
* **Limits.** Offsets are whole cells, clamped to `0..=ceil(content - view)` (a huge, negative or NaN request from a client changes nothing outside that range); a content extent past 65535 rows is cut at that. The scroll state of a box lives in the page session (it is forgotten when the page is left) and is not visible to scripts.
* **Not supported.** `overflow-x` (horizontal scrolling), `overflow` on the page root, a media element (`<img>`, `<video>`) that is only partly inside a box (it is hidden until it fits), snap points.

```html
<box style="height: 12; flex-direction: column; overflow-y: scroll; scroll-anchor: end;">
    <text class="msg" bind-state="m1" bind-show="m1"> </text>
    <text class="msg" bind-state="m2" bind-show="m2"> </text>
</box>
```

---

## 6. CSS Transitions & Timing Curves

TCSS supports smooth animated transitions when animatable style properties change:

```css
.window {
    position: absolute;
    width: 30;
    left: 10;
    transition: width 300ms ease-out, left 200ms spring(120, 12, 1);
}
```

### Syntax
`transition: <property> <duration> [timing-function] [delay];`
Multiple properties can be comma-separated.

### Animatable Properties
* `width`, `height`
* `top`, `left`, `right`, `bottom`
* `margin-left`, `margin-top`, `margin-right`, `margin-bottom`, `margin`
* `opacity`
* `all` (animates all supported properties)

### Supported Timing Functions (Easing)
* `linear`: Constant speed.
* `ease` (default): Fast start, smooth deceleration.
* `ease-in`: Slow start.
* `ease-out`: Fast start with deceleration.
* `ease-in-out`: Slow start and slow deceleration.
* `cubic-bezier(x1, y1, x2, y2)`: Custom Bézier timing curve solved via Newton-Raphson iteration.
* `spring(stiffness, damping, mass)`: Physical damped harmonic oscillator simulation.

### Runtime Architecture
When any transition is active, the OxiTerm event loop ticks at 60 FPS (16ms). When all transitions and animations settle and no pointer drag is active, the event loop returns to idle sleep (0% CPU).

---

## 7. Media Element Constraints

* **Media Min Size Floor:** Media elements (`<img>` and `<video>`) enforce a minimum size (`min_size`) based on their declared `width` and `height` attributes. Even when placed inside a flex container or subject to flex layout, media elements will not shrink below their declared dimensions.

---

## 8. What TCSS Does NOT Support & Unknown Property Handling

* **Units:** Layout lengths (`width`, `height`, `margin`, `padding`, `gap`, ...) are plain numbers in cells; units such as `em`, `%` and keywords like `auto` (e.g. `height: auto`) are not supported there. Units are accepted only by the GUI-only properties: `px`/`dp` (through the 9.6 x 20 px reference cell) and `ch`/`lh`/`em`/`%` in the font properties, `px`/`dp` in `border-radius`. Omitting a dimension property leaves it unconstrained (`Dimension::Auto`).
* **`border-radius` (GUI only):** one non-negative length (cells, or `px`/`dp` through the 9.6 x 20 px reference cell, so `19.2px` = 2 cells; measured along the horizontal axis). It is carried to the display list as the `radius` of that node's fill and border. Terminals ignore it completely; the rule `.card { border-radius: 8px; }` inside `@media (render: gui)` is the intended use. Multi-value forms (`4px 8px`) and negative values are rejected with a warning.
* **Unknown Property Warnings:** Any unrecognized property name or invalid property value (e.g. `height: auto`, `flex: 0`, `flex: -1`) emits a `tracing::warn!` log and is ignored by the parser. `box-shadow` is ignored without a warning, and an invalid value of a font property (`font-family`, `font-size`, `line-height`, `font-weight`, `font-style`) is ignored with a debug-level log only.
* **No `display: none`:** Hiding elements is done entirely at the DOM structure level using the `bind-show` attribute.
* **Fonts are GUI only:** `font-family`, `font-size` and `line-height` are ignored in the terminal, which enforces one fixed-width font. `font-weight` and `font-style` map onto bold and italic cells there.
* **The `.mono` convention for GUI pages:** a page that goes proportional gives its root element one class, for example `class="page-sans"`, and the rule `@media (render: gui) { .page-sans { font-family: sans-serif; } }`; a `.mono { font-family: monospace; }` rule (unconditional, the terminal ignores it) goes after it. Put `class="mono"` (or `class="muted mono"`) on every element whose content relies on column alignment or a monospace look: code samples, command lines, `[Q] Exit  [Tab] ...` key hints, space-aligned tables, ASCII art, bars. Fonts inherit, so `.mono` on a container covers its children, and an element's own `font-family` beats the inherited one. Do not select by tag (`text { font-family: ... }`): that would also win over a `.mono` set on a parent. All pages in `examples/` follow this; a frozen all-monospace copy of them lives in `oxiterm-server/tests/traces/pages/examples_mono/` for the tests of the monospace path.
* **No Corner Rounding in TUI:** `border-radius` has no effect in the terminal; the only way to get rounded corners there is `border-style: rounded;`.
