# U.Chart: native `<chart>` element

Status: in review (implemented on branch `uichart`, not merged). Roadmap: [oxiui.md, U.Chart](../../roadmap/oxiui.md#s-u-chart). Reuses the data binding of [U.Table](../U.Table/spec.md). First user: the KOVAL build-server panel (github.com/slavek-is-hyperreal/KOVAL).

## 1. Goal and use cases

1. Benchmark comparison: grouped bars, engine A against engine B for about 30 benchmarks, with a reference line at ratio 1.0.
2. Build durations over time: a line chart of up to a few hundred points, live-appended by an App Server.
3. A sparkline: the last 50 build times in one text row (a page row, or a table cell fed by an App Server).

Data comes from App Server patches (`List` state values, items stringified; patch limits 100 keys, 64 KiB per string, 1000 items).

## 2. Decision: one box, no child nodes, no wire change

`<chart>` is parsed to one `Box` node whose `NodeAttributes.chart` holds the model (`ChartSpec`: kind, orientation, series, labels, unit, reference, ...). There is no node per bar or point, so a live update never allocates or frees nodes: unlike U.Table there is no focus, hover or animation id to fix up (the BAD ACTOR classes BA-UT-02..04 cannot occur). The size of the box comes from TCSS (or a default), never from the data, so the layout is independent of the data and a patch only repaints.

* Cell mode, SSH, local mode, archaic levels: the node produces a `Legacy` display item; `Renderer::paint_content` calls `chart::paint_cells` (it knows the archaic level). Nothing new in the cell sink, the diff engine, the SSH emitter or the archaic converter.
* GUI mode: `chart::gui_items` emits ordinary display items: `Fill` rectangles (bars), `Path` strokes (lines, reference line) and cell-wise `Text` runs (labels, ticks, legend). The wire format already carries all of them (wire version 2/3 unchanged), the GUI client, the framebuffer and GPU sinks already paint them.
* The accessibility tree: role `img`, name = the text form of the data (section 7); the ARIA mirror key includes the text form, so a patch reaches screen readers.
* The committed browser bundles embed the parser and the renderer, so they need a rebuild to accept `<chart>` (done in a separate commit of this branch).

A chart in a row container needs a width (`chart { width: 76; }`); in a column container it fills the width. Without a height a bar or line chart is 12 rows high, a sparkline is one row and as wide as it has static values (20 columns when bound).

## 3. Markup

```html
<chart type="bar" orient="h" names="engine A,engine B" labels="sort,json,matmul"
       values="12,30,7;10,35,9.9" ref="25" ref-label="limit" unit="ms" style="height: 12;"/>
<chart type="line" series="times" label-key="when" unit="s" style="height: 10;"/>
<chart type="spark" series="last50" style="width: 50;"/>
```

Attributes (all optional): `type` = `bar` (default) | `line` | `spark`; `orient` = `v` (default) | `h` (bars); `values` (static data: series separated by `;`, numbers by comma or space, `-`, `n/a`, `nan` or `null` is a gap); `labels` (category labels, comma separated); `names` (series names); `colors` (series colours, `#rrggbb`, a colour name or 0..255, then the built-in palette); `series` (a `List` state key, section 4); `label-key` (a `List` state key of labels); `ref` (reference line value) and `ref-label`; `min`, `max` (value range, default: data and reference, bars from 0); `unit` (appended to axis numbers and the text form, at most 8 cells); `legend` = `auto` (two or more series) | `on` | `off`; `alt` (accessible name); `class`, `id`, `style`.

A bad value is a parse error with a message (unknown `type`/`orient`/`legend`, a value that is not a number, `ref`/`min`/`max` not finite or beyond 1e15, `min >= max`, a colour that is not one, `series` together with `values`, `label-key` without `series`, `labels` without data, any content inside `<chart>`). `chart` is a TCSS tag selector. A `<chart series>` inside a `<for>` template is refused when the template expands.

## 4. Data binding (the format of U.Table)

`series="key"` names a `List` state key; an App Server fills it through `POST /sessions/{id}/patch`. Two shapes, decided per list:

1. **One series:** every item is one number (`"31"`, `"-"` for a gap). The newest point is last: the App Server (or `append:`) appends.
2. **One series per item:** each item is a JSON array of numbers, a JSON object `{"name":"engine A","values":[..],"labels":[..]}` (`values` elements are numbers or numeric strings, anything else is a gap; `labels` are used when no `label-key` and no `labels` attribute is given, the first series that has them wins), or plain numbers separated by comma, semicolon or space. An item that is not JSON after `{`/`[` becomes a series named `(bad item)` with no points, shown rather than dropped.

`label-key="when"` is a second `List` key with one label per point. In the table expansion a cell object may be `{"spark":[numbers],"w":20}`: the cell text is a sparkline (4..=40 columns), so a build row can carry its last durations.

Update path: after every state patch, action and script render the event loop calls `expand_all_bound`, which runs the table expansion and `expand_all_charts`. `expand_chart` rebuilds the model data from the list and compares it with the current one; only a different result marks the node dirty and requests a render. No node is created, so there is nothing to free.

## 5. Limits and hostile values

| Limit | Value | When exceeded |
|---|---|---|
| series | 8 | the rest are dropped; the number is `omitted_series` and shown in the text form |
| points per series | 2000 | bars keep the first points, lines and sparklines the newest; `omitted_points` |
| numbers read from one item | 4 x 2000 tokens | the rest is ignored |
| a number | finite, magnitude <= 1e15 | NaN, infinity and larger values become a gap (`ChartNum::MISSING`); `-0.0` equals `0.0` |
| label / name / unit | 40 / 24 / 8 cells | cut with `~`; control and bidi characters removed, a wide character becomes `?` (every label character takes one cell) |
| plan size | 512 x 256 cells | a larger box is painted in its first 512 x 256 cells |
| text form | 4000 characters | cut with `~` |
| minimum area | 12 x 4 cells | a one-line notice `chart too small` |
| path commands | at most 2 points per plot column per series, 1024 per reference line | long series are reduced to the minimum and maximum of each column bucket (a spike survives) |

All range arithmetic is on values already clamped to 1e15, so `max - min` cannot overflow; a flat series or an all-equal range gets a synthetic range; a chart without a finite number says `no data` (with the series names, so a `(bad item)` is visible).

## 6. Drawing

Bars: vertical or horizontal, grouped (one bar per series in a group, bar width 1 to 6 cells, a gap column between groups when it fits), bars grow from zero (a negative value is a bar of length zero; the text form has the number), partial cells use the eighth blocks `▁..▇` / `▏..▉`. Groups that do not fit are not drawn and `+N more` says how many. Two series that do not get a row each (horizontal bars) share one row (upper half series 0, lower half series 1, `▀`/`▄` with the series colours as foreground and background): 30 benchmarks of two engines take 30 rows, so a box of 34 rows shows all of them. Vertical bars at 80 columns hold about 20 groups of two series; use horizontal bars for more.

Lines: braille (2 x 4 dots per cell) in cell mode, `Path` strokes in GUI mode, one colour per series, broken at gaps; the first and last label under the axis. Reference line: dashed `┈`/`┆` (cell mode, over the bars only where no bar covers it) or a dashed path (GUI), in red, named in the legend row with its value.

Axes: a value axis with the largest, the middle (from 7 plot rows) and the smallest tick, and an axis frame; the legend row (swatch and name per series, the reference key) on the first row. Sparkline: eight levels `▁▂▃▄▅▆▇█` between the smallest and largest valid value of the last `width` points, `·` for a gap, a flat series half high.

Colours: the series palette is built in (8 colours, `colors` overrides); text uses the node colour. A chart on a coloured background inherits the background of the node.

### Archaic levels

| Level | bar | line | spark |
|---|---|---|---|
| A0, A1 | blocks | braille | blocks |
| A2 (16 colours, CP437) | blocks | text form | blocks |
| A3, A4, A5 | text form | text form | one line of numbers |

At A3 to A5 (and for a line at A2) the box shows the text form of section 7, cut to the box height with a last line `(+N more lines)`. The block characters `▁..▇` have fallbacks at A2..A5 for the places that still draw them (the `▇` entry was missing and is added). The teletype level prints the chart like any text; an unchanged chart is not printed again and a live chart is held to the unsolicited-print gap like every other bound value. A page whose A5 output matters should give the chart enough rows (the text form of 30 benchmarks is 32 lines); the complete numbers are always in `--a11y` and the accessibility tree.

## 7. Text form and accessibility

`text_lines` is the numbers: a title (`alt`), `bar chart, 2 series, 30 categories`, one line per category (`sort: engine A=12ms, engine B=10ms`), or per series for lines (`build: 300 points, min 3s, max 9s, last 5s` and the last ten values), `reference line at 1`, and the omitted counts. The accessibility tree gives the chart the role `img` with the text form (capped) as its name; `--a11y` prints the lines. The ARIA mirror cache key contains the text form, so a data patch produces a new mirror (test in `oxiterm-a11y`).

## 8. Measurements

Release build, the remote 6-core build host, fake clock, 80 x 60 cells, whole `patch + 2 ticks` including expansion, layout and render (`oxiterm-core/tests/chart_live.rs`).

| Case | Time |
|---|---|
| 300-point line chart, first patch | 177 us |
| one point appended | 135 us |
| the same list again (unchanged) | 216 us |
| 30 x 2 bars (34 rows), first patch | 190 us |
| one value changed | 159 us |

Render only (one frame, parse excluded, `oxiterm-renderer/tests/chart.rs`): 300-point line 51 us (cell mode) / 36 us (GUI); 30 x 2 bars 58 us / 34 us. These are far below one frame because a chart paints a few hundred cells and owns no nodes. The patch numbers are small partly because the fake clock does no waiting; they bound the CPU work, not the wall time of a real session.

## 9. Not in this stage

Stacked bars, area fills, scatter, logarithmic scales, secondary axes, tooltips and hover values, zoom, a chart in a table cell as markup (a sparkline in a cell comes from `{"spark": ...}` data), a time axis (the x axis is the point index with first and last label), legends for more than the first row, rounded GUI bar corners, proportional-font labels.

## 10. Risks listed for the BAD ACTOR round

The label cell-width model (a wide or combining character is replaced, not measured); braille and block glyphs in terminals without them (A2 and above use text or blocks only); GUI `Path` with 2 points per column per series (about 1600 commands for a 400-column chart); the parser change (`<chart>` is recognised by name before `parse_tag_name`, errors are carried in `ParsedNode.error` because a failing child is read as text by its parent); `expand_chart` compares data by value on every state change (cost is linear in the list size, 2000 x 8 numbers); `text_summary` runs on every ARIA key build for every chart (4000 characters at most); the A5 page prints at most the box height of numbers; static `values` are limited by the page parser, not by an input size.
