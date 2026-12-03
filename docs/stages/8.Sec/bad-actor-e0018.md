# BAD ACTOR report: OXS-E0018 (invisible characters) and reserved `defer` (before 0.0.5)

Target: commits 7cffc95 and de62004 (merged in 9a0659e, D-51). Attacker: Claude Opus 5.5.
Tests: `oxiscript/oxiscript-syntax/tests/bad_actor_e0018.rs` (`e18_*` = findings, `held_*` = attacks that held,
`property_*` = seeded property, `OXI_FUZZ_SEED` convention).

| Id | Severity | Finding | Test | Fix | Commit | Status |
|---|---|---|---|---|---|---|
| E18-01 | HIGH | The machine-applicable comment fix deleted the character, so `oxi check --fix` changed what is code: `/* safe *<ZWSP>/ return 2; /* */` became `/* safe */ return 2; /* */` (hidden code goes live, file then checks clean), and `//<ZWSP>/` became a `///` doc comment (`///<ZWSP>/` the other way round) | `e18_01_comment_fix_does_not_close_a_block_comment`, `e18_01_comment_fix_does_not_change_the_comment_kind`, `property_fix_preserves_tokens_comments_and_literals` | the fix writes one space instead of deleting when the character next to the run (in the original source) is `*` or `/`; plain deletion elsewhere | 2e92aa1 (clippy follow-up cae2609) | fixed |
| E18-02 | MEDIUM | The invisible list missed most of `Default_Ignorable_Code_Point`: Hangul fillers U+3164, U+115F, U+1160, U+FFA0 (the known "invisible identifier" trick), U+034F, Khmer U+17B4/U+17B5, Mongolian U+180B-U+180D/U+180F, U+2065, U+FFF0-U+FFF8, U+1BCA0-U+1BCA3, U+1D173-U+1D17A, U+E0080-U+E0FFF, and all variation selectors (runs of U+FE00-U+FE0F / U+E0100-U+E01EF after one emoji carry hidden data: "emoji smuggling") | `e18_02_every_default_ignorable_is_flagged_after_ascii`, `e18_02_known_attack_characters`, `e18_02_variation_selector_runs_are_rejected`, `e18_02_single_variation_selector_after_a_visible_character_is_fine`, `e18_02_formatter_never_writes_a_bare_selector` | `is_invisible` = Default_Ignorable (Unicode 15) minus variation selectors, plus bidi, U+2028/9, U+FFF9-FFFB, controls. A variation selector is allowed once, right after a raw visible non-space character (`"❤️"`, `1️⃣`, `葛󠄀`); after a space, line break, escape, invisible character or another selector it is E0018. The formatter applies the same rule when it re-emits cooked strings (it would otherwise write `"\u{fe0f}\u{fe0f}"` back raw) | 2e92aa1 (clippy follow-up cae2609) | fixed |
| E18-03 | LOW | One diagnostic (with a formatted message and fix) per invisible character; past the 200-error cap the lexer still formatted one per character: 2M characters took about 8x a clean file of the same size (linear, debug build 3.6 s for 6 MB) | `e18_03_a_run_is_one_diagnostic_with_one_fix`, `e18_03_huge_invisible_input_stays_fast` | one diagnostic and one fix per run (literal: the whole run as escapes; comment: delete or space; between tokens: no fix); nothing is built once the list is capped | 2e92aa1 (clippy follow-up cae2609) | fixed |
| E18-04 | LOW | More than 200 invisible characters on one line: `oxi check --fix` fixed nothing (the capped-progress guard compares per line and undid the round) and printed both "the remaining errors need a manual fix" and "run `oxi check --fix` again", which loops | covered by `e18_03_a_run_is_one_diagnostic_with_one_fix` (a run is now one fix) | runs (E18-03); the "run again" note is suppressed after an undone round. More than 200 *scattered* invisible characters on one line still need two manual steps | 2e92aa1 (clippy follow-up cae2609) | fixed (scattered case open, low) |
| E18-05 | LOW | `defer { g(); }` (the Swift/Zig form people will try) gave E0900 plus two E0001 | `e18_05_defer_block_reports_once` | `defer {` parsed as a block like `arena {` / `trusted {` | 2e92aa1 (clippy follow-up cae2609) | fixed |
| E18-07 | LOW, open | Mongolian free variation selectors U+180B-U+180D, U+180F now always error (Default_Ignorable), so Mongolian text in strings needs escapes; they could follow the same one-after-a-visible-character rule as U+FE0F | - | - | - | open |
| E18-06 | LOW, pre-existing | `type defer = i32;` gives E0001, not E0900; the same for every reserved word (`type await`, `type match`) | - | - | - | open |

## Probes that held

* **Positions and boundaries:** unterminated string, template and block comment containing U+202E, the character
  at end of file, CRLF around it in comments and templates, nested template `${`...`}` and a template interpolation
  `${x<RLO>}`: E0018, every span on char boundaries, no panic (`held_positions_and_boundaries`).
* **BOM rule:** only byte 0 is accepted; a BOM after a comment, after a shebang line or a second BOM is E0018; a
  file that is only a BOM is clean.
* **U+2028 / U+2029 / U+0085** inside a `//` comment are E0018 (an editor may draw them as a line break, the lexer
  does not end the comment there).
* **Literal fix keeps the meaning:** `$` + ZWSP + `{` stays text after the escape is written, `\\` + ZWSP, between
  interpolations, a ZWJ sequence; cooked values and token kinds identical after the fix
  (`held_literal_fix_keeps_the_meaning_next_to_escapes_and_dollar`). A ZWSP right after a backslash is the unknown
  escape E0013 whose message shows `\u{200b}`; no fix is offered there (escaping it would change the meaning).
* **No fix between tokens:** `a<ZWSP>b`, `/<ZWSP>/` would fuse tokens if deleted; no fix is offered
  (`held_no_fix_between_tokens`).
* **No raw strings** exist in the language, so the escape fix cannot change a raw literal.
* **`oxi fmt`** refuses a file with E0018 and leaves it unchanged; `oxi check --fix` is idempotent and the result
  checks clean (CLI probes in scratch, cases: block comment, literals, 500-character run in a string and in a comment).
* **UTF-16 spans:** JSON `utf16` columns are right after astral characters (emoji before U+202E, a tag character
  U+E0041 spans two UTF-16 units); the playground converts byte spans with `utf16_at` from char boundaries.
* **`defer` everywhere like `await`:** member access, object-literal key, enum member, import name and `x as defer`,
  class and interface methods, generic parameter, struct field, label (`held_defer_is_reserved_like_await_in_every_name_position`,
  plus `sec_8sec.rs`). Export lists (`export { f as defer }`) do not exist in the grammar. No `.oxs`, `.idl`,
  template or course file uses `defer` as a name. A union tag string `"defer"` stays valid.
* **Performance:** linear in all positions (0.25 M / 1 M / 2 M characters scale linearly).
* **Property test** (400 insertions of 1-3 characters from 15 classes into literals and comments of the valid
  corpus, seeds 1, 2, 3, 77, 12345, 999 and the default): after applying every E0018 fix the file checks clean, the
  token kinds, comment kinds and cooked literals are those of the broken file, and the formatter output checks clean.
* **cargo-fuzz `oxs_parse`** 120 s with the new dictionary entries (ZWSP, RLO, VS16, VS17, U+3164, `*<ZWSP>/`):
  36 254 runs in 121 s (cargo-fuzz default: release with debug assertions and ASan), coverage 9 128 edges, no crash, no timeout.

## Variation selectors and ZWJ: the rule and the recommendation

ZWJ (U+200D) stays an error in literals for 0.0.5 (D-51, `zwj_emoji_sequence_needs_an_escape`); the fix writes
`\u{200d}`, so a learner who pastes `👩‍💻` gets a one-click repair and the program keeps its meaning. Skin tones
(U+1F3FB-U+1F3FF) are visible modifiers and were never affected; a heart `❤️` and keycaps keep working because a
single variation selector after a visible character is allowed (blocking it would break many beginner programs,
the selector is inserted by phone keyboards).

Recommendation for a later owner decision (not implemented): allow a raw ZWJ in literals and comments only between
two `Extended_Pictographic` characters (optionally with one VS16 or a skin-tone modifier before it). There the
joiner visibly changes the glyph (two emoji become one) instead of hiding text, so it is not Trojan Source; a ZWJ
next to letters, digits, spaces or another invisible character stays E0018. It needs an `Extended_Pictographic`
table (about 80 ranges) and a matching rule in the formatter.

The larger legitimate use of ZWJ and ZWNJ is inside words: Persian, Hindi, Malayalam and other joining or
Indic scripts need them for correct shaping (compare BAD ACTOR R1-05 on the log sanitiser). A later rule could
follow the UAX #31 context rules (A1, A2, B): a joiner is allowed only between letters of a joining script.

Commits: 2e92aa1 (fixes and tests), da4b5ce and 479ab42 (this report), cae2609 (clippy 1.100), 9b4988a (merge of
main). A scan of every tracked text file found no character that the stricter rule now rejects.

E18-02 makes the rule stricter than D-51 as written (new always-error characters, contextual variation
selectors): owner sign-off before the tag.
