# OxiScript Standard Library Reference (`std/*`)

Stage `8.Std v0`. All standard-library modules are bundled into the toolchain at build time (`oxiscript/std/*.oxs`), so `import { ... } from "std/<module>";` works identically in `oxi check`, `oxi run`, `oxi build`, tests, and the browser playground without filesystem access.

## Module resolution and `@intrinsic`

* Available modules: `std/math`, `std/string`, `std/array`, `std/result`, `std/collections`, `std/date`, `std/csv`, `std/encoding`, `std/random`, `std/regex`, `std/js`, `std/json`.
* Importing an unknown `std/...` module reports `OXS-E0302` with the list of available standard-library modules.
* User projects cannot shadow `std/...` modules.
* **Compiler intrinsics (`@intrinsic("name")`):** functions in bundled `std/*.oxs` files that map 1:1 to OxiIR/Wasm instructions (`abs`, `sqrt`, `floor`, `ceil`, `trunc`, `nearest`, `min`, `max`, `clz`, `ctz`, `popcnt`, `bitcast`, `str_byte`, `str_cmp`, `str_from_utf8`) are marked `@intrinsic("...")`. The checker accepts `@intrinsic` **only** inside bundled `std` modules; using `@intrinsic` in user code is rejected with `OXS-E0123`.

## Built-in members (always available without imports)

* **Arrays `T[]`:** `length`, `push(v)`, `pop()` (`T | null`), `map(f)`, `filter(f)`, `reduce(f, init)`, `forEach(f)`, `slice(lo, hi)`, `some(f)`, `every(f)`, `concat(other)`, `clone()`
* **Strings `string`:** `byteLength`, `bytes()`, `chars()`, `slice(lo, hi)`, `startsWith(p)`, `endsWith(p)`, `includes(p)`, `indexOf(p)`, `hash()` (`u64`), `equals(other)` (`bool`)
* **Numbers (`i8..u64`, `f32`, `f64`):** `toString()` (floats print the shortest decimal that parses back to the same bits via Rust `{:?}` with trailing `.0` stripped, switching to scientific notation when $0 < |x| < 10^{-4}$ or $|x| \ge 10^{16}$; see "Number text" in grammar.md 1.2), `wrapping<T>()`, `saturating<T>()`, `hash()` (`u64`), `equals(other)` (`bool`)
* **Booleans `bool`:** `toString()`, `hash()` (`u64`), `equals(other)` (`bool`)
* **Unions:** `downcast<Variant>()`
* **Prelude:** `Result<T, E>`, `Ok(v)`, `Err(e)`, `range(a, b)`

---

## `std/math`

Hardware-mapped float/integer intrinsics, numeric constants, bit rotations, integer helpers, and deterministic software transcendental functions.

### Constants

| Name | Type | Description |
|---|---|---|
| `PI`, `TAU`, `E`, `LN2`, `LN10`, `LOG2E`, `LOG10E`, `SQRT2`, `FRAC_1_SQRT2`, `FRAC_PI_2`, `FRAC_PI_4` | `f64` | Mathematical constants |
| `INF`, `NEG_INF`, `NAN`, `EPSILON`, `F64_MAX`, `F64_MIN`, `F64_MIN_POSITIVE` | `f64` | IEEE-754 binary64 special values and limits |
| `F32_INF`, `F32_NEG_INF`, `F32_NAN`, `F32_EPSILON`, `F32_MAX`, `F32_MIN`, `F32_MIN_POSITIVE` | `f32` | IEEE-754 binary32 special values and limits |
| `I8_MIN`, `I8_MAX`, `U8_MIN`, `U8_MAX` | `i8` / `u8` | 8-bit integer bounds |
| `I16_MIN`, `I16_MAX`, `U16_MIN`, `U16_MAX` | `i16` / `u16` | 16-bit integer bounds |
| `I32_MIN`, `I32_MAX`, `U32_MIN`, `U32_MAX` | `i32` / `u32` | 32-bit integer bounds |
| `I64_MIN`, `I64_MAX`, `U64_MIN`, `U64_MAX` | `i64` / `u64` | 64-bit integer bounds |

### Float intrinsics & helpers (`f64` and `f32`)

* `abs(x: f64): f64`, `absF32(x: f32): f32` — absolute value (Wasm `abs`).
* `sqrt(x: f64): f64`, `sqrtF32(x: f32): f32` — IEEE-exact square root (Wasm `sqrt`).
* `floor(x: f64): f64`, `floorF32(x: f32): f32` — round toward $-\infty$ (Wasm `floor`).
* `ceil(x: f64): f64`, `ceilF32(x: f32): f32` — round toward $+\infty$ (Wasm `ceil`).
* `trunc(x: f64): f64`, `truncF32(x: f32): f32` — round toward zero (Wasm `trunc`).
* `round(x: f64): f64`, `roundF32(x: f32): f32` — round to nearest, ties to even (Wasm `nearest`; NOT JavaScript's `Math.round` — use `roundHalfUp` for JS semantics).
* `roundHalfUp(x: f64): f64` — round to nearest integer with ties rounded toward $+\infty$ (matching JavaScript `Math.round`, including `-0.5` $\to$ `-0.0`).
* `clampToByte(x: f64): u8` — WebIDL `[Clamp]` octet conversion (`NaN` $\to$ `0u8`, clamps to `[0, 255]`, rounds ties to even).
* `toUint32Wrapping(x: f64): u32` — ECMAScript `ToUint32` (`NaN`, `0`, `±Infinity` $\to$ `0u32`; truncates toward zero and reduces modulo $2^{32}$).
* `min(a: f64, b: f64): f64`, `minF32(a: f32, b: f32): f32` — IEEE minimum, NaN-propagating (Wasm `min`).
* `max(a: f64, b: f64): f64`, `maxF32(a: f32, b: f32): f32` — IEEE maximum, NaN-propagating (Wasm `max`).
* `copysign(x: f64, y: f64): f64`, `copysignF32(x: f32, y: f32): f32` — magnitude of `x` with sign of `y`.
* `bitsOf(x: f64): u64`, `bitsOfF32(x: f32): u32` — bitcast float to integer (NaN canonicalised to `0x7ff8000000000000` / `0x7fc00000`).
* `fromBits(bits: u64): f64`, `fromBitsF32(bits: u32): f32` — bitcast integer to float.
* `isNaN(x: f64): bool`, `isFinite(x: f64): bool`, `isInfinite(x: f64): bool` (and `*F32` variants).
* `clamp(x: f64, lo: f64, hi: f64): f64`, `clampF32(x: f32, lo: f32, hi: f32): f32`.
* `sign(x: f64): f64`, `scalbn(x: f64, n: i32): f64` — sign and exact $x \cdot 2^n$ scaling.

```oxs
import { sqrt, floor, round, clamp, bitsOf, fromBits, PI } from "std/math";

export function circleStep(r: f64): f64 {
  const clamped = clamp(r, 0.0, 100.0);
  const area = PI * clamped * clamped;
  const rt = fromBits(bitsOf(sqrt(area)));
  return round(floor(rt) + 0.5);
}
```

### Integer bit operations & arithmetic helpers

* Bit counts (Wasm `clz`, `ctz`, `popcnt`):
  * `clz8(x: u8): u8`, `ctz8(x: u8): u8`, `popcnt8(x: u8): u8`
  * `clz16(x: u16): u16`, `ctz16(x: u16): u16`, `popcnt16(x: u16): u16`
  * `clz32(x: u32): u32`, `ctz32(x: u32): u32`, `popcnt32(x: u32): u32`
  * `clz64(x: u64): u64`, `ctz64(x: u64): u64`, `popcnt64(x: u64): u64`
  * `clzI32(x: i32): i32`, `ctzI32(x: i32): i32`, `popcntI32(x: i32): i32`
  * `clzI64(x: i64): i64`, `ctzI64(x: i64): i64`, `popcntI64(x: i64): i64`
* Rotations: `rotl8`, `rotr8`, `rotl16`, `rotr16`, `rotl32`, `rotr32`, `rotl64`, `rotr64`.
* Integer min / max / abs / clamp:
  * `minI32`, `maxI32`, `absI32`, `clampI32`
  * `minI64`, `maxI64`, `absI64`, `clampI64`
  * `minU32`, `maxU32`, `clampU32`
  * `minU64`, `maxU64`, `clampU64`
* Wrapping & saturating helpers:
  * `wrappingAddI32`, `wrappingSubI32`, `wrappingMulI32`, `wrappingAbsI32`
  * `saturatingAddI32`, `saturatingSubI32`, `saturatingMulI32`, `saturatingAbsI32`
  * `wrappingAddI64`, `wrappingSubI64`, `wrappingMulI64`, `wrappingAbsI64`
  * `saturatingAddI64`, `saturatingSubI64`, `saturatingMulI64`, `saturatingAbsI64`
  * `wrappingAddU32`, `wrappingSubU32`, `wrappingMulU32`, `saturatingAddU32`, `saturatingSubU32`, `saturatingMulU32`
  * `wrappingAddU64`, `wrappingSubU64`, `wrappingMulU64`, `saturatingAddU64`, `saturatingSubU64`, `saturatingMulU64`

```oxs
import { clz32, popcnt32, rotl32, clampI32, saturatingAddI32, I32_MAX } from "std/math";

export function bitSummary(x: u32, n: i32): i32 {
  const c = (clz32(x) + popcnt32(rotl32(x, 3u32))) as i32;
  return clampI32(saturatingAddI32(n, c), 0, I32_MAX);
}
```

### Deterministic transcendental functions (`f64`)

All 14 transcendental functions are implemented in pure OxiScript (IEEE-754 binary64, no FMA, no host libm, zero heap allocations including large-argument Payne-Hanek range reduction) by porting the algorithms and coefficients of Sun Microsystems FDLIBM / FreeBSD msun / musl libm (MIT / permissive Sun licence). Every target (`device`, `web`, `server`) is designed to produce bit-identical results (no FMA, no host libm; a test that compares targets directly comes with stage 8.2b) and can run unbounded call counts on a single instance without allocating memory.

* `sin(x: f64): f64`
* `cos(x: f64): f64`
* `tan(x: f64): f64`
* `asin(x: f64): f64`
* `acos(x: f64): f64`
* `atan(x: f64): f64`
* `atan2(y: f64, x: f64): f64`
* `exp(x: f64): f64`
* `log(x: f64): f64`
* `log2(x: f64): f64`
* `log10(x: f64): f64`
* `pow(x: f64, y: f64): f64`
* `cbrt(x: f64): f64`
* `hypot(x: f64, y: f64): f64`

Measured maximum ULP error against Rust `std::f64` on $10^6$ seeded inputs per function (see `oxiscript-lower/tests/std_math_ulp.rs`). The reference (the host libm) is itself not correctly rounded, so the test enforces 2 ULP for every function; the 1-ULP bounds below are the measured values, not a tested guarantee:

<!-- ULP_TABLE_START -->
| Function | Documented bound | Measured max ULP ($10^6$ inputs) | Worst input |
|---|---|---|---|
| `sin` | $\le 1$ ULP | 1 | `x = -4.611825235119253e2` |
| `cos` | $\le 1$ ULP | 1 | `x = -8.092203429416439e86` |
| `tan` | $\le 2$ ULP | 2 | `x = 4.63661124573382e4` |
| `asin` | $\le 1$ ULP | 1 | `x = -5.88260440115772e-1` |
| `acos` | $\le 1$ ULP | 1 | `x = -6.194281456556301e-1` |
| `atan` | $\le 1$ ULP | 1 | `x = 3.6854680519401413e0` |
| `atan2` | $\le 1$ ULP | 1 | `(-2.815916693408974e88, -1.8356021879841668e32)` |
| `exp` | $\le 1$ ULP | 1 | `x = -1.2627807402478473e1` |
| `log` | $\le 1$ ULP | 1 | `x = 7.557200456059845e-1` |
| `log2` | $\le 1$ ULP | 1 | `x = 1.490489118753667e0` |
| `log10` | $\le 2$ ULP | 2 | `x = 1.7286000711864429e0` |
| `pow` | $\le 1$ ULP | 1 | `(1.0852565938554795e0, 4.400500603782193e2)` |
| `cbrt` | $\le 1$ ULP | 1 | `x = -1.517374502826836e40` |
| `hypot` | $\le 1$ ULP | 1 | `(4.3617230549416186e282, 5.902113250311187e284)` |
<!-- ULP_TABLE_END -->

```oxs
import { sin, cos, atan2, exp, log, pow, cbrt, hypot } from "std/math";

export function polarStep(x: f64, y: f64): f64 {
  const r = hypot(x, y);
  const a = atan2(y, x);
  return sin(a) * cos(a) + exp(log(r + 1.0)) + pow(cbrt(r), 3.0);
}
```

---

## `std/string`

UTF-8 string utilities, parsing (`Result`), and deterministic number formatting.

* `isEmpty(s: string): bool` — true if `s.byteLength === 0`.
* `charCount(s: string): i32` — count of Unicode scalar values in `s`.
* `byteAt(s: string, idx: i32): u8` — byte at index `idx` (traps `bounds` if out of range).
* `compare(a: string, b: string): i32` — UTF-8 / code-point lexicographic order (`-1`, `0`, or `1`).
* `fromUtf8(bytes: u8[]): Result<string, string>` — validates UTF-8 and builds a `string`.
* `fromCodePoint(cp: u32): Result<string, string>` — encodes a single Unicode scalar value.
* `trim(s: string): string`, `trimStart(s: string): string`, `trimEnd(s: string): string` — trims ASCII whitespace.
* `split(s: string, sep: string): string[]` — splits on `sep` (`""` splits into individual Unicode scalar values).
* `replace(s: string, from: string, to: string): string` — replaces first occurrence.
* `replaceAll(s: string, from: string, to: string): string` — replaces all non-overlapping occurrences.
* `repeat(s: string, count: i32): string` — repeats `s` `count` times (`""` if `count <= 0`).
* `padStart(s: string, targetLen: i32, pad: string = " "): string` — pads on the left to `targetLen` code points.
* `padEnd(s: string, targetLen: i32, pad: string = " "): string` — pads on the right to `targetLen` code points.
* `toUpperAscii(s: string): string`, `toLowerAscii(s: string): string` — ASCII case conversion (preserves non-ASCII UTF-8 bytes).
* `lastIndexOf(s: string, needle: string): i32` — byte index of last occurrence or `-1`.
* `indexOfFrom(s: string, needle: string, fromByte: i32): i32` — byte index of first occurrence at or after `fromByte`, or `-1` (`fromByte < 0` clamps to `0`; byte-safe across UTF-8 without trapping mid-codepoint; linear $O(n+m)$ time on long needles).
* `startsWithAt(s: string, byteIdx: i32, pat: string): bool` — true if `s` has bytes `pat` at byte offset `byteIdx` (returns `false` when `byteIdx` is out of range or mid-codepoint; never traps like `s.slice`).
* `parseInt(s: string, radix: i32 = 10): Result<i64, string>` — parses signed 64-bit integer in base `2..36`.
* `parseInt32(s: string, radix: i32 = 10): Result<i32, string>` — parses signed 32-bit integer in base `2..36`.
* `parseFloat(s: string): Result<f64, string>` — correctly-rounded (IEEE-754 round-to-nearest-even) decimal floating-point parser (trims leading/trailing ASCII whitespace; accepts optional `+`/`-`, case-insensitive `NaN`, `Inf`, `Infinity`, and decimal mantissa with optional fractional part and `e`/`E` exponent; uses Clinger + Eisel-Lemire 128-bit fast paths with an exact big-integer fallback capped at 768 significant digits plus a sticky bit so results agree bit-for-bit with OxiScript literals and Rust `f64` parsing).
* `toRadix(n: i64, radix: i32): string`, `toRadixU64(n: u64, radix: i32): string`, `toRadixI32(n: i32, radix: i32): string` — formats integer in base `2..36` (traps `bounds` if `radix` is outside `2..36`).
* `toFixed(x: f64, digits: i32 = 0): string` — formats the exact binary64 value in fixed-point decimal with `0..20` fractional digits and exact round-to-nearest-even (no `"-0"` when all emitted digits are zero; handles all finite values up to `F64_MAX` without trapping; traps `bounds` if `digits` is outside `0..20`).

### Practical fuel costs (`std/string` `parseFloat`)

Measured against the default runtime budget (`Limits::fuel_per_call = 10_000_000` wasmi fuel):

| Input shape | Measured fuel cost | Practical limit at 10M default fuel |
|---|---|---|
| Fast / overflow paths (e.g. `0.000...1eN`, `999...9.5`) | ~53–64 fuel / digit | ~155,000–185,000 digits |
| Trailing-zero fast path (e.g. `1000...e-N`) | ~105 fuel / digit | ~95,000 digits |
| Exact BigUint fallback (`> 19` significant digits or halfway tie) | ~1.88M fixed (up to 768 significant digits) + ~53 fuel / extra digit (up to ~117 fuel / extra zero if sticky-bit scan walks a zero tail) | ~69,000–150,000 digits (a 20,000-digit input uses ~2.95M fuel) |

The figures above were measured at level 0; level 1 is about 20-25% cheaper (a 2,000-digit long-digit input measured 1,026 fuel/digit at level 0 and 792 at level 1; different input shape from the table).

All shapes comfortably exceed `Limits::max_host_payload` (65,536 bytes) under the default 10M fuel budget. For even longer guest-synthesized inputs, raise `Limits::fuel_per_call`.

```oxs
import {
  trim,
  split,
  toUpperAscii,
  padStart,
  parseInt,
  parseFloat,
  toRadix,
  toFixed,
} from "std/string";

export function formatRecord(line: string): Result<string, string> {
  const parts = split(trim(line), ":");
  if (parts.length < 3) {
    return Err("expected name:id:score");
  }
  const name = toUpperAscii(parts[0]);
  const id = parseInt(parts[1], 10)?;
  const score = parseFloat(parts[2])?;
  const hexId = padStart(toRadix(id, 16), 4, "0");
  return Ok(`${name}#${hexId}=${toFixed(score, 2)}`);
}
```

---

## `std/array`

Stable deterministic merge sort, searching, reversing, and joining.

* `isEmpty<T>(xs: T[]): bool` — true if `xs.length === 0`.
* `first<T>(xs: T[]): T | null`, `last<T>(xs: T[]): T | null` — first/last element or `null`.
* `sortBy<T>(xs: T[], cmp: (a: T, b: T) => i32): T[]` — stable bottom-up merge sort with 16-element insertion-sort runs and a fixed comparison sequence (non-mutating).
* `sortI32(xs: i32[]): i32[]`, `sortI64(xs: i64[]): i64[]`, `sortU32(xs: u32[]): u32[]`, `sortU64(xs: u64[]): u64[]` — ascending numeric sorts (closure-free; $O(n)$ LSD radix sort for $n \ge 128$, insertion sort for $n < 128$).
* `sortF64(xs: f64[]): f64[]` — deterministic total-order float sort (`-0.0 < +0.0`, `NaN` last).
* `sortString(xs: string[]): string[]` — lexicographic UTF-8 sort.
* `isSortedBy<T>(xs: T[], cmp: (a: T, b: T) => i32): bool` — verifies sortedness under `cmp`.
* `reverse<T>(xs: T[]): T[]`, `reverseInPlace<T>(xs: T[]): void` — copy-reversing and in-place reversing.
* `indexOf<T extends Eq<T>>(xs: T[], target: T): i32` — first matching index or `-1` (uses `Eq<T>`, so `f32`/`f64` follow SameValueZero and match `NaN`).
* `includes<T extends Eq<T>>(xs: T[], target: T): bool` — membership test (uses `Eq<T>`).
* `find<T>(xs: T[], pred: (x: T) => bool): T | null`, `findIndex<T>(xs: T[], pred: (x: T) => bool): i32`.
* `join(xs: string[], sep: string): string` — joins strings with separator `sep`.
* `fill<T>(value: T, count: i32): T[]` — creates an array of `count` copies of `value`.
* `flatMap<T, U>(xs: T[], f: (x: T) => U[]): U[]` — maps and flattens one level.
* `insertAt<T>(xs: T[], i: i32, v: T): Result<void, string>` — inserts `v` at index `i` (`0..=xs.length`) in place, returning `Err` if `i` is out of range.
* `removeAt<T>(xs: T[], i: i32): Result<T, string>` — removes and returns the element at index `i` (`0..xs.length`) in place, returning `Err` if `i` is out of range (uses `Result` rather than `T | null` so `(U | null)[]` elements equal to `null` remain distinguishable from out-of-bounds errors).
* `clone<T>(xs: T[]): T[]` — shallow copy of `xs` (same as `xs.clone()`).
* `equals<T extends Eq<T>>(a: T[], b: T[]): bool` — element-wise equality (`a.length === b.length` and `a[i].equals(b[i])` for every index; visibly $O(n)$, uses `Eq<T>` so `f32`/`f64` follow SameValueZero).

### Practical fuel costs (`std/array`)

Measured against the default runtime budget (`Limits::fuel_per_call = 10_000_000` wasmi fuel). The tables below are for optimisation level 1, the default since stage 8.Perf (level 0, `OXI_OPT=0`, costs 1.2-1.4x as much: sortI32 681, sortBy 2,414, sortF64 3,287 fuel / element in the same measurement).

| Operation | Measured fuel / element | Practical limit at 10M default fuel |
|---|---|---|
| `sortI32` / `sortU32` ($n \ge 2048$, full 32-bit) | ~525 fuel / elem ($O(n)$) | ~19,000 elements (~14,000 with caller build+verify) |
| `sortBy` ($n = 10{,}000$, closure comparator) | ~2,080 fuel / elem ($O(n \log n)$) | ~4,800 elements |
| `sortF64` ($n = 10{,}000$, total order) | ~2,720 fuel / elem ($O(n \log n)$) | ~3,700 elements |

Larger arrays require raising `Limits::fuel_per_call` (e.g. sorting 30,000 `i32` elements uses ~15.8M fuel for `sortI32` alone, ~17.8M including array construction, ~20.1M with `isSortedBy` (level 0: ~20.4M, ~22.9M, ~25.7M)).

```oxs
import { sortI32, reverse, indexOf, includes, find, join } from "std/array";

export function topScore(scores: i32[], labels: string[]): string {
  const desc = reverse(sortI32(scores));
  const best = find(desc, (x: i32): bool => x >= 50) ?? 0;
  const hasHundred = includes(desc, 100);
  const pos = indexOf(labels, "gold");
  return `${join(labels, ",")}|best=${best}|100=${hasHundred}|gold=${pos}`;
}
```

---

## `std/result`

Combinators and helpers for `Result<T, E>`.

* `isOk<T, E>(r: Result<T, E>): bool`, `isErr<T, E>(r: Result<T, E>): bool`
* `unwrapOr<T, E>(r: Result<T, E>, fallback: T): T`
* `unwrapOrElse<T, E>(r: Result<T, E>, f: (err: E) => T): T`
* `unwrapErrOr<T, E>(r: Result<T, E>, fallback: E): E`
* `okValue<T, E>(r: Result<T, E>): T | null`, `errValue<T, E>(r: Result<T, E>): E | null`
* `map<T, U, E>(r: Result<T, E>, f: (v: T) => U): Result<U, E>`
* `mapErr<T, E, F>(r: Result<T, E>, f: (e: E) => F): Result<T, F>`
* `mapOr<T, U, E>(r: Result<T, E>, fallback: U, f: (v: T) => U): U`
* `andThen<T, U, E>(r: Result<T, E>, f: (v: T) => Result<U, E>): Result<U, E>`
* `orElse<T, E, F>(r: Result<T, E>, f: (e: E) => Result<T, F>): Result<T, F>`
* `flatten<T, E>(r: Result<Result<T, E>, E>): Result<T, E>`
* `all<T, E>(rs: Result<T, E>[]): Result<T[], E>`

```oxs
import { map, andThen, unwrapOr, all } from "std/result";
import { parseInt32 } from "std/string";

export function sumParsed(items: string[]): Result<i32, string> {
  const parsed = items.map((s: string): Result<i32, string> => parseInt32(s));
  const vals = all(parsed)?;
  const doubled = andThen(Ok<i32, string>(vals.length), (n: i32): Result<i32, string> => Ok(n * 2));
  const total = unwrapOr(map(doubled, (n: i32): i32 => n + 1), 0);
  return Ok(total);
}
```

---

## `std/collections`

Deterministic open-addressing hash collections (`Map<K, V>` and `Set<T>`) with exact insertion-order iteration.

### Interfaces & helpers

* `interface Hash { hash(): u64; }`
* `interface Eq<T> { equals(other: T): bool; }`
* `interface HashEq<T> extends Hash, Eq<T> {}`
* `hashCombine(seed: u64, value: u64): u64` — mixes two 64-bit hashes for composite structs/classes.
* **Compiler-derived `Eq` / `Hash` / `HashEq`:** a `struct` or discriminated `union` that declares `implements Eq` or `implements HashEq` (and does not write `equals`/`hash` by hand) gets them generated field by field; float fields (`f32`/`f64`) are allowed for `Eq` (with IEEE `===` semantics) but rejected for derived `Hash` (`OXS-E0129`).
* All primitive numeric types (`i8..u64`, `f32`, `f64`), `bool`, and `string` natively provide `.hash(): u64` and `.equals(other): bool` satisfying `HashEq<Self>`:
  * Integers, `bool`, and `string`: `.equals(other)` matches `===`, and `.hash()` is consistent with `===`.
  * Floats (`f32`, `f64`): `.equals(other)` uses **SameValueZero** (matching JS `Map`/`Set`: `NaN.equals(NaN)` is `true` for all NaN bit patterns, and `(-0.0).equals(0.0)` is `true`). `.hash()` canonicalises `-0.0` to `+0.0` and all NaNs to the canonical quiet NaN bit pattern, so `a.equals(b)` always implies `a.hash() === b.hash()` (asserted by laws in `std/collections.oxs`).

### Practical fuel costs, HashDoS, and reference cycles (`std/collections`)

* **Practical fuel costs (default `Limits::fuel_per_call = 10_000_000`):**
  * `Map<i32, i32>`: ~1,300 fuel per `set`/`get` operation (~2,600 per `set`+`get` pair including rehashing); ~3,800 `set`+`get` pairs (~7,500 individual ops) fit within the default 10M fuel budget.
  * `Set<i32>`: ~1,060 fuel per `add`/`has` operation (~2,130 per `add`+`has` pair including rehashing); ~4,700 `add`+`has` pairs (~9,400 individual ops) fit within the default 10M fuel budget.
  * Re-measured at level 1 (3,000 distinct `i32` keys, `set`/`add` then `getOr`/`has`, growth included): `Map` 2,173 fuel per set+get pair (level 0: 3,295), `Set` 2,032 per add+has pair (level 0: 2,935). The per-operation figures above were taken at level 0 on smaller maps and are not directly comparable.
  * Larger maps/sets or heavy churn (e.g. 20k–50k operations) require raising `Limits::fuel_per_call`.
* **Unseeded hashes (not DoS-resistant):** built-in `.hash()` uses deterministic unseeded SplitMix64 (scalars) and unseeded FNV-1a 64-bit (strings) so iteration and hashing are identical across targets. `Map` and `Set` are **not** resistant to hash-flooding (HashDoS) attacks: adversarial untrusted keys with colliding hashes degrade linear probing to $O(n^2)$ and can exhaust call fuel. Do not insert unbounded untrusted keys without an application-level bound or keyed hash wrapper.
* **Re-entrant mutation in `hash()` / `equals()`:** user `hash()` and `equals()` methods must not mutate the same `Map` or `Set` while an operation (`has`, `get`, `getOr`, `set`, `add`, `remove`) is in progress. Both collections maintain an internal modification counter and check it immediately after calling user `hash()` or `equals()`; re-entrant mutation is detected and traps deterministically (`bounds`) rather than corrupting the probe table.
* **Reference cycles:** `Map` and `Set` hold strong references to their entries. Acyclic graphs using `Map`/`Set` are freed immediately by reference counting (`0` live objects at `deinit`). Reference cycles passing through a `Map` or `Set` (for example, a class instance storing a reference to itself or a peer inside a `Map`) are **not** freed by reference counting alone; they are reclaimed only by the cycle collector (or by calling `.clear()` / `.remove()` explicitly to break the cycle).

### `MapEntry<K, V>` and `Map<K extends HashEq<K>, V>`

* `struct MapEntry<K, V> { key: K; value: V; }`
* `new Map<K, V>()`
* `size(): i32`, `isEmpty(): bool`
* `has(key: K): bool`, `get(key: K): V | null`, `getOr(key: K, fallback: V): V`
* `set(key: K, value: V): void` — inserts at end if absent, or updates value in place preserving order.
* `remove(key: K): bool` — removes key if present (note: named `remove` because `delete` is a reserved keyword).
* `clear(): void`
* `keys(): K[]`, `values(): V[]`, `entries(): MapEntry<K, V>[]`, `forEach(f: (key: K, value: V) => void): void` — always in exact insertion order. When the callback mutates the map, `forEach` visits exactly the entries present when it started, in insertion order, skipping any removed before they are reached; entries added during the walk are not visited (so the walk always ends), value updates are seen, and `clear()` ends the walk. The storage is not compacted while a `forEach` runs.

### `Set<T extends HashEq<T>>`

* `new Set<T>()`
* `size(): i32`, `isEmpty(): bool`
* `has(item: T): bool`, `add(item: T): bool`, `remove(item: T): bool`, `clear(): void`
* `values(): T[]`, `forEach(f: (item: T) => void): void` — always in exact insertion order; under mutation `forEach` follows the same rule as `Map.forEach`.

```oxs
import { Map, Set, HashEq, hashCombine } from "std/collections";

struct Point implements HashEq<Point> {
  x: i32;
  y: i32;
  hash(): u64 {
    return hashCombine(this.x.hash(), this.y.hash());
  }
  equals(other: Point): bool {
    return this.x === other.x && this.y === other.y;
  }
}

export function countPoints(xs: Point[]): i32 {
  const counts = new Map<Point, i32>();
  const seen = new Set<string>();
  for (const p of xs) {
    const prev = counts.getOr(p, 0);
    counts.set(p, prev + 1);
    seen.add(`${p.x},${p.y}`);
  }
  return counts.size() + seen.size();
}
```

---

## `std/date`

Pure OxiScript UTC proleptic Gregorian calendar (`Date`, `DateTime`, and ISO 8601 `Duration`), with astronomical year numbering (year `0` = 1 BCE, negative years `-1`, `-2`, ...), fixed 86,400,000 ms/day (no leap seconds, no local timezones/DST), and value-type (`struct`) semantics.

### Constants

| Name | Type | Description |
|---|---|---|
| `MS_PER_SECOND` | `i64` | `1000` |
| `MS_PER_MINUTE` | `i64` | `60000` |
| `MS_PER_HOUR` | `i64` | `3600000` |
| `MS_PER_DAY` | `i64` | `86400000` |

### `Date` (value `struct implements HashEq<Date>`)

Fields are `private` so invalid calendar dates (such as `2024-02-30`) can never be constructed outside validated constructors. Valid years span `-999_999_999..=999_999_999`.

* Construction & civil conversions:
  * `date(year: i32, month: i32, day: i32): Result<Date, string>` (and `Date.fromYMD(...)`, `Date.epoch()` for `1970-01-01`).
  * `daysFromCivil(year: i32, month: i32, day: i32): Result<i64, string>` — Howard Hinnant's algorithm returning signed days since `1970-01-01` (`0`).
  * `civilFromDays(days: i64): Result<Date, string>` — inverse Howard Hinnant conversion.
  * `parseDate(s: string): Result<Date, string>` — strict ISO 8601 `YYYY-MM-DD` (years `0000..9999`) or `±YYYYYY-MM-DD` (expanded years with a sign and 6 to 9 digits, so every year `toISOString` writes parses back; `-000000` is rejected, a 4-digit year with a sign is rejected).
  * `formatDate(d: Date): string`, `d.toISOString(): string`, `d.toString(): string` — formats as `YYYY-MM-DD` or `±YYYYYY-MM-DD` (at least 6 year digits, up to 9 outside `±999999`).
* Accessors & calendar queries:
  * `d.year(): i32`, `d.month(): i32` (`1..12`), `d.day(): i32` (`1..31`).
  * `isLeapYear(year: i32): bool`, `d.isLeapYear(): bool` — proleptic Gregorian rule (`y % 4 === 0 && (y % 100 !== 0 || y % 400 === 0)`).
  * `daysInMonth(year: i32, month: i32): Result<i32, string>`, `d.daysInMonth(): i32`.
  * `daysInYear(year: i32): i32`, `d.daysInYear(): i32` (`365` or `366`).
  * `dayOfWeek(d: Date): i32`, `d.dayOfWeek(): i32` — ISO 8601 weekday (`1` = Monday .. `7` = Sunday).
  * `dayOfYear(d: Date): i32`, `d.dayOfYear(): i32` (`1..366`).
  * `d.toDays(): i64`, `d.toDateTime(): Result<DateTime, string>`, `d.atTime(hour: i32, minute: i32, second: i32, millisecond: i32 = 0): Result<DateTime, string>`.
* Arithmetic & comparisons:
  * `addDays(d: Date, days: i64): Result<Date, string>`, `d.addDays(days: i64): Result<Date, string>`.
  * `addMonths(d: Date, months: i64): Result<Date, string>`, `d.addMonths(months: i64): Result<Date, string>` — **end-of-month clamping rule:** computes the target `(year, month)` and clamps `day` to `min(day, daysInMonth(targetYear, targetMonth))` (e.g. `2024-01-31` + `1` month = `2024-02-29`; `2023-01-31` + `1` month = `2023-02-28`; `2024-01-31` + `2` months = `2024-03-31`).
  * `addYears(d: Date, years: i64): Result<Date, string>`, `d.addYears(years: i64): Result<Date, string>` — clamps `Feb 29` to `Feb 28` on non-leap target years.
  * `diffDays(a: Date, b: Date): i64`, `d.diffDays(other: Date): i64` (`a.toDays() - b.toDays()`).
  * `compareDates(a: Date, b: Date): i32`, `d.compare(other: Date): i32` (`-1`, `0`, `1`), `d.isBefore(other: Date): bool`, `d.isAfter(other: Date): bool`, `d.equals(other: Date): bool`, `d.hash(): u64`.

### `DateTime` (value `struct implements HashEq<DateTime>`)

Represents a UTC instant with millisecond precision backed by a single `i64` epoch millisecond value (`private ms: i64`). Every `i64` value in `[I64_MIN, I64_MAX]` is a valid `DateTime`.

* Construction & conversions:
  * `dateTime(year: i32, month: i32, day: i32, hour: i32 = 0, minute: i32 = 0, second: i32 = 0, millisecond: i32 = 0): Result<DateTime, string>`.
  * `fromEpochMs(ms: i64): DateTime` (and `DateTime.fromEpochMs(ms)`), `toEpochMs(dt: DateTime): i64`, `dt.toEpochMs(): i64`.
  * `parseDateTime(s: string): Result<DateTime, string>` — strict ISO 8601 `YYYY-MM-DDTHH:MM:SS(.fff...)Z` (or `±YYYYYY-...`), lowercase `t`/`z`, or timezone offsets `±HH:MM` / `±HHMM` (up to `±23:59`) converted to UTC. `24:00:00` and leap seconds (`:60`) are rejected; fraction digits beyond milliseconds are truncated. The offset is applied before the range check, so any UTC instant in `i64` milliseconds parses, also when its local wall time would be outside that range.
  * `formatDateTime(dt: DateTime): string`, `dt.toISOString(): string`, `dt.toString(): string` — always formats in UTC as `YYYY-MM-DDTHH:MM:SS.sssZ` (or `±YYYYYY-...` outside `0..9999`); `parseDateTime(dt.toISOString())` returns `dt` for every `i64` value.
* Accessors & arithmetic:
  * `dt.date(): Date`, `dt.year(): i32`, `dt.month(): i32`, `dt.day(): i32`, `dt.hour(): i32`, `dt.minute(): i32`, `dt.second(): i32`, `dt.millisecond(): i32`, `dt.dayOfWeek(): i32`, `dt.dayOfYear(): i32`.
  * `dt.addMilliseconds(ms: i64): Result<DateTime, string>`, `dt.addSeconds(s: i64): Result<DateTime, string>`, `dt.addMinutes(m: i64): Result<DateTime, string>`, `dt.addHours(h: i64): Result<DateTime, string>`, `dt.addDays(d: i64): Result<DateTime, string>`, `dt.addMonths(m: i64): Result<DateTime, string>`, `dt.addYears(y: i64): Result<DateTime, string>`.
  * `diffMs(a: DateTime, b: DateTime): Result<i64, string>`, `dt.diffMs(other: DateTime): Result<i64, string>` — returns `Err` instead of trapping if `a - b` overflows `i64`.
  * `compareDateTimes(a: DateTime, b: DateTime): i32`, `dt.compare(other: DateTime): i32`, `dt.isBefore(other: DateTime): bool`, `dt.isAfter(other: DateTime): bool`, `dt.equals(other: DateTime): bool`, `dt.hash(): u64`.

### `Duration` (value `struct implements HashEq<Duration>`)

Fields: `years`, `months`, `weeks`, `days`, `hours`, `minutes`, `seconds`, `milliseconds` (all `i64`).

* `zeroDuration(): Duration`, `duration(years: i64 = 0, months: i64 = 0, weeks: i64 = 0, days: i64 = 0, hours: i64 = 0, minutes: i64 = 0, seconds: i64 = 0, milliseconds: i64 = 0): Duration`.
* `parseDuration(s: string): Result<Duration, string>` — anchored ISO 8601 `[+|-]PnYnMnWnDTnHnMnS` parser; date components are integers, time components allow decimal `.`/`,` on the smallest present unit (converted to exact milliseconds), and `-` negates all components.
* `formatDuration(dur: Duration): string`, `dur.toISOString(): string`, `dur.toString(): string` (`"PT0S"` when zero). Seconds and milliseconds are folded into one decimal `S` value. Anything `parseDuration` returns formats back to an equal `Duration`, except when `seconds * 1000 + milliseconds` overflows `i64`. ISO 8601 cannot express some values a `Duration` can hold, and for those the output does not parse back: mixed signs (`P1Y-1D`), a field equal to `I64_MIN`, and the overflow case above (`PT9223372036854775807S1ms`). Milliseconds of 1000 or more come back normalised into seconds (`seconds: 1, milliseconds: 1500` formats as `PT2.5S` and parses as `2` and `500`), the same span but not `equals`.
* `dur.isZero(): bool`, `dur.equals(other: Duration): bool`, `dur.hash(): u64`.
* `addDuration(dt: DateTime, dur: Duration): Result<DateTime, string>`, `dt.addDuration(dur: Duration): Result<DateTime, string>` — adds combined `(years * 12 + months)` months first with end-of-month clamping, then `weeks * 7 + days` days, then `hours`, `minutes`, `seconds`, and `milliseconds`.

```oxs
import { parseDate, parseDateTime, parseDuration, addDuration, diffDays } from "std/date";

export function scheduleSummary(): Result<string, string> {
  const start = parseDateTime("2024-01-31T10:00:00+02:00")?;
  const dur = parseDuration("P1M2DT1H30M")?;
  const end = addDuration(start, dur)?;
  const d0 = parseDate("2024-01-31")?;
  const days = diffDays(end.date(), d0);
  return Ok(`${end.toISOString()}|days=${days}`);
}
```

---

## `std/csv`

Pure OxiScript RFC 4180 CSV parser and serializer with practical dialect options (`delimiter`, `quoteChar`, `newline`, `skipEmptyLines`, `trimFields`, `strictColumns`, `stripBom`, `comment`), header-mapped tables (`Map<string, string>`), UTF-8 byte validation (`parseBytes`, `parseTableBytes`), and $O(n)$ byte-buffer serialization (`unparse`, `unparseTable`).

### Enums & error reporting

* `enum SkipEmptyLines { None, Simple, Greedy }`:
  * `None`: keeps all rows (trailing line break at EOF still terminates the final record per RFC 4180).
  * `Simple`: skips blank rows (`[]` or `[""]`).
  * `Greedy`: skips rows where every cell contains only ASCII whitespace (`' '`, `'\t'`, `'\r'`, `'\n'`, `'\v'`, `'\f'`).
* `enum CsvNewline { Auto, CrLf, Lf, Cr }`:
  * On parse: `Auto` recognizes `\r\n`, `\n`, and `\r` (including mixed endings); `CrLf`, `Lf`, and `Cr` match only the named sequence. Any other CR or LF is field data: in `Lf` mode the CR of `\r\n` stays at the end of the field and the LF ends the record (`a\r\nb` is `[["a\r"], ["b"]]`).
  * Error `line` numbers count physical lines (CR, LF and CR LF each end one), except that in `Cr` mode a CR LF counts as two lines (the CR ends the record, the LF is data on the next line).
  * On unparse: `Auto` and `CrLf` emit `\r\n` (RFC 4180); `Lf` emits `\n`; `Cr` emits `\r`.
* `enum CsvErrorCode { InvalidOptions, InvalidUtf8, UnterminatedQuote, UnexpectedQuote, UnexpectedCharAfterQuote, DuplicateHeader, FieldCountMismatch }`.
* `struct CsvError` — fields `code: CsvErrorCode`, `message: string`, `line: i32` (1-based physical line, `0` for `InvalidOptions`), `column: i32` (1-based byte column within that line, `0` for `InvalidOptions`; with `stripBom` a stripped BOM is not counted in line 1's columns, in `parse` and `parseBytes` alike), `offset: i32` (0-based UTF-8 byte offset), and method `err.toString(): string`.

### Options & table types

* `struct ParseOptions` — fields `delimiter: string`, `quoteChar: string`, `skipEmptyLines: SkipEmptyLines`, `newline: CsvNewline`, `trimFields: bool`, `strictColumns: bool`, `stripBom: bool`, `comment: string`, and method `opts.toFormatOptions(): FormatOptions`.
* `parseOptions(delimiter: string = ",", quoteChar: string = "\"", skipEmptyLines: SkipEmptyLines = SkipEmptyLines.None, newline: CsvNewline = CsvNewline.Auto, trimFields: bool = false, strictColumns: bool = false, stripBom: bool = true, comment: string = ""): ParseOptions` — builds parse options with RFC 4180 defaults. `InvalidOptions` when `delimiter` is empty or contains CR/LF, when `delimiter` and `quoteChar` can form each other across a field boundary (one contains the other, or a suffix of one is a prefix of the other, e.g. `","` with `"x,"`), when `quoteChar` begins with its own suffix (`"''"`, `"aba"`: doubling cannot escape it unambiguously), or when `comment` is a prefix of `delimiter`/`quoteChar` or the other way round.
* `struct FormatOptions` — fields `delimiter: string`, `quoteChar: string`, `newline: CsvNewline`, `quoteAll: bool`, `skipEmptyLines: SkipEmptyLines`, `comment: string` (the comment prefix the reader will use; `""` for none). `parseOptions(...).toFormatOptions()` carries the delimiter, quote, newline (`Auto` becomes `CrLf`), empty-line mode and comment prefix, so its output parses back to the same rows.
* `formatOptions(delimiter: string = ",", quoteChar: string = "\"", newline: CsvNewline = CsvNewline.CrLf, quoteAll: bool = false, skipEmptyLines: SkipEmptyLines = SkipEmptyLines.None, comment: string = ""): FormatOptions` — builds serializer options with RFC 4180 defaults and the same option checks as `parseOptions`.
* `struct CsvTable` — fields `headers: string[]`, `rows: Map<string, string>[]` (column-name to value maps in header insertion order).

### Parsing & serialization

* `parse(input: string, options: ParseOptions = parseOptions()): Result<string[][], CsvError>` — parses CSV text into rows of strings.
* `parseBytes(bytes: u8[], options: ParseOptions = parseOptions()): Result<string[][], CsvError>` — validates UTF-8 bytes and parses CSV, returning `CsvErrorCode.InvalidUtf8` with exact `line`, `column`, and `offset` on malformed UTF-8.
* `parseTable(input: string, options: ParseOptions = parseOptions()): Result<CsvTable, CsvError>` — parses the first non-skipped row as column headers and maps each subsequent row into a `Map<string, string>`. Rejects duplicate headers (`DuplicateHeader`) and row width mismatches (`FieldCountMismatch`).
* `parseTableBytes(bytes: u8[], options: ParseOptions = parseOptions()): Result<CsvTable, CsvError>` — validates UTF-8 bytes and parses a `CsvTable`.
* `detectDelimiter(input: string, quoteChar: string = "\""): string` — inspects up to 10 rows (within the first 64 KiB, outside quotes) to choose among `,`, `\t`, `;`, and `|`, defaulting to `,`.
* `unparse(rows: string[][], options: FormatOptions = formatOptions()): Result<string, CsvError>` — serializes rows in $O(n)$ via a single `u8[]` buffer, quoting fields that contain `delimiter`, `quoteChar` (escaped by doubling), `\r`, `\n`, or when `quoteAll` is `true` (and quoting a trailing `[""]` row so single-column empty rows round-trip under RFC 4180; without a `quoteChar` such a row is `Err(InvalidOptions)`). It also quotes the first cell of a record whose text would start with `comment`, a first cell of the first record that starts with U+FEFF (the reader strips a BOM), and, for a multi-byte delimiter such as `::`, a cell whose end plus the delimiter would match the delimiter early (`a:`). When such a cell needs quotes and `quoteChar` is empty, the result is `Err(InvalidOptions)`, never silently different text. A zero-cell row `[]` and a one-empty-cell row `[""]` are the same CSV text (an empty line) and both read back as `[""]`.
* `unparseTable(table: CsvTable, options: FormatOptions = formatOptions(), includeHeader: bool = true): Result<string, CsvError>` — serializes a `CsvTable` using `table.headers` order.

Differences from the `std-preview/csv` (PapaParse) oracle: `std/csv` returns `Result<..., CsvError>` instead of collecting partial data alongside `errors[]`, splits `parse` (`string[][]`) from `parseTable` (`CsvTable`), rejects unescaped quotes inside unquoted fields (`UnexpectedQuote`) and trailing characters after a closing quote (`UnexpectedCharAfterQuote`), treats a trailing line break at EOF as terminating the final record per RFC 4180 (rather than adding a trailing `[""]`), handles mixed CRLF/LF/CR in `CsvNewline.Auto`, rejects duplicate headers and row width mismatches in `parseTable`, reports 1-based physical `line` and byte `column`, omits PapaParse's `escapeChar`/`escapeFormulae`/`quoteCols`/`fastMode`/`preview`, and quotes trailing `[""]` rows in `unparse` for lossless round-tripping.

```oxs
import {
  parse,
  parseTable,
  unparse,
  parseOptions,
  formatOptions,
  CsvNewline,
  SkipEmptyLines,
} from "std/csv";

export function summarizeCsv(): Result<string, string> {
  const raw = "name;score\r\nAlice;10\r\n\r\nBob;\"20;30\"\r\n";
  const opts = parseOptions(";", "\"", SkipEmptyLines.Simple);
  const rowsRes = parse(raw, opts);
  const tableRes = parseTable(raw, opts);
  switch (rowsRes.kind) {
    case "err":
      return Err(rowsRes.error.toString());
    case "ok":
      switch (tableRes.kind) {
        case "err":
          return Err(tableRes.error.toString());
        case "ok": {
          const t = tableRes.value;
          const bobScore = t.rows[1].get("score") ?? "";
          const outRes = unparse(
            [t.headers, ["Bob", bobScore]],
            formatOptions(",", "\"", CsvNewline.Lf),
          );
          switch (outRes.kind) {
            case "err":
              return Err(outRes.error.toString());
            case "ok":
              return Ok(`${rowsRes.value.length}|${t.rows.length}|${bobScore}|${outRes.value}`);
          }
        }
      }
  }
}
```

## `std/json`

Strict RFC 8259 JSON parser, validator, serializer, and value helpers in pure OxiScript (single-pass scanning with iterative container stacks so deep nesting never overflows the Wasm call stack).

### Types & options

* `JsonValue` — discriminated union preserving exact 64-bit integers separately from IEEE-754 `f64` floats:
  * `{ kind: "null" }`
  * `{ kind: "bool"; value: bool }`
  * `{ kind: "int"; value: i64 }` (exact integer tokens in `[-9223372036854775808, 9223372036854775807]`, except `-0` which parses as `{ kind: "float"; value: -0.0 }`; integer tokens outside `i64` range promote to `{ kind: "float" }` up to `f64::MAX`, or fail with `NumberOverflow`)
  * `{ kind: "float"; value: f64 }` (correctly rounded via Clinger fast path and `std/string.parseFloat` Eisel-Lemire + exact `BigUint` fallback)
  * `{ kind: "string"; value: string }`
  * `{ kind: "array"; items: JsonValue[] }`
  * `{ kind: "object"; entries: Map<string, JsonValue> }` (insertion-ordered `Map` from `std/collections`)
* `enum DuplicateKeys { LastWins, FirstWins, Error }` — object key collision policy (`LastWins` by default).
* `struct ParseOptions { maxDepth: i32; duplicateKeys: DuplicateKeys; maxObjectKeys: i32; maxTotalKeys: i32; }` and `defaultOptions(): ParseOptions` (`maxDepth: 128`, `duplicateKeys: DuplicateKeys.LastWins`, `maxObjectKeys: 4096`, `maxTotalKeys: 65536`). `maxObjectKeys` caps the number of keys in any single object (`0` = unlimited) and `maxTotalKeys` caps total keys across the whole document (`0` = unlimited); negative values fail with `InvalidOptions`.
* `enum JsonErrorCode` — `UnexpectedEof`, `UnexpectedToken`, `TrailingData`, `InvalidNumber`, `NumberOverflow`, `InvalidEscape`, `InvalidSurrogate`, `UnescapedControlChar`, `InvalidUtf8`, `DepthExceeded`, `DuplicateKey`, `KeyLimitExceeded`, `TooManyKeyCollisions`, `InvalidOptions`.
* `struct JsonError { code: JsonErrorCode; message: string; offset: i32; line: i32; col: i32; }` — 0-based UTF-8 byte `offset` and 1-based `line` and Unicode scalar `col`.

### Parsing, validation & serialization

* `parse(text: string, opts: ParseOptions = defaultOptions()): Result<JsonValue, JsonError>` — strict RFC 8259 parser (rejects comments, trailing commas, leading `+` or leading zeros, `NaN`/`Infinity`, overflow outside `f64`, unescaped control characters `0x00..=0x1f`, invalid escapes, lone UTF-16 surrogates, and trailing data; decodes valid surrogate pairs `\uD800..\uDBFF` + `\uDC00..\uDFFF`).
* `parseBytes(bytes: u8[], opts: ParseOptions = defaultOptions()): Result<JsonValue, JsonError>` — validates `opts`, then validates UTF-8 and returns `Err(JsonError)` with `InvalidUtf8` at the byte offset where the first invalid UTF-8 sequence begins (never trapping `T_BAD_UTF8`), then parses.
* `validate(text: string, opts: ParseOptions = defaultOptions()): JsonError | null` — zero-DOM validator with exact error parity against `parse`.
* `stringify(value: JsonValue, indent: i32 = 0): string` — compact (`indent <= 0`) or space-indented (`indent > 0`, capped at 32) serializer using a single output buffer (no quadratic concatenation); preserves float distinction (emitting `.0` when `f64.toString()` has no `.` or `e`) and maps non-finite `f64` (`NaN`, `±Infinity`) to `null`.
* `stringifyStrict(value: JsonValue, indent: i32 = 0): Result<string, JsonError>` — same as `stringify`, but returns `Err(NumberOverflow)` if any `float` is `NaN` or `±Infinity`.
* Key-count & collision guard: objects exceeding `maxObjectKeys` or documents exceeding `maxTotalKeys` fail cleanly with `KeyLimitExceeded` at the offending key's position; additionally, once an object exceeds 64 keys, a local probe-step guard aborts with `TooManyKeyCollisions` (`"too many key collisions"`) if cumulative collision probes exceed `64 * keys`, keeping adversarial FNV-1a hash-flooding (`JSON-5` in `docs/stages/8.Std2/bad-actor-std-json.md`) within linear fuel rather than $O(n^2)$ until `std/collections.Map` implements worst-case collision resistance.
* `escapeString(s: string): string` — returns JSON-escaped string contents without surrounding quotes (`\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`, `\u00xx` for `0x00..=0x1f`; `U+007F`, `U+2028`/`U+2029`, and non-ASCII UTF-8 pass through raw per RFC 8259).
* `quoteString(s: string): string` — returns `s` wrapped in double quotes as a valid JSON string literal.

### Constructors, accessors & structural helpers

* Constructors: `jNull()`, `jBool(v)`, `jInt(v)`, `jFloat(v)`, `jStr(v)`, `jArr(items)`, `jObj()`, `jObjFrom(entries)`.
* Typed accessors: `isNull(v)`, `asBool(v)`, `asInt(v)`, `asFloat(v)`, `asNumber(v)` (converts both `int` and `float` to `f64`), `asString(v)`, `asArray(v)`, `asObject(v)`, `getField(v, key)`, `getIndex(v, idx)`.
* Structural utilities (iterative): `equals(a, b): bool` (`int` and `float` are distinct variants; `float` uses `===` with `NaN` equal to `NaN`) and `clone(v): JsonValue`.

### Practical fuel costs (`std/json`)

Measured in `wasmi` (optimisation level 1) on synthetic datasets generated in-guest (`oxiscript-lower/tests/std_json.rs`):

| Workload | `parse` fuel / byte | `validate` fuel / byte | `stringify` fuel / byte |
|---|---|---|---|
| `twitter_like` (67 KB: nested objects, 64-bit ints, UTF-8 + escapes) | ~600 | ~279 | ~567 |
| `canada_like` (36 KB: nested coordinate arrays of `f64`) | ~585 | ~360 | ~674 |
| `citm_like` (60 KB: indented objects, repeated keys, arrays, ints) | ~539 | ~306 | ~793 |

```oxs
import { parse, stringify, getField, asInt, asString, jNull } from "std/json";

export function summarizeUser(raw: string): Result<string, string> {
  const res = parse(raw);
  switch (res.kind) {
    case "err":
      return Err(`${res.error.message} at ${res.error.line}:${res.error.col}`);
    case "ok": {
      const id = asInt(getField(res.value, "id") ?? jNull()) ?? 0;
      const name = asString(getField(res.value, "name") ?? jNull()) ?? "anon";
      return Ok(`${name}#${id}|${stringify(res.value)}`);
    }
  }
}
```

## `std/encoding`

Pure OxiScript RFC 4648 Base64 (standard and URL-safe, padded and unpadded), RFC 4648 Base16 (hex), and UTF-16 interoperability helpers for JavaScript ports. Byte buffers use `u8[]`, strings are validated UTF-8, and decoders return `Result<_, string>` on malformed input rather than ignoring invalid characters or truncating silently.

### Base64 (RFC 4648 §4 & §5)

* `base64Encode(bytes: u8[], padded: bool = true): string` — encodes bytes using the standard alphabet (`+`, `/`), emitting `=` padding when `padded` is `true` (default) or omitting it when `false`.
* `base64Decode(s: string, padded: bool = true): Result<u8[], string>` — strictly decodes standard Base64. When `padded` is `true`, requires `s.byteLength % 4 === 0`, allows `=` only as 1 or 2 trailing pad bytes in the final quartet, rejects non-alphabet bytes (including whitespace, `-`, `_`, and non-ASCII), and rejects non-zero unused trailing bits (canonical RFC 4648 §3.5). When `padded` is `false`, rejects any `=` byte and `s.byteLength % 4 === 1`, while still enforcing canonical zero trailing bits.
* `base64UrlEncode(bytes: u8[], padded: bool = true): string` — encodes bytes using the URL-safe alphabet (`-`, `_`), with optional `=` padding.
* `base64UrlDecode(s: string, padded: bool = true): Result<u8[], string>` — strictly decodes URL-safe Base64 (`-`, `_`), rejecting `+` and `/` and enforcing the same length, padding, and canonical-trailing-bit rules as `base64Decode`.

### Hex (RFC 4648 Base16)

* `hexEncode(bytes: u8[], upper: bool = false): string` — encodes each byte as two lowercase (`0-9a-f`, default) or uppercase (`0-9A-F`, `upper = true`) ASCII hex digits.
* `hexDecode(s: string): Result<u8[], string>` — strictly decodes even-length hex strings (case-insensitive `0-9a-fA-F`). Rejects odd lengths, whitespace, prefixes (`0x`), signs, and any non-hex character.

### UTF-16 interoperability (`u16[]` and offset mapping)

UTF-16 code units are represented as `u16[]` rather than `u32[]`: every UTF-16 code unit is strictly 16 bits (`0x0000..=0xFFFF`), so `u16[]` halves linear memory usage and makes out-of-range units unrepresentable in `fromUtf16` at the type level (leaving lone surrogates as the only failure mode), while `u16` still widens losslessly to `u32`/`i32` and indexes arrays directly.

* `utf16Length(s: string): i32` — number of UTF-16 code units (`1` per BMP scalar, `2` per supplementary scalar `>= U+10000`) in `s`, without allocating.
* `utf16Units(s: string): u16[]` — converts UTF-8 `s` into its sequence of UTF-16 code units (splitting scalars above `U+FFFF` into high/low surrogate pairs).
* `fromUtf16(units: u16[]): Result<string, string>` — strictly decodes `u16[]` into validated UTF-8 `string`, returning `Err` on any unpaired high surrogate (`0xD800..=0xDBFF`) or unpaired low surrogate (`0xDC00..=0xDFFF`).
* `fromUtf16Lossy(units: u16[]): string` — decodes `u16[]` into a UTF-8 `string`, replacing each unpaired high or low surrogate with `U+FFFD` (matching Rust `String::from_utf16_lossy` and WHATWG UTF-16 decoding).
* `utf8ToUtf16Offset(s: string, byteOffset: i32): Result<i32, string>` — converts a UTF-8 byte offset in `0..=s.byteLength` to a UTF-16 code-unit index; returns `Err` if out of range or inside a multi-byte UTF-8 sequence.
* `utf16ToUtf8Offset(s: string, utf16Offset: i32): Result<i32, string>` — converts a UTF-16 code-unit index in `0..=utf16Length(s)` to a UTF-8 byte offset; returns `Err` if out of range or if `utf16Offset` splits a surrogate pair.

```oxs
import {
  base64UrlEncode,
  base64UrlDecode,
  hexEncode,
  utf16Length,
  utf16Units,
  fromUtf16,
  utf8ToUtf16Offset,
} from "std/encoding";

export function encodeAndInspect(s: string): Result<string, string> {
  const units = utf16Units(s);
  const back = fromUtf16(units)?;
  const u16Len = utf16Length(back);
  const b64 = base64UrlEncode([0xdeu8, 0xadu8, 0xbeu8, 0xefu8], false);
  const raw = base64UrlDecode(b64, false)?;
  const hx = hexEncode(raw, true);
  const off = utf8ToUtf16Offset(back, back.byteLength)?;
  return Ok(`${b64}:${hx}:u16=${u16Len}:off=${off}`);
}
```

## `std/random`

Pure OxiScript deterministic seeded PRNG (`xoshiro256**` with 256-bit state, period $2^{256} - 1$, seeded and forked via `SplitMix64`), producing identical sequences on every target (`micro`, `device`, `web`, `server`).

**No hidden entropy:** `std/random` has no unseeded constructor and reads no ambient OS/clock entropy. Every generator must be seeded explicitly by the program; host-provided entropy will arrive later through a capability in stage `8.IO`.

**Why `Rng` is a `class` (reference type):** in OxiScript, `mutating` methods on a value `struct` cannot be called on `const` bindings, function parameters, or from closures, and passing a `struct` copies it by value so the caller's stream would silently fail to advance. Making `Rng` a `class` gives shared stream identity across calls and closures, while `r.fork()`, `r.split()`, and `r.clone()` make stream branching or snapshotting explicit.

### `RngState` (value `struct implements HashEq<RngState>`)

Fields: `s0`, `s1`, `s2`, `s3` (all `u64`). Value snapshot returned by `r.state()`, supporting `equals(other: RngState): bool` and `hash(): u64` for `Map`/`Set` keys.

### `Rng` (reference `class`)

* Construction & state management:
  * `new Rng(seed: u64)`, `seedRng(seed: u64): Rng`, `Rng.fromSeed(seed: u64): Rng` — expands any 64-bit `seed` via 4 SplitMix64 steps into a guaranteed non-zero 256-bit `xoshiro256**` state.
  * `fromState(s0: u64, s1: u64, s2: u64, s3: u64): Result<Rng, string>`, `Rng.fromState(...)` — restores an explicit 256-bit state (rejects the all-zero state `(0, 0, 0, 0)` with `Err`).
  * `r.state(): RngState` — returns a value snapshot of the current 256-bit state.
  * `r.clone(): Rng` — creates an exact copy of `r` producing the same future sequence.
  * `r.fork(): Rng`, `r.split(): Rng` — advances `r` by 4 draws and mixes them via SplitMix64 into a distinct, independent child `Rng` stream.
* Uniform raw draws & booleans:
  * `r.nextU64(): u64` — 64-bit `xoshiro256**` output.
  * `r.nextU32(): u32` — upper 32 bits of `r.nextU64()`.
  * `r.nextBool(): bool` — unbiased boolean from the top bit of `r.nextU64()`.
  * `r.chance(probability: f64): Result<bool, string>` — Bernoulli trial returning `true` with `probability` in `[0.0, 1.0]` (`Err` for `NaN` or outside `[0.0, 1.0]`).
  * `r.nextBytes(len: i32): Result<u8[], string>` — fills `len` deterministic bytes (`Err` if `len < 0`; 8 bytes per `r.nextU64()` draw in little-endian order).
* Unbiased floats (`[0.0, 1.0)`):
  * `r.nextF64(): f64` — 53-bit dyadic scaling `(r.nextU64() >> 11) * 2^-53` (exact IEEE-754 power-of-two scale, zero rounding bias, strictly `< 1.0`).
  * `r.nextF32(): f32` — 24-bit dyadic scaling `(r.nextU64() >> 40) * 2^-24`.
  * `r.rangeF64(lo: f64, hi: f64): Result<f64, string>` — uniform float in `[lo, hi)` (`Err` if non-finite or `lo >= hi`; handles wide opposite-sign intervals without overflow and clamps rounding at `hi` down by 1 ULP).
* Unbiased bounded integers (Lemire's nearly divisionless method, no modulo bias):
  * `r.belowU32(bound: u32): Result<u32, string>`, `r.belowU64(bound: u64): Result<u64, string>`, `r.belowI32(bound: i32): Result<i32, string>`, `r.belowI64(bound: i64): Result<i64, string>` — uniform in `[0, bound)` (`Err` if `bound <= 0`). `u64`/`i64` intervals use exact 128-bit multiplication in pure OxiScript.
  * `r.rangeI32(lo: i32, hi: i32): Result<i32, string>`, `r.rangeI64(lo: i64, hi: i64): Result<i64, string>`, `r.rangeU32(lo: u32, hi: u32): Result<u32, string>`, `r.rangeU64(lo: u64, hi: u64): Result<u64, string>` — uniform in half-open `[lo, hi)` (`Err` if `lo >= hi`; works across the full `[I32_MIN, I32_MAX)` and `[I64_MIN, I64_MAX)` spans without signed overflow traps).
* Arrays (Fisher-Yates & selection):
  * `r.shuffle<T>(xs: T[]): void` — in-place Durstenfeld Fisher-Yates shuffle using unbiased `u32` bounds.
  * `r.shuffled<T>(xs: T[]): T[]` — non-mutating copy + Fisher-Yates shuffle.
  * `r.pick<T>(xs: T[]): T | null` — uniformly picks one element, or `null` if `xs` is empty.
  * `r.sample<T>(xs: T[], count: i32): Result<T[], string>` — uniformly samples `count` elements without replacement (`Err` if `count < 0` or `count > xs.length`).

```oxs
import { Rng } from "std/random";

export function rollAndPick(): Result<string, string> {
  const rng = new Rng(42u64);
  const die = rng.rangeI32(1, 7)?;
  const branch = rng.fork();
  const deck = ["a", "b", "c", "d"];
  branch.shuffle(deck);
  const card = branch.pick(deck) ?? "";
  return Ok(`${die}:${card}:${rng.nextF64() >= 0.0}`);
}
```

## `std/regex`

Pure OxiScript linear-time regular expression engine modeled on the Rust `regex` crate family (`regex-syntax` / `regex-automata`). Compiles patterns to a Thompson NFA and executes with a Pike VM (`O(m * n)` worst-case time, zero backtracking, ReDoS-free) matching on UTF-8 Unicode scalar values while reporting spans in UTF-8 byte offsets.

### Supported syntax (v0)

* **Literals & escapes:** ordinary UTF-8 characters, `\n`, `\r`, `\t`, `\f`, `\v`, `\a`, escaped metacharacters (`\\`, `\.`, `\+`, `\*`, `\?`, `\(`, `\)`, `\[`, `\]`, `\{`, `\}`, `\|`, `\^`, `\$`), `\xNN`, `\uNNNN`, `\UNNNNNNNN`, `\u{...}`.
* **Wildcard & character classes:** `.` (any scalar value except `\n`, or any scalar value with `(?s)`), `[abc]`, `[^abc]`, `[a-z0-9]`, `[]a]`, `[-a]`, `[a-]`, and ASCII Perl classes `\d`, `\D`, `\w`, `\W`, `\s`, `\S` (outside and inside `[...]`).
* **Anchors & boundaries:** `^`, `$` (whole text by default, or line boundaries with `(?m)`), `\A`, `\z`, and ASCII word boundaries `\b`, `\B`.
* **Grouping & alternation:** `a|b`, `(exp)` numbered capture, `(?:exp)` non-capturing, `(?P<name>exp)` and `(?<name>exp)` named capture.
* **Quantifiers (greedy & lazy):** `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}` and lazy `*?`, `+?`, `??`, `{n}?`, `{n,}?`, `{n,m}?`.
* **Flags:** `RegexOptions` (`i`, `m`, `s`, `U`) and inline flag directives `(?imsU-imsU)` and `(?imsU-imsU:exp)`. A directive without a body lasts to the end of the enclosing group, across `|` (`(?i)a|b` matches `B`). A repeated flag or a dangling `-` is an error. `i` folds ASCII letters only, like `\w` and `\b`: `(?i)ą` does not match `Ą` (full Unicode case folding is planned with the Unicode tables).
* **Compatibility with the `regex` crate:** matches, captures, `findAll`, `replaceAll` and `split` agree with the crate on this syntax subset (seeded differential fuzz, `(?-u)` on the crate side because classes are ASCII). One deliberate difference: a group under `{0}` keeps its number (`(a){0}` has `re.capturesLen() === 2`; the crate drops it when no group follows).
* **Explicit compile-time rejections (`Result<Regex, RegexError>`):** nested character classes and class set operations (`[a[bc]]`, `[a-z&&[^aeiou]]`, `[a--b]`, `[a~~b]`, `[[:alpha:]]`), backreferences (`\1`, `\2`, ...), look-around (`(?=...)`, `(?!...)`, `(?<=...)`, `(?<!...)`), and Unicode property classes (`\p{...}`, `\P{...}`) are rejected at compile time with a clear `RegexError`. Full Unicode `\d`/`\w`/`\s`/`\b` and `\p{...}` property tables, as well as a Lazy DFA / OnePass fast path (`docs/research/regex-design.md`), are planned as next steps so v0 carries zero Unicode table bloat on embedded targets.

### Safety limits

| Constant | Type | Value | Description |
|---|---|---|---|
| `MAX_PATTERN_BYTES` | `i32` | `16384` | Maximum input pattern length in UTF-8 bytes |
| `MAX_NFA_STATES` | `i32` | `4096` | Maximum compiled NFA states per pattern. The size is computed from the parsed pattern before any state is built, so `((a{100}){100}){100}` is refused for about 40K fuel |
| `MAX_CAPTURE_GROUPS` | `i32` | `64` | Maximum explicit capture groups per pattern |
| `MAX_NESTING_DEPTH` | `i32` | `64` | Maximum group nesting depth |
| `MAX_REPEAT_COUNT` | `i32` | `1000` | Maximum `{n}` / `{n,m}` repetition bound |
| `MAX_CLASS_RANGES` | `i32` | `512` | Maximum ranges per `[...]` character class |

### Cost

Measured with the linked runtime (fuel = Wasm instructions; the default budget is 10M per call). The Pike VM is linear in the text and in the program size, never exponential.

* Compiling costs about 65K fuel for the smallest pattern plus, per pattern byte (fuel as the compiler's test harness counts it, 8.Perf.2f): about 470 for plain literal text (a run of literal bytes is one parse node, one program state per byte), about 900 for classes with repeats such as `[a-z]+\d{2}x`, about 1.1K for groups and alternation (`(?:foo|bar)baz`), about 1.7K for quantified literals (`a+b?c*`); a character class costs about 6K fixed plus 1K per range (three heap objects). Examples: the 46-byte pattern `[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}` costs about 86K, a 13-word alternation of 68 bytes about 126K. `MAX_NFA_STATES` (4096) caps the program: a pattern at that cap costs about 2M (literal text) to 7M (quantified literals), so it fits the default 10M budget; a pattern with several hundred character classes (about 6K each) can exceed it (raise `@limits(fuel: ...)`; estimate, not measured). `MAX_PATTERN_BYTES` stays 16384. Compile once and keep the `Regex`: the first search of a `Regex` builds its work buffers (about 600 fuel per NFA state) and every later search reuses them.
* A search that never finds a start costs about 60 fuel per byte when the pattern starts with a literal byte (it skips to that byte), about 2K fuel per byte otherwise (`(?i)needle`, `\d{4}-\d{2}`), and 2K to 6K fuel per byte per few active threads for patterns like `(?P<k>[a-z]+)=(?P<v>\d+)` or `(a+)+$`. A fixed ~5K fuel per call comes on top.
* So the default budget scans from about 1 KB (heavy patterns) to 150 KB (literal start) of text; raise `@limits(fuel: ...)` for bigger inputs.

### Types, functions & methods

* **`RegexError`** (`struct { message: string; offset: i32; }`): `err.toString(): string`.
* **`RegexOptions`** (`struct { caseInsensitive: bool; multiLine: bool; dotMatchesNewLine: bool; ungreedy: bool; }`):
  * `RegexOptions.defaults(): RegexOptions`
  * `regexOptions(caseInsensitive: bool = false, multiLine: bool = false, dotMatchesNewLine: bool = false, ungreedy: bool = false): RegexOptions`
* **`Match`** (`struct implements HashEq<Match> { start: i32; end: i32; }`):
  * `m.len(): i32`, `m.isEmpty(): bool`, `m.slice(text: string): string`, `m.equals(other: Match): bool`, `m.hash(): u64`.
* **`Captures`** (`class`):
  * `caps.len(): i32`, `caps.span(group: i32): Match | null`, `caps.get(group: i32): string | null`, `caps.namedSpan(name: string): Match | null`, `caps.named(name: string): string | null`, `caps.expand(replacement: string): string`.
* **`Regex`** (`struct`; uses `compile` rather than `new` because `new` is a reserved keyword in OxiScript):
  * Construction: `Regex.compile(pattern: string): Result<Regex, RegexError>`, `Regex.compileWith(pattern: string, options: RegexOptions): Result<Regex, RegexError>`, and top-level `compile(pattern: string): Result<Regex, RegexError>`, `compileWith(pattern: string, options: RegexOptions): Result<Regex, RegexError>`.
  * Metadata: `re.pattern(): string`, `re.capturesLen(): i32`, `re.captureNames(): (string | null)[]`.
  * Matching & spans: `re.isMatch(text: string): bool`, `re.isMatchAt(text: string, byteOffset: i32): bool`, `re.find(text: string): Match | null`, `re.findAt(text: string, byteOffset: i32): Match | null`, `re.findIter(text: string): RegexMatches`, `re.findAll(text: string): Match[]` (`isMatchAt`/`findAt`/`capturesAt` safely return `false`/`null` if `byteOffset` is out of bounds or not on a UTF-8 code-point boundary).
  * Captures: `re.captures(text: string): Captures | null`, `re.capturesAt(text: string, byteOffset: i32): Captures | null`, `re.capturesIter(text: string): RegexCaptures`.
  * Replacement (`$0`/`$1`/`$name`/`${name}`/`$$` templates or callbacks): `re.replace(text: string, replacement: string): string`, `re.replaceAll(text: string, replacement: string): string`, `re.replaceWith(text: string, replacer: (caps: Captures) => string): string`, `re.replaceAllWith(text: string, replacer: (caps: Captures) => string): string`.
  * Splitting: `re.split(text: string): string[]`, `re.splitN(text: string, limit: i32): string[]`.
* **Iterators & escaping:**
  * `RegexMatches`: `it.next(): Match | null`, `it.collect(): Match[]`.
  * `RegexCaptures`: `it.next(): Captures | null`, `it.collect(): Captures[]`.
  * `escape(text: string): string` — escapes all regex metacharacters in `text`.

```oxs
import { compile, RegexError, Captures } from "std/regex";

export function reformatDates(text: string): Result<string, RegexError> {
  const re = compile("(?P<y>\\d{4})-(?P<m>\\d{2})-(?P<d>\\d{2})")?;
  const swapped = re.replaceAll(text, "$d/$m/$y");
  const tagged = re.replaceAllWith(swapped, (c: Captures): string => `[${c.get(0) ?? ""}]`);
  return Ok(tagged);
}
```

## `std/js`

ECMAScript interoperability helpers for porting JavaScript libraries (kept separate from `std/string` and `std/math` so ordinary OxiScript programs do not pull in JS coercion rules). UTF-16 code-unit conversions belong in `std/encoding` and are not duplicated here.

* **ECMAScript whitespace (ECMA-262 12.2, 12.3, 22.1.3.31):**
  * `isJsSpace(cp: u32): bool` — `true` for the 25 ECMAScript `WhiteSpace` and `LineTerminator` code points (`U+0009..U+000D`, `U+0020`, `U+00A0`, `U+1680`, `U+2000..U+200A`, `U+2028`, `U+2029`, `U+202F`, `U+205F`, `U+3000`, `U+FEFF`). `U+180E` is not included.
  * `trimJs(s: string): string`, `trimJsStart(s: string): string`, `trimJsEnd(s: string): string` — trims leading/trailing ECMAScript whitespace.
* **Number formatting & coercion:**
  * `toJsString(x: f64): string` — formats `x` identically to JavaScript `Number.prototype.toString()` (ECMA-262 6.1.6.1.20 base 10): `-0.0` prints `"0"`, positional notation covers `[1e-6, 1e21)`, and scientific notation outside `[1e-6, 1e21)` uses explicit `e+` for positive exponents (`1e21` -> `"1e+21"`, `1e-6` -> `"0.000001"`, `1e-7` -> `"1e-7"`). The digits are the shortest that convert back to `x`; among equally short candidates the closest wins, and an exact tie goes to the even digit only when both candidates convert back to `x` (so `2^-24` prints `5.960464477539063e-8`).
  * `jsNumber(s: string): f64` — ECMAScript `ToNumber` (ECMA-262 7.1.4.1): trims ECMAScript whitespace, maps empty/whitespace-only to `+0.0`, parses unsigned `0x`/`0o`/`0b` integers with exact IEEE-754 rounding, case-sensitive `Infinity`/`+Infinity`/`-Infinity`, and strict decimal literals (`-0` -> `-0.0`); returns `NAN` on invalid input.
* **Prefix parsing:**
  * `parseIntPrefix(s: string, radix: i32 = 0): i64 | null` — ECMAScript `parseInt` prefix rules (ECMA-262 19.2.5): skips leading JS whitespace, reads optional `+`/`-`, auto-detects `0x`/`0X` as radix 16 when `radix === 0` (else 10), strips optional `0x`/`0X` when `radix === 16`, parses the longest valid digit prefix, and returns `null` when no digits match, `radix` is outside `2..36`, or the value overflows `i64`.
  * `parseFloatPrefix(s: string): f64 | null` — ECMAScript `parseFloat` prefix rules (ECMA-262 19.2.4): skips leading JS whitespace and parses the longest valid `StrDecimalLiteral` or `Infinity` prefix (`"0x10"` -> `0.0`, `"12e+abc"` -> `12.0`); returns `null` when no valid prefix matches (use `parseFloatPrefix(s) ?? NAN` for JS `NaN`).
* **Rounding & remainder:**
  * `jsRound(x: f64): f64` — ECMAScript `Math.round` (ECMA-262 21.3.2.28): rounds halfway values towards $+\infty$ and preserves `-0.0` for `-0.5 <= x < 0` and `-0.0`.
  * `jsMod(x: f64, y: f64): f64` — ECMAScript `x % y` (`Number::remainder`, ECMA-262 6.1.6.1.6): IEEE-754 floating-point remainder preserving `-0.0` (`jsMod(-4.0, 2.0)` is `-0.0`).

```oxs
import {
  trimJs,
  toJsString,
  jsNumber,
  parseIntPrefix,
  parseFloatPrefix,
  jsRound,
  jsMod,
} from "std/js";

export function jsInteropExample(): string {
  const cleaned = trimJs("\t1e21\u{feff}");
  const n = jsNumber(cleaned);
  const hex = parseIntPrefix("  -0x1fpx") ?? 0;
  const flt = parseFloatPrefix("12.5e+bad") ?? 0.0;
  const rnd = jsRound(-0.5);
  const rem = jsMod(-4.0, 2.0);
  return `${toJsString(n)}|${hex}|${toJsString(flt)}|${rnd}|${rem}`;
}
```

## `std/supervise`

What a program does when an isolate it started with `start_supervised_async` (`host:iso`) stops (D-63, D-64). Pure policy: no host interface and no clock, the caller passes the time in milliseconds, so the same rules run on every target. An isolate started with the plain `start_async` that stops stops the whole program instead (`OXS-E0889`).

A supervised start that fails answers `Err(IsolateFailed)` (G2), a value of the host interface, not of this module: `import { Iso, IsolateFailed, FailureReason } from "host:iso";`. Switch on `e.reason` (`Trapped`, `OutOfFuel`, `OutOfMemory`, `TimeLimit`, `Cancelled`, `Panic`, `Refused`) and read `e.path` (the isolate's path, `0.2`), `e.name`, `e.message`, `e.id` and `e.report` (the saved choice log, or `null`). This module stays free of `host:iso`, so a program that only wants the policy does not have to list it in `needs`.

  * `restart(maxRestarts: i32, windowMs: i64): Supervisor` — restart on a failure, at most `maxRestarts` times in any window of `windowMs` milliseconds, then escalate (a program that cannot stay up stops, loudly, instead of restarting for ever). `ignore(): Supervisor` — log and forget. `escalate(): Supervisor` — pass the failure up.
  * The `Supervisor` methods: `decide` (argument `now: i64`, result `Decision`: `{ kind: "restart" }`, `{ kind: "ignore" }` or `{ kind: "escalate" }`) and `restartsInWindow` (the restarts inside the window ending at `now`).

The server half (one isolate per connection, `drain`) is `std/serve`, below.

```oxs
import { IsolateFailed } from "host:iso";
import { restart, Decision } from "std/supervise";

export function nextStep(failure: IsolateFailed, now: i64, budget: i32): string {
  const sup = restart(budget, 60000);
  const decision: Decision = sup.decide(now);
  switch (decision.kind) {
    case "restart":
      return `restart ${failure.path} after: ${failure.message}`;
    case "ignore":
      return "ignore";
    case "escalate":
      return `escalate ${failure.path}`;
  }
}
```

## `std/serve`

A TCP server in one call (stage 8.4 G3, owner decision D-64): `serve` accepts connections on a `host:net` listener and runs **one supervised isolate per connection**. Needs `Net`, `Iso`, `Timer` and `Clock` among the arguments of `main` (and in `needs`), and an isolate entry: an exported function marked `@isolate_entry`, or named in `oxi.toml` `[isolates] entries = ["name"]` (the name is what `iso.entry("name")` and `serve` take; `OXS-E0450` checks the signature, `OXS-E0451` a manifest name that is no exported function). The entry's parameters are the capabilities a child can receive (`Log`, `Net`: only its own connection, `Tx`, `Rx`) and at most one trailing `i32` start argument; the child's `main` is **not** run again (a module with entries also exports `oxi_init_child`). The child takes its connection with `net.adopted()`.

  * `ServeEnv { net, iso, timer, clock }`: the four capabilities `serve` uses, built in `main` (`const env: ServeEnv = { net: net, iso: iso, timer: timer, clock: clock };`).
  * `serve(env: ServeEnv, listener, entry: string, policy: Supervisor, options: ServeOptions, server: Server): Result<i32, i32>` (async) — accepts until `server.drain()`, `options.stopAfter` connections or an error; answers the number of connections accepted, or `Err(status)`: the `FailureReason` value (16..20) of a failure the policy escalated, of a failed accept, or `22` for an `entry` that is not an isolate entry.
  * `spawnSupervised(net, iso, entry: string, conn: Conn): Result<i32, IsolateFailed>` (async) — the building block under `serve`: moves `conn` into a new supervised isolate that starts at the isolate entry `entry` and waits for it; the ticket of `detach` never reaches the program, and `Err(IsolateFailed)` is the child's failure, or `reason === Refused` with `message` saying why (no such entry, status 22; too many isolates, 21; the connection could not be moved) when nothing ran; on every `Err` the connection is closed. A server with its own accept loop uses this instead of `serve`.
  * `ServeOptions { pollMs, drainMs, maxConnections, stopAfter }` and `defaultOptions()` (100 ms, 5000 ms, 16, 0 = until drained). `maxConnections` (at most 60) is the number of handler tasks and so the most isolates alive at once; a connection that arrives while all are busy waits (in a queue of that size, then in the operating system's backlog), so backpressure never drops a connection. A fixed pool because OxiScript cannot hold a growing number of `Task` handles; an idle handler looks at the queue now and then (every 2 ms at first, backing off to 40 ms plus 3 ms per handler), so an idle server costs a few hundred cheap wake-ups a second.
  * `Server` (a class, one per `serve`): `draining`, `live`, `accepted`, `finished`, `failed`, `rejected`, `escalated`, `queue`, and the method `server.drain()`. Call `server.drain()` from any task of the program (a timer task, a control connection read by another task) to stop accepting: the listener is closed, queued and live connections get `options.drainMs` milliseconds, and what is still alive after that is cancelled (its isolate stops with `Cancelled`).
  * The failure policy is a `Supervisor` of `std/supervise`. A connection cannot be restarted (its socket was moved into the child and closed with it), so **`restart(n, ms)` means "keep serving, and count the failure against a budget"**: at most `n` failures in any window of `ms` milliseconds, the next one escalates. `ignore()` keeps serving whatever happens; `escalate()` stops accepting at the first failure and `serve` returns the failure's status as `Err` (decode it with `failureOf`). The window uses `clock.now()`. A start the host refuses with status 21 (its isolate limit) is not a failure: the connection is closed and counted in `server.rejected`.

`oxi new NAME --template server` writes a working HTTP-ish server (`oxi run main.oxs --allow-listen=127.0.0.1:8080`, then `curl http://127.0.0.1:8080/hello`). Per-connection limits go in `oxi.toml` `[limits.connection]` (`fuel`, `memory` in MiB, `time_ms`); the operator's own limits can only lower them.

```oxs
import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";
import { Timer } from "host:timer";
import { Clock } from "host:clock";
import { ignore } from "std/supervise";
import { serve, Server, ServeEnv, defaultOptions } from "std/serve";

async function echoOnce(net: Net): Result<i32, i32> {
  const conn = net.adopted()?;
  const n = await net.recv_async(conn, 4096, 5000)?;
  await net.write_async(conn, net.chunk(conn)?, 5000)?;
  net.close(conn)?;
  return Ok(n);
}

@isolate_entry
export async function echo(log: Log, net: Net): void {
  const r = await echoOnce(net);
  switch (r.kind) {
    case "ok":
      log.write(1, `echoed ${r.value} bytes`);
    case "err":
      log.write(3, `echo failed ${r.error}`);
  }
}

export async function main(log: Log, iso: Iso, net: Net, timer: Timer, clock: Clock): void {
  const listener = net.listen(0);
  switch (listener.kind) {
    case "err":
      log.write(4, `cannot listen: ${listener.error}`);
    case "ok": {
      let options = defaultOptions();
      options.stopAfter = 100;
      const server = new Server();
      const env: ServeEnv = { net: net, iso: iso, timer: timer, clock: clock };
      const r = await serve(env, listener.value, "echo", ignore(), options, server);
      switch (r.kind) {
        case "ok":
          log.write(2, `served ${r.value}`);
        case "err":
          log.write(4, `stopped with status ${r.error}`);
      }
    }
  }
}
```

## Rounding of `toFixed` and `round`, and float `toString` formatting

`toFixed` and `round` round halfway cases to the even neighbour (round-half-even on the exact binary value), unlike JavaScript's `Number.prototype.toFixed` and `Math.round`: `toFixed(0.125, 2)` is `"0.12"`, `round(2.5)` is `2`. When JavaScript `Math.round` behaviour is needed (halfway cases toward $+\infty$, `-0.5` $\to$ `-0.0`), use `roundHalfUp` from `std/math`.

`f64.toString()` (and `${x}` template interpolation, implemented in `oxiscript-rc` via Rust's shortest round-trip `{:?}` with trailing `.0` stripped) uses positional notation for $0$ and $10^{-4} \le |x| < 10^{16}$ and switches to scientific notation below `1e-4` and from `1e16` upward (unlike JavaScript, which switches at `1e-6` and `1e21`).
