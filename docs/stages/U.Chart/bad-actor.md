# U.Chart BAD ACTOR (round 1, 2026-12-20)

Adversarial review of the native `<chart>` element ([spec](spec.md)) on branch `uichart`, together with two fixes merged from `dev` without a review of their own (the `<for>` template detached from the tree, `--no-auth` accepting the SSH `none` method). Threat model as in [U.Table](../U.Table/bad-actor.md): page markup and App Server data semi-trusted, client input untrusted. Method: repro tests through the real patch path (`oxiterm-core/tests/bad_actor_uichart.rs`), plan and painter tests against hostile ranges, sizes and boxes (`oxiterm-renderer/tests/bad_actor_uichart.rs`), real SSH handshakes (`oxiterm-server/tests/ssh_no_auth.rs`), a random patch sequence test, release timings.

Only fixed findings are listed. Each is fixed in its own commit with a regression test that failed before the fix.

| id | sev | finding | fix | regression test |
|---|---|---|---|---|
| BA-UC-01 | P2 | A fixed `min` above all the data (or `max` below it) turned the scale over: the synthetic range for `hi <= lo` stayed inverted, and a value below `min` was drawn as a full bar (`min="100" values="3,7"`, axis from 95 down to 12). | The range is widened away from the fixed bound, never past it. | `a_fixed_bound_beyond_the_data_never_turns_the_scale_over` |
| BA-UC-02 | P2 | More series than rows (horizontal bars) or columns (vertical bars): the first group was drawn anyway and its bars left the chart box (to row 9 of a 5-row box). In cell mode the painter clips only to the screen, so 8 series from an App Server painted over the elements below the chart. A lone line point on the right edge also reached 0.05 cells past the box in GUI mode. | A bar that does not fit the plot is not drawn; the dot of a lone point goes inwards. | `nothing_is_painted_outside_the_box` |
| BA-UC-03 | P2 | The two-series-per-row painter computed the cell index before its bounds check: a chart scrolled above the top of the screen (negative origin) panicked with a multiply overflow in debug builds. | Index after the check. | `a_chart_partly_above_or_left_of_the_screen_does_not_panic` |
| BA-UC-04 | P2 | `text_summary`, part of the ARIA cache key of every chart on every GUI frame, built the whole text of 8 series x 2000 categories before cutting it to 4000 characters (18.7 ms per call in a debug build). | Category lines stop once the budget is passed (same result); 129 us in release for 8 x 2000. | `huge_boxes_and_numbers_stay_in_the_wire_limits` (prints the time), existing ARIA cache test |
| BA-UC-05 | P2 | `<for>` items were cloned without a style: class, tag and inline rules did not reach them, and a static `<chart>` in a template had a 0 x 0 box. (Older than the detach fix.) | A clone copies the computed style and `:hover` style of its template. | `for_items_are_styled_by_the_page`, `a_static_chart_in_a_for_template_is_drawn` |
| BA-UC-06 | P2 | After an App Server patch the parent map was not rebuilt, so a click on a `<for>` item that came with the patch never reached the clickable box around the list. | `expand_all_for_nodes` rebuilds the parent map. | `a_click_on_a_pushed_for_item_reaches_the_clickable_box_around_the_list` |
| BA-UC-07 | P2 | `expand_all_for_nodes` walked the whole arena, so it also expanded detached templates and the `<for>` nodes of every earlier generation of items: a 10 x 10 nested list grew by 30, 130, 1130, 2130, ... nodes on successive pushes. | Only `<for>` nodes in the tree are expanded, top-down (a nested list in a new item expands in the same pass). | `nested_for_does_not_multiply` |

## What held up

* SSH `none`: normal mode neither offers nor accepts it, and a rejected `none` leaves no session and no channel. With `--no-auth` the session registry limit and the per-connection channel limit hold, the rate limiter runs before any authentication method, and the identity is `Guest` (never `SshKey` or `SshPassword`).
* Hostile numbers (NaN, infinities, subnormals, 1e308, -0, values at 1e15), JSON items with ESC and bidi characters in names, bad JSON, random patch sequences in boxes from 1 x 1 to 300 x 40: no panic, no control or bidi character on screen.
* Boxes of width/height 0, 1, 65535, 1e30, negative, percentages lay out and render; a huge GUI box is cut to the 512 x 256 plan.
* The nesting limit of 128 holds in the wasm bundle (node, local mode and playground) and in a release build of the whole loop on a 2 MiB stack. A debug build of the whole loop needs more than 2 MiB at the limit (tests give it 16 MiB).

## Measurement (known issue, U.PatchOps)

Each `<for>` re-expansion leaves the old items in the arena. Release, a 200-item list pushed 1000 times: 200 nodes (1080 bytes each) and about 226 KB of resident memory per push; a push takes 2.6 ms at first and 17.8 ms after 750 pushes, because several passes iterate the whole arena (before BA-UC-07: 6.3 ms and 44.9 ms).
