# 8.S5 friction: summary after rounds R1 and R2

**Date:** 2026-12-04. Source: [friction-r1.md](friction-r1.md) (entries S5-R1-01..25 and S5-R2-01..11), written by the agents that ported JavaScript libraries to OxiScript. Duplicates are merged into one row. The stage column says where the fix belongs; "R3 small" means a batch of small items for the next 8.S5 round.

## Already fixed or about to be merged

| Entries | Problem | State |
|---|---|---|
| S5-R1-06 | an array literal costs one Wasm local per element (limit 12000) | fixed in R2 "language fixes from R1" (`array.const` data segment); BAD ACTOR round running, merge after it |
| S5-R1-16 | an unsigned integer cannot index an array | fixed in the same R2 branch (any integer type as an index) |
| S5-R1-22 | field write through a narrowed `S \| null` struct failed in the lowering | fixed in R1, second slice (regression tests in `oxiscript-lower/tests/s5_r1_findings.rs`) |
| S5-R1-14, S5-R2-02 | no date or calendar | `std/date` v0 written in R2; BAD ACTOR round running, merge after it |

## Open: proposals

| Entries | Problem | Proposal | Stage | Weight |
|---|---|---|---|---|
| S5-R1-13, S5-R2-01 | no regular expressions in pure OxiScript (captures, flags, `replace` with a callback) | `std/regex` in OxiScript: Pike VM (linear time, no backtracking, so no ReDoS), syntax subset of the Rust `regex` crate, captures, `^`/`$` multiline, `execFrom`, `replaceAllWith(callback)`. `rust:regex` stays for native builds | new stage **8.Re "`std/regex`"** (not in the roadmap yet) | high: every text library needs it |
| S5-R2-04, S5-R2-07 | no `std/json` (one `JsonValue` for all libraries), no standard string escaping | `std/json`: `JsonValue` union, `parse`, `stringify`, `escapeString`. CPU part first, GPU path later | **8.3f "`std/json` with a GPU path"**: propose splitting out its CPU part as R3 work, ahead of the GPU part | high |
| S5-R2-06 | no structural `===` on unions and arrays; aliasing surprises when an array is shared | decided as [D-57](../../roadmap/oxiscript.md#d-57) (opt-in `implements Eq`); options were: (a) compiler-derived `equals`/`hash` for structs and unions (opt-in `derives Eq`), plus `clone()` on arrays and classes, or (b) documentation only | **8.S5 R3**, decision first (would become D-57) | medium |
| S5-R1-02, S5-R1-08, S5-R1-11, S5-R1-12, S5-R2-10 | JS interop: no UTF-16 view or offsets, number text differs from JS, no JS coercions, no lenient `parseInt` | one module `std/js` for porting: `utf16Units`, `utf16Length`, `fromUtf16`, `utf8ToUtf16Offset`, `toJsString(f64)`, `jsNumber(s)`, `parseIntPrefix(s, radix)`, `trimJs`. Kept out of `std/string` so ordinary programs do not depend on JS rules | **8.S5 R3** | medium |
| S5-R2-03, S5-R2-05 | `std/string` lacks `indexOfFrom`, `startsWithAt`; arrays lack `insertAt`/`removeAt` | add them (`startsWithAt` also prevents the UTF-8 slice trap of S5-R2-10) | **8.S5 R3 small** | medium |
| S5-R1-09, S5-R2-09, S5-R1-23, S5-R1-24 | `round` is ties-to-even (JS rounds half up); `toString` switches to scientific notation at 1e-4 (JS at 1e-6); no clamp float-to-byte; no `ToUint32` | `std/math` `roundHalfUp`, `clampToByte`, `toUint32Wrapping`; document the `toString` threshold (or move it to 1e-6 to match JS, which is cheap now) | **8.S5 R3 small** | low |
| S5-R1-17 | `join`, `fill` and string building push one byte at a time | memcpy-class intrinsics, template strings in one allocation | **8.Perf "RC elision and allocation fast path"**, slice 2 item (b) | medium |
| S5-R1-19 | a run cannot say how much fuel it used | `oxi run -v` prints fuel used now; full form in D-55 `host:budget` | **8.Lim2 "Measured limits and a warning before the stop"**; `-v` in R3 small | low |
| S5-R1-18 | debug build 100 to 200 times slower than release | `[profile.dev.package.wasmi] opt-level = 3` (and the runtime) in the workspace | **R3 small** (one line, gate measures the effect on CI time) | low |
| S5-R1-21 | a ring of objects needs a nullable `next` | F-7: a class may refer to itself through a non-null field assigned after construction (definite assignment) | **8.S5 list, item F-7** (language) | low |
| S5-R1-03, S5-R1-04, S5-R1-05 | unclear messages: shift trap says "index", `xs.join` gives no pointer to `std/array`, `any` as a name | better texts: "shift amount out of range"; help naming the `std` function; "`any` is reserved" | **R3 small** (diagnostics) | low |
| S5-R1-07 | `host:log` caps limit output | no change (security cap); bigger output through `host:fs` | **8.IO "Files, processes and network for programs"** | low |

## No action (recorded as decisions or notes)

S5-R1-01 (imports stay inside the project directory: a sandbox rule), S5-R1-10 (deterministic `pow`/`sin` differ from V8 in the last place: determinism wins, ports use a tolerance), S5-R1-15 (`f()?.field` is fine as is), S5-R1-20 and S5-R1-25 (notes), S5-R2-08 (keep warning `OXS-W0006`, it found a real truncation), S5-R2-11 (document the Node loader hook for test generators).

## Suggested order

1. Merge what is fixed (R2 language fixes, `std/date`).
2. **8.S5 R3 small**: one implementer session with all "R3 small" rows (strings, arrays, `std/math`, diagnostics, `-v` fuel, dev profile).
3. **8.S5 R3**: `std/js` and the D-57 decision on structural equality.
4. **8.Re `std/regex`** and the CPU part of **8.3f `std/json`**: the two big gaps. Both unblock most of the remaining ports.
