# Pure-OxiScript `std/regex` Architecture & Design

Status: research report, 2026-12-04. Read-only analysis against this repository worktree, local `~/.cargo/registry` sources (`regex 1.13.2`, `regex-syntax 0.8.12`, `regex-automata 0.4.19`, `memchr 2.8.3`, `aho-corasick 1.1.5`), and Russ Cox / Andrew Gallant technical references.

Evidence tags: **[code]** (verified in repo or local `~/.cargo/registry`), **[source]** (verified in opened search results/articles), **[estimate]** (OxiScript fuel/size projection).

---

## 1. Motivation & Context in OxiScript

Currently OxiScript has only `rust:regex` (`oxiscript/rustlib/regex.oxs`), a linked-crate shim exposing `isMatch`, `find`, and `replaceAll` with no captures, no match positions, no `findAt`, and no callback `replaceAllWith`, requiring `@rust("regex")` and ~10M+ fuel per Unicode class in `wasmi` (`docs/stages/8.S5/friction-r1.md:174-182`) **[code]**. Across the `8.S5` JS-port rounds (`semver`, `duration`, `color`, `snarkdown`, `dayjs`, `csv`), missing regexes forced ~650+ lines of fragile hand-written byte scanners (`friction-r1.md` S5-R1-13, S5-R2-01; `r2-report.md:27-33`) **[code]**.

---

## 2. Reference Architecture: `regex-automata` & RE2

### 2.1 How `regex-automata` and RE2 Guarantee Linear Time ($O(m \cdot n)$)

* **Russ Cox / RE2** ([*"Regular Expression Matching Can Be Simple And Fast"*](https://swtch.com/~rsc/regexp/regexp1.html), [*"the Virtual Machine Approach"*](https://swtch.com/~rsc/regexp/regexp2.html), [*"in the Wild"*](https://swtch.com/~rsc/regexp/regexp3.html)) **[source]**: Replaces exponential backtracking with Thompson NFA simulation, lazy DFA state caching, and a One-Pass NFA for unambiguous capture patterns.
* **Andrew Gallant (`BurntSushi`) / `regex-automata 0.4.19`** ([*"Regex engine internals as a library"*](https://blog.burntsushi.net/regex-internals/), inspected locally in `regex-automata-0.4.19/src/meta/strategy.rs`) **[code, source]**: Coordinates specialized finite-automaton engines and literal prefilters behind a **`meta::Strategy`** dispatcher:

| Engine (`regex-automata`) | Time / Space Bounds | Captures? | Role in `meta` (`strategy.rs`) |
|---|---|---|---|
| **Prefilter bypass (`Pre`)** (`memchr`, `memmem`, `Teddy`, `aho-corasick`) | Sub-linear / $O(n)$ byte scan (SWAR or SIMD) | Whole-match span only (0 explicit groups, no lookaround) | Bypasses the regex engine entirely when literal extraction is exact (`strategy.rs:229-359`) **[code]** |
| **Dense DFA / Lazy DFA (`hybrid::dfa`)** | $O(n)$ per byte via transition table; lazy DFA caches states on the fly up to capacity, clearing or quitting on thrash | **No** (forward scan finds match *end*; reverse DFA finds *start*) | Primary workhorse for `isMatch` and `find` (match span without captures), plus `ReverseAnchored` / `ReverseSuffix` / `ReverseInner` (`strategy.rs:168-190, 558-566`) **[code]** |
| **One-Pass DFA (`dfa::onepass`)** | $O(n)$ single forward pass; deterministic state + slot-write table | **Yes** | Used when NFA is "one-pass" (no ambiguity in which NFA path to take at each byte, e.g., anchored ISO-date `^(\d{4})-(\d{2})-(\d{2})$`; `onepass.rs:12-40`) **[code]** |
| **BoundedBacktracker** | $O(m \cdot n)$ guaranteed by `(state, pos)` visited bitset | **Yes** | Faster than PikeVM on short haystacks when visited bitset `ceil(states * (len + 1) / 8)` fits memory budget (`backtrack.rs:41-43`) **[code]** |
| **PikeVM** (`nfa::thompson::pikevm`) | $O(m \cdot n)$ worst-case guaranteed via `SparseSet` thread deduplication | **Yes** (all groups, leftmost-first) | Universal fallback supporting every feature, arbitrary input lengths, and multi-pattern searches (`pikevm.rs:1-6`) **[code]** |

### 2.2 Which Engines to Implement First in Pure OxiScript

1. **Phase 1 (MVP / `8.Re` v0): `PikeVM` + `Literal Prefilter` (SWAR `memchr`/`memmem`)**
   * **Why `PikeVM` first:** A single engine (~400–600 lines of OxiScript) handles **100% of supported regexes**, anchored or unanchored, lazy or greedy, all capture groups, UTF-8 boundaries, and any input length with guaranteed $O(m \cdot n)$ worst-case time and **zero ReDoS**.
   * **Why pair it with a Literal Prefilter immediately:** Without a prefilter, an unanchored `PikeVM` restarts/steps an empty-start thread at *every* byte of the haystack. Extracting a required prefix literal or first-byte set (`ByteSet` / `memchr` / `memchr2` / `memchr3` via `i64.load` SWAR from `8.Perf` / `memchr::arch::generic`) skips non-matching regions ~5–20× faster in `wasmi` **[estimate]**.
2. **Phase 2 (`8.Re` v1): `Lazy DFA` (Hybrid) + `OnePass DFA` + thin `Meta` router**
   * Add **Lazy DFA** (forward + reverse `Hybrid` with bounded state cache) for `isMatch` and `find` (used heavily by `replaceAll` when replacement has no capture references, or `split`, or `snarkdown` token matching before extracting captures!). In `wasmi`, a cached DFA step is one array lookup (`next = trans[(state << classShift) + byteClass]`), eliminating `SparseSet` + thread-list swapping.
   * Add **OnePass DFA** for anchored/prefixed patterns with capture groups (e.g., `dayjs` ISO parser, `semver` parser) where captures are extracted in one deterministic array-lookup pass without cloning slot arrays.
   * *Defer `BoundedBacktracker` and `DenseDFA`:* `BoundedBacktracker`'s `states * (len + 1) / 8` bitset fails on large inputs and duplicates PikeVM's niche once OnePass + Lazy DFA exist; `DenseDFA` risks exponential compile-time state blowup and memory bloat inside a fuel-metered guest.
3. **Phase 3 (if needed): `Aho-Corasick` prefilter / multi-literal engine** for large keyword alternations (e.g., `snarkdown` or lexer tokenizers).

---

## 3. How Captures Work in Each Engine

* **Thompson `PikeVM`:**
  * Each active NFA thread carries `(stateId: i32, slots: i32[])` where `slots` holds `2 * (numCaptures + 1)` byte offsets initialized to `-1` (group 0 = overall match).
  * On a `Capture` epsilon transition, the thread records the current byte offset into `slots[slotIdx]`.
  * **Leftmost-first (`MatchKind::LeftmostFirst`):** Threads in the current/next `SparseSet` are ordered by priority (left branch of `|` or greedy `*` before right branch). When two threads reach the same NFA state at the same byte offset, only the **first** (highest-priority) thread is kept (`SparseSet` deduplication), preventing exponential blowup while preserving Perl/JS leftmost-first semantics (`pikevm.rs:79-95`) **[code]**.
  * *OxiScript optimization:* Keep a small pool of `i32[]` slot arrays (or only clone `slots` when a `Capture` transition actually fires on a forked branch, and omit `slots` completely in `isMatch` / `find`!) to minimize `oxiscript-rc` heap traffic.
* **Lazy DFA (`Hybrid`):**
  * **Does not track captures.** When `captures()` is called, `Meta` either (a) runs Lazy DFA forward+reverse to pinpoint `[start, end]` of the overall match and then runs `PikeVM` (or `OnePass`) **only on `text[start..end]`**, or (b) invokes `OnePass` / `PikeVM` directly if anchored.
* **OnePass DFA:**
  * Each transition `(state, byteClass)` stores `(nextState, matchWins, slotMask)` encoding **which capture slots to overwrite** with the current byte index (`onepass.rs:33-38`) **[code]**. Zero thread forks, zero slot-array copies.

---

## 4. Syntax Subset & JS Compatibility

Model syntax directly on `regex-syntax 0.8` (`regex` crate's parser, inspected in `regex-syntax-0.8.12/src/ast/mod.rs:1582-1635` **[code]**):

* **Supported in `std/regex`:**
  * Literals, escapes (`\n \r \t \\ \. \+ \* \? \( \) \[ \] \{ \} \| \^ \$`, `\xNN` ASCII, `\u{...}` / `\uNNNN`).
  * Character classes (`[abc]`, `[^abc]`, `[a-z]`), Perl classes (`\d \D \s \S \w \W`), `.` (any non-`\n`, or any char with `(?s)`).
  * Quantifiers: `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}` and non-greedy `*?`, `+?`, `??`, `{m,n}?`.
  * Grouping & alternation: `a|b`, `(exp)` numbered capture, `(?:exp)` non-capturing, `(?P<name>exp)` / `(?<name>exp)` named capture.
  * Assertions: `^`, `$` (line boundaries with `(?m)`), `\A`, `\z` (text start/end), `\b`, `\B` (ASCII word boundary first; Unicode `\b` optional).
  * Inline & API flags (`ast/mod.rs:1603-1618` **[code]**): `i` (case-insensitive), `m` (multi-line `^`/`$`), `s` (dotall `.` matches `\n`), `U` (ungreedy), `x` (ignore whitespace/comments), `u` (Unicode mode), `R` (CRLF).
* **Explicitly refused at compile time (`Err(RegexError)`):**
  * **Backreferences (`\1`, `\2`):** Refused with a clear error naming the unsupported feature (`regex-syntax/src/ast/mod.rs:302` **[code]**). Matching backreferences in general is NP-complete and breaks linear-time guarantees.
  * **Look-around (`(?=...)`, `(?!...)`, `(?<=...)`, `(?<!...)`):** Refused at compile time (`regex-syntax/src/ast/mod.rs:306` **[code]**). Lookbehind/lookahead cannot run in a simple single-pass Thompson NFA without extra machinery and breaks `OnePass`/simple `PikeVM` invariants.
  * **Migration note for JS ports:** As seen in `snarkdown` (`S5-R2-01` using `\2`), patterns with backreferences or lookahead are rewritten as a linear-time OxiScript regex capturing the delimiter/outer span + a 2-line post-check (`caps.get(1) === caps.get(2)` or `startsWithAt`) **[code]**.

---

## 5. Unicode Classes & Data Size Cost

* **Measured source cost in `regex-syntax 0.8.12`:** Inspecting `regex-syntax-0.8.12/src/unicode_tables/*.rs` locally shows **790,853 bytes (~772 KB)** of Rust source interval tables (`property_bool.rs` 266 KB, `general_category.rs` 159 KB, `case_folding_simple.rs` 68 KB, `sentence_break.rs` 53 KB, `script_extension.rs` 43 KB, `age.rs` 40 KB, `script.rs` 35 KB, `property_values.rs` 34 KB, `grapheme_cluster_break.rs` 33 KB, `word_break.rs` 27 KB, `perl_word.rs` 18 KB, `perl_decimal.rs` 1.9 KB, `perl_space.rs` 651 B) **[code]**.
* **Why this matters for OxiScript:**
  1. Shipping 200–500 KB of Unicode property tables inside every `device` / ESP32 `.wasm` binary is unacceptable.
  2. Building huge NFA range-expansion states at runtime in `wasmi` caused `rust:regex` to burn **~10M+ fuel per Unicode class** (`S5-R1-13` **[code]**).
* **Recommended tiered Unicode design:**
  1. **ASCII-first default or compact Perl tables (`(?-u)` / `asciiOnly`):**
     * Support `perl_space` (~651 B source, ~25 ranges), `perl_decimal` (~1.9 KB source, ~60 ranges), and `perl_word` (~18 KB source) + basic ASCII/Latin case-folding in a **compact sorted `[lo, hi]` interval table** (~10–20 KB total in static passive Wasm data segments via `array.const`, binary-searched in $O(\log k)$).
     * Even better: compile UTF-8 byte-range automata (`regex-syntax::utf8::Utf8Sequences`, MIT/Apache-2.0) directly into byte-level NFA transitions so the matcher itself operates strictly on **UTF-8 bytes** (`0..255`), never decoding code points at match time!
  2. **General Category / Script `\p{...}` tables:** Defer full `\p{...}` property tables to an opt-in sub-module (`std/regex_unicode`) or **compile-time pattern compilation** (Section 6), so programs that only use `\d \s \w` or ASCII pay zero bloat.

---

## 6. Compile-Time Pattern Literals vs Runtime Compilation

| Mode | How it works | Cost & Trade-off |
|---|---|---|
| **Runtime (`Regex.new(pat)`)** | Parses `pat`, lowers to HIR -> UTF-8 byte-range Thompson NFA (enforcing `maxNfaStates` / `maxSize` limit to prevent pattern-bomb OOM/fuel DoS), builds prefilter + Lazy DFA / OnePass lazily. | Necessary when `pat` is dynamic user/config input. Costs parse+compile fuel once per `Regex.new` (keep `Regex` in a module-level `const`/cache, never recompile inside loops!). |
| **Compile-time literal (`@const` / compiler intrinsic)** | When a pattern string is a compile-time constant (`const RE = Regex.compileLiteral("...")` or a compiler-recognized intrinsic), `oxiscript-check`/`oxiscript-lower` invokes `regex-syntax` + `regex-automata` (already MIT/Apache-2.0!) at Rust compile time and emits **only** the compiled NFA/OnePass/DFA transition tables + prefilter literals as static passive Wasm data segments (`array.const`). | **Zero runtime parse/compile fuel, zero Unicode table bloat** (only the transitions actually used by that pattern land in `.wasm`!), and **compile-time syntax error diagnostics** (`OXS-E...`) right in the editor/LSP! |

**Recommendation:** Design `Regex` around an immutable compiled data representation (`NfaProgram` / `ByteClass` / `Prefilter`) so `Regex.new(pat)` builds it at runtime in v0, and a future compiler intrinsics pass can emit the exact same struct from static data segments with zero API changes.

---

## 7. Fuel per Input Byte (`wasmi`)

Estimated costs under `wasmi 2.0.3` (`Limits::fuel_per_call = 10_000_000` **[code]**):
* **Literal Prefilter (`memchr` via SWAR `i64.load`):** ~**2–5 fuel/byte** → scans **~2–5 MB** within 10M default fuel **[estimate]**.
* **Lazy DFA (`isMatch` / `find` on warmed states):** ~**12–25 fuel/byte** (1 byte-class lookup + 1 transition table lookup + loop increment) → **~400–800 KB** within 10M default fuel **[estimate]**.
* **OnePass DFA (`captures`):** ~**25–45 fuel/byte** (transition lookup + conditional slot store) **[estimate]**.
* **PikeVM (`captures` fallback):** ~**80–400+ fuel/byte** depending on active thread count $m$ and capture forks → **~25–125 KB** within 10M fuel without prefilter **[estimate]**.

**Takeaway:** Pairing `PikeVM` with a **SWAR literal prefilter** in v0 and adding **Lazy DFA** in v1 is essential to keep realistic text workloads (`snarkdown`, `csv`, log scanning) well under OxiScript's 10M default `fuel_per_call`.

---

## 8. `std/regex` API Sketch (Pure OxiScript)

Designed to eliminate `S5-R1-13` and `S5-R2-01` directly:

```ts
export struct RegexError {
  message: string;
  offset: i32;
}

export struct RegexOptions {
  caseInsensitive: bool = false; // i
  multiLine: bool = false;       // m (^ and $ match line boundaries)
  dotMatchesNewLine: bool = false; // s
  ungreedy: bool = false;        // U
  unicode: bool = true;          // u (false = ASCII-only classes & byte semantics)
}

export struct Match {
  start: i32; // UTF-8 byte offset (inclusive)
  end: i32;   // UTF-8 byte offset (exclusive)
}

export class Captures {
  // group 0 = full match; 1..len-1 = capture groups
  len(): i32;
  span(group: i32): Match | null;
  get(group: i32): string | null;
  named(name: string): string | null;
  namedSpan(name: string): Match | null;
}

export class Regex {
  static new(pattern: string): Result<Regex, RegexError>;
  static withOptions(pattern: string, opts: RegexOptions): Result<Regex, RegexError>;

  isMatch(text: string): bool;
  isMatchAt(text: string, byteOffset: i32): bool;

  find(text: string): Match | null;
  findAt(text: string, byteOffset: i32): Match | null;
  findAll(text: string): Match[];
  findIter(text: string): RegexMatches; // stateful cursor with .next(): Match | null (zero upfront array alloc)

  captures(text: string): Captures | null;
  capturesAt(text: string, byteOffset: i32): Captures | null;
  capturesIter(text: string): RegexCaptures;

  // $0/$1/${name} expansion + callback replacement (unblocks dayjs S5-R2-01)
  replace(text: string, replacement: string): string;
  replaceAll(text: string, replacement: string): string;
  replaceAllWith(text: string, replacer: (caps: Captures) => string): string;

  split(text: string): string[];
  splitN(text: string, limit: i32): string[];
  captureNames(): (string | null)[];
}
```
*Note on UTF-8 safety:* `findAt` / `capturesAt` must check that `byteOffset` is within `[0, text.byteLength]` and on a UTF-8 code-point boundary (`(byteAt(text, byteOffset) & 0xc0u8) !== 0x80u8`), returning `null` or trapping consistently with `s.slice` (`abi.md`) — never splitting a multi-byte character. Match spans are always valid UTF-8 boundaries when `unicode: true`.

---

## 9. Licences of Recommended Reference Implementations (MIT / Apache-2.0 Only)

Verified directly from `Cargo.toml` files in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`:

| Crate / Source | Version Inspected | Licence | Permitted to port into OxiScript (`MIT OR Apache-2.0`)? |
|---|---|---|---|
| `regex` | `1.13.2` | `MIT OR Apache-2.0` **[code]** | **Yes** |
| `regex-syntax` | `0.8.12` | `MIT OR Apache-2.0` **[code]** | **Yes** (incl. `utf8::Utf8Sequences` & `unicode_tables`) |
| `regex-automata` | `0.4.19` | `MIT OR Apache-2.0` **[code]** | **Yes** (`PikeVM`, `hybrid::dfa`, `onepass`, `meta`) |
| `memchr` | `2.8.3` | `Unlicense OR MIT` **[code]** | **Yes** (SWAR `arch/generic` & `wasm32/simd128`) |
| `aho-corasick` | `1.1.5` | `Unlicense OR MIT` **[code]** | **Yes** |
| Google RE2 | — | `BSD-3-Clause` **[source]** | **Do NOT port RE2 code** (use Russ Cox's articles purely for conceptual background; port code/tables only from `regex-automata` / `regex-syntax` / `memchr` under MIT/Apache-2.0). |

---

## 10. Open Questions for the Owner

1. **Default Unicode mode (`unicode: true` vs ASCII default):** Should `Regex.new("\\w+")` default to Unicode Perl classes (matching Rust `regex`, costing ~10–20 KB static tables for `\d/\s/\w` and deferring `\p{...}` to an opt-in module) or ASCII-only by default on `device`?
2. **`findAt` / `capturesAt` mid-codepoint behavior:** If a caller passes a `byteOffset` in the middle of a multi-byte UTF-8 character, should it trap (`T_BAD_UTF8` like `s.slice`), return `null`, or accept `Result`?
3. **Compile-time regex literals (`const RE`):** Should `8.Re` start purely as runtime `std/regex` (`Regex.new`), or reserve a compiler hook (`@intrinsic` / `const` folding in `oxiscript-lower`) right away so `const` regexes in `std-preview` (`dayjs`, `semver`, `snarkdown`) pay zero compile fuel in `wasmi`?
4. **Regex compilation limits:** What default NFA state / bytecode size cap should `Regex.new` enforce to prevent hostile pattern strings from exhausting `fuel_per_call` or linear memory?
