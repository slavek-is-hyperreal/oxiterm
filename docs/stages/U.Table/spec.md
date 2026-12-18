# U.Table: native `<table>` element

Status: in review (implemented on branch `uitable`, not merged). Roadmap: [oxiui.md, U.Table](../../roadmap/oxiui.md#s-u-table). Next stage that reuses the binding format: U.Chart.

## 1. Goal and use cases

Dashboards (the first user is a build-server dashboard) need tables whose columns line up, whose cells can be coloured one by one, whose rows are fed live by an App Server and can be clicked, and that a screen reader reads as a table. Three screens drive the design:

1. Build list: id, project, target, status, duration, started. 50 to 500 rows, live: a new build is added at the top, a status cell changes `queued` to `running` to `ok`/`failed`; a click on a row sends the build id to the App Server.
2. Matrix: rows are CPU targets, columns are operations (10 to 40), every cell is PASS/FAIL/partial/n.a. with its own colour; the header row stays visible while the body scrolls.
3. Benchmark comparison: a name, two millisecond columns right-aligned, and a ratio cell coloured better or worse.

## 2. Decision: lower to existing nodes (no new `NodeTag`, no wire change)

`<table>`, `<tr>`, `<th>`, `<td>` are an authoring syntax. The parser lowers them to the nodes that already exist:

| Markup | Lowered to | `attrs.table_role` |
|---|---|---|
| `<table>` | `Box` (column) holding the head rows and one body `Box` | `Table` |
| (implicit) | `Box` (column) holding the body rows; carries the scroll style of the table | `Body` |
| `<tr>` | `Box` (row) | `Row` |
| `<th>` | `Box` (row) with one `Text` child | `HeaderCell` |
| `<td>` | `Box` (row) with one `Text` child | `Cell` |

`table_role` is a new `Option<TableRole>` field of `NodeAttributes` (`#[serde(default, skip_serializing_if)]`, so the serialised form of every existing node is unchanged). It is read by the TCSS cascade (selectors `table`, `tr`, `th`, `td`), the layout pre-pass, the accessibility tree and the data expansion.

Consequences:

* The display list, the cell renderer, the SSH emitter, the diff engine, the archaic converter, the GUI client and the committed `oxiterm_local_bg.wasm` consume ordinary boxes and text: no frame format, display-list item, `NodeTag` or ARIA version change. The only change a client sees is two new ARIA mirror role strings (section 9), which an older client renders as a plain group.
* The browser local-mode bundle embeds the parser and core, so it needs a rebuild (CI does it: `wasm-pack build`) before `?local=1` pages can use tables; the bundle is not edited by hand.
* The existing `NodeTag` matches (about ten, exhaustive) are untouched.

## 3. Markup

### 3.1 Static table

```html
<table class="builds" max-col="30">
  <tr><th>Target</th><th align="right">A (ms)</th><th align="right">B (ms)</th><th align="right">Ratio</th></tr>
  <tr><td>sort</td><td align="right">12.4</td><td align="right">10.1</td><td class="better" align="right">0.81</td></tr>
</table>
```

* Children of `<table>`: `<tr>` only (anything else, and any text between rows, is a parse error: `<table> may only contain <tr>`; table tags are matched exactly in lower case like every other tag, because the parser matches close tags literally and reads an unknown open tag as text, so `<TR>` would otherwise swallow the rest of the page). `<thead>`/`<tbody>`/`<tfoot>`/`<caption>`/`<colgroup>`/`<col>` are recognised as whole words (so `<thead>` is never read as `<th>`) and refused with a message (use leading `<th>` rows). A name that merely starts like a table tag (`<tdx>`, `<trx>`, `<tablet>`) is not a table tag at all.
* Children of `<tr>`: `<th>`/`<td>` only. Children of a cell: text, or `<text>`/`<button>` elements only (the column plan measures those two; an `<input>`, `<box>`, `<img>` or `<for>` in a cell is a parse error). A `<table>` inside a table is refused (parse error): nested tables have no width model.
* The leading rows made only of `<th>` form the head. They stay fixed when the table scrolls (section 7). All other rows are body rows.
* Cell attributes: `class`, `id`, `style`, `align="left|right|center"`, `event-htmx` (a clickable cell). Row attributes: `class`, `id`, `style`, `event-htmx` (a clickable row).
* Table attributes: `class`, `id`, `style`, `max-col` (cap of one column in cells, default 40, range 4..=200), `rows` (data binding, 3.2), `row-action` (3.2).

### 3.2 Data-bound table

```html
<table rows="builds" row-action="open_build" class="builds">
  <tr><th>ID</th><th>Project</th><th align="right">Duration</th><th>Status</th></tr>
</table>
```

* `rows` names a `List` state key. The static rows of the table (the header, and any fixed rows) stay; one row is generated per list item and appended after them, in list order. A change of the list re-expands exactly like `<for each>`.
* Row action: `row-action` is the action of every generated row. The row `id` of the item is put in place of `{id}` when the action contains `{id}`, otherwise appended after a `:` (`open_build` becomes `open_build:b-1042`; `set:selected={id}` becomes `set:selected=b-1042`). A row without a valid `id` is not clickable.
* The row id and the row action are the only way data reaches an action, and the id is restricted (section 8).

Item formats. A list item is a string. The patch path (`session_state.rs`) stores a JSON *string* element as its raw text, without quotes, and any other element (object, array, number) as its JSON text. So an App Server that sends `{"builds": [{"id":...}, "a\tb"]}` produces the items `{"id":...}` (JSON text) and `a<TAB>b` (plain text), and format 3 and string cells inside `cells` both work:

1. JSON object, the full form: `{"id":"b-1042","class":"failed","cells":["b-1042","core","avx2",{"t":"FAIL","c":"fail"},"3m 12s"]}`. `cells` elements are a string or `{"t":text,"c":class,"a":"l|r|c"}`; numbers and booleans are printed; `null` is an empty cell. `id` and `class` are optional.
2. JSON array of cells (the same elements): `["b-1042","core",{"t":"PASS","c":"pass"}]`.
3. A plain string: cells separated by a tab character, no classes.

An item that is not one of these, or whose JSON is invalid, is shown as one row with the item text in the first cell (nothing is silently dropped, a bad item is visible to the author). Rows with more cells than the table has columns grow the table up to the column cap; missing cells are empty.

Column alignment of generated rows comes from the header: a generated cell takes the `align` of the `<th>` of the same column (a cell `"a"` overrides). Column width comes from the content (section 4) or from the header cell's `width`.

### 3.3 Styling

TCSS applies to `table`, `tr`, `th`, `td` selectors and to classes. Built-in defaults (lowest priority, overridden by any rule): `th` is bold, every cell has one column of right padding (the column gap), rows are flex rows. The colours (`color`, `background`) of a cell are given to its text child, so `.fail { color: #fff; background: #c0392b; }` colours the whole cell. `tr:hover` works (the row is one box). Use any class from the page `<style>`; a class that the page does not define has no effect.

Because a lowered cell is a box, a TCSS `width` on a header cell fixes the width of that column (cells), and `overflow-y`/`height` on the table scrolls the body (section 7).

## 4. Column width model

The layout engine plans the columns at the start of every `LayoutEngine::compute` (`table::plan_tables`) and applies the result while it builds the Taffy styles (`style_for`): every cell gets a fixed width, so the rows, which are flex rows of fixed-width cells, line up. **The plan never writes into the document**: the node styles stay exactly what the cascade produced, so `:hover` styles (which replace a node's style with its hover copy), the incremental reconcile and `verify_against_rebuild` (which re-runs layout on a clone) see the same inputs. The plan is a pure function of the document, the viewport columns and the fonts.

1. Per column: the widest cell content (Unicode display width in cell mode, saturating; for a text child whose font is not the default mono face in GUI mode, the shaped max-content width from the same text cache the text nodes use, rounded up to whole cells), capped at `max-col`, plus the cell's padding and border.
2. A header cell with a TCSS `width` or a `width="N"` attribute (cells) fixes its column (the first cell of the column that has one wins).
3. The total must fit the table's budget: its TCSS `width`, else the viewport columns, minus the table's own margin, padding and border, and one column for the scrollbar of a scrolling body (so the head and the body columns end at the same place). While it does not fit, the non-fixed columns are reduced to a common level (the largest whole level at which the sum fits), never below 4 cells. If even 4 cells each do not fit, the table is wider than the budget and the page overflows (documented; set an explicit `width`).
4. A cell whose content is wider than its (narrowed) column gets a clip on its text child: the text child's width is set to the cell's inner width and its minimum width to 0, so the text painter, which only emits glyphs inside the node's rectangle, cuts it at the cell edge. Cells that fit have no such override, so an ordinary table pays no clipping cost, and no `overflow-y` clip box is created per cell.
5. The plan is recomputed on every layout; the Taffy reconcile compares styles and touches only cells whose width changed. Widths follow the content with no hysteresis (a wider value widens its column, a shrinking one shrinks it).

Proportional fonts: supported in GUI mode through the shaped measure above (tested: columns still share one left edge with `font-family: sans-serif`); the fractional widths are rounded up so a cell is never narrower than its text.

Alignment: a cell is a flex row; `align="right"` is `justify-content: flex-end`, `center` is `center`, taken from the cell's `align` attribute (generated cells inherit it from the head cell of the column when they are built). Not a TCSS property: TCSS has no `text-align`.

## 5. Limits

All constants live in one place (`oxiterm-renderer/src/table.rs`).

| Limit | Value | When exceeded |
|---|---|---|
| columns per table | 64 | cells beyond the 64th are dropped (parse: error with a message; data: dropped) |
| generated rows | 1000 (the list limit is 1000 items) | rows beyond the limit are dropped and one last row shows `(+N rows not shown)` |
| cells per table (static + generated) | 20,000 | static: parse error; generated: rows beyond the budget are dropped as above |
| characters of one cell | 200 chars, then `max-col` cells | truncated with `~` |
| item length | the patch limit (64 KiB per string) | item shown as text in one cell |
| fixed column width, cell padding | clamped to 1000 cells; NaN and infinity count as 0 | the level search is a binary search over at most 400 levels; a width of 4,000,000,000 cannot stall layout |
| class names per cell | 3, each 1..=32 of `[A-Za-z0-9_-]` | extra or invalid names are dropped |
| row id | 1..=64 of `[A-Za-z0-9_-]` | the row is not clickable |
| markup depth | the THTML parser has no depth limit of its own (a pre-existing property, noted in the BAD ACTOR list); the table lowering adds none | a nested `<table>` is refused; the lowering recurses only through table structure and cell children |
| text of a cell | control characters (U+0000..U+001F, U+007F, U+0080..U+009F) are replaced by a space; bidi controls are removed | applied at build time |

## 6. Live updates

* A patch to the `rows` list re-expands the table: `expand_all_for_nodes` (called after every state patch, action and script render, like `<for>`) also expands every `<table rows>`.
* Reuse: a generated row is keyed by (item string, occurrence), the occurrence being how many identical items came before it in the list. A row whose item is unchanged keeps its nodes (so Taffy and the text caches keep it); two identical items are two rows with two distinct node ids (a single id listed twice would be painted twice and defeat the layout reconcile). A changed status cell changes the item text, so that row is rebuilt with the new class. A new row at the top, an appended row, a removed row and a changed class are all the same operation: the body's child list is replaced by the static rows plus the ordered reused-or-built rows.
* Removed rows are freed from the arena with their cells and text (`<for>` leaks its removed clones; a table patched ten times a second must not). The event loop then (a) rebuilds the parent map and the focusable list, so a click or Tab on a row that arrived with a patch finds its `event-htmx`; (b) moves the focus from a freed row to the rebuilt row of the same record (same row id), or lets the focus rule pick the first focusable node when the record is gone; (c) drops hover and drag state that pointed at a freed node. Freed ids are reused by the arena at once, so (b) and (c) are what keeps the focus from landing on an unrelated row that took the slot.
* Styles of generated rows are resolved when they are built, from the page stylesheet kept with the document arena (`NodeArena::styles`, set by the parser next to `scripts`, together with the render mode so `@media (render: ...)` rules apply the same way). The stylesheet is shared (`Arc`), so cloning a document stays cheap. `:hover` styles are computed for generated rows too. A document without a stylesheet (built programmatically) gets the built-in defaults only.

## 7. Scrolling and the sticky header

`overflow-y: scroll|auto|hidden` and `scroll-anchor` on `<table>` are moved to the body box, which becomes `flex: 1` when the table has a `height`. The head rows are outside the body, so they stay in place while the body scrolls inside the table box ([U.Scroll](../../roadmap/oxiui.md#s-u-scroll): wheel, touch, keyboard, scrollbar, `scroll-anchor: end`). The move runs after the cascade, both at parse time and for generated rows. A table without `overflow-y` is an ordinary block that grows with its rows and scrolls with the page. The first column is not sticky (not planned).

## 8. Security

* Data never chooses a verb, a state key or a page. The action of a row is the author's `row-action` plus a sanitised id (`[A-Za-z0-9_-]`, 1..=64): no `:`, `=`, `;`, `,`, `.`, `/` or space, so an id cannot end in `.thtml`, cannot start `open:` or chain a second action (the action string is split on `;` and `,`). `row-action` is validated at parse time: non-empty, at most 128 characters, no control characters, and `{id}` may appear at most once and only directly after an `=` (so `set:selected={id}` is accepted; `set:{id}=1`, which would let data choose the state key, and `page-{id}.thtml`, which would let data choose the page, are parse errors). Without `{id}` the id is appended to the last sub-action, so that sub-action must not be a built-in verb (`inc`, `dec`, `toggle`, `set`, `append`, `clear`, `open`): `row-action="toggle"` or `inc:count` would make the id (part of) a state key or an address, and is a parse error (BAD ACTOR BA-UT-05).
* A data class is restricted to `[A-Za-z0-9_-]`, 32 characters, 3 per cell and row; it can only select rules the page itself defines.
* Cell text is plain text: no markup is interpreted; control characters become a space and bidirectional controls are dropped, at build time (static and generated).
* The table is capped (section 5) before any layout happens, so a patch of 1000 rows of 64 cells is bounded work; a bad item is shown, never executed.

## 9. Behaviour by mode

* Cell mode, SSH, archaic: ordinary boxes and text, so the same columns appear. Archaic levels A3 to A5 are monochrome (A1 is 256 colours, A2 16): a PASS/FAIL matrix must carry the verdict in the text (the demo does); colour is for emphasis only.
* GUI mode: the same boxes; borders and radius from TCSS apply to cells and rows.
* Local mode (WASM core in the browser): same core and parser, so the same expansion and layout; needs the bundle rebuilt.
* Accessibility: `AtSpRole` gets `Table`, `RowGroup`, `Row`, `Cell` and `ColumnHeader`. The only consumer of the mirror is `index.html` (the native GUI and the local-mode bundle ignore it); nothing serialises `Node`/`NodeAttributes` to a client, and no closed enum or `deny_unknown_fields` sees the new roles or the `action` key. The ARIA mirror (`0x37`, version stays 1) sends the role strings `table`, `rowgroup` (the body), `row`, `columnheader`, `cell`; `index.html` builds a `div` with that `role` for each (an older client would draw them as a plain group, the default branch). Normally any node with `event-htmx` is announced as a `button` and its children are swallowed; a clickable **row** is the exception: it stays `row` (its cells stay visible to a screen reader) and carries `"action": true` (omitted when false), for which the client adds a click handler that presses the row like a pointer; it is also reachable by Tab/Enter as any `event-htmx` node. Cells of a row are kept in the mirror even when empty (dropping one would shift the columns). A cell cut to fit `max-col` is named with its full text (`attrs.alt` of the cell, set when the text is cut; the painted text child stays the cut one). The cache key of the ARIA mirror includes the table role. The linear fallback (`--a11y`) prints a row as `cell | cell | cell` with the full text.

## 10. Not in this stage

Column and row spans, `<caption>`, sorting by clicking a header, horizontal scrolling (there is no `overflow-x`), a sticky first column, resizable columns, nested tables, per-column fractional widths. Sorting is the App Server's job (send the rows in the order wanted).

## 11. Measurements

Release build, the remote 6-core build host, TUI mode, fake clock (no sleeps).

| Case | Time |
|---|---|
| a table of 64 columns x 300 rows (19,200 cells, the cell limit): parse | 263 ms |
| the same: first layout / second layout (nothing changed) | 120 ms / 35 ms |
| 500-row build list (6 columns, 3,000 cells), first patch, expansion + layout + render | 51 ms |
| one status changed (one row rebuilt) | 23 ms |
| a build added on top | 27 ms |
| the same list patched again, unchanged | 19 ms |

The unchanged-list case is the render of 3,000 cells (patch handling, expansion and render together). Any patch that frees nodes forces a full Taffy rebuild on the next layout; the numbers above include it. A 500-row table updated at 10 Hz costs about a quarter of the time budget of that machine; 20 to 27 ms is more than one 60 Hz frame (16.7 ms), so such a table updates at most about 40 times a second. Debug builds also lay everything out a second time (the cross-check) and are not measured.

## 12. Risks listed for the BAD ACTOR round

Huge static and generated tables (the parser builds the whole tree before the 20,000-cell refusal, so a page of 10^6 cells is parsed first; the renderer-wide parser has no input size limit of its own); wide Unicode (width 2, combining, zero width, ambiguous width in a clickable row); a class or action injected through patched data (restricted as in section 8); layout cost of 20,000 cells per frame (section 11); hostile `width`/`padding` numbers (clamped, tested); id collisions in the row cache (identical items get separate nodes; the "not shown" notice is kept apart from the items); arena growth by live updates (rows are freed; tested over 30 rebuilds); freed ids still known to `animation_controller` (fixed in the BAD ACTOR round: the expansion makes the controller forget every freed id, and the focus and the A5 menu never follow a reused id; see [bad-actor.md](bad-actor.md)); `expand_all_tables` un-hovers a hovered table row on every patch, so a `tr:hover` highlight blinks off until the pointer moves; the column plan takes a fixed width from any cell of the column, not only the header cell; a `:hover` colour on a cell reaches the cell box but not its text child (the colour copy is for the base style only); a `<table rows>` in a `<for>` template is refused when the template is expanded.
