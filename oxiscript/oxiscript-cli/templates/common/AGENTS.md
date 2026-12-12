# AGENTS.md: writing OxiScript

OxiScript (`.oxs`) reads like TypeScript but is a smaller, stricter language that compiles to WebAssembly. You already know the syntax. This file lists only what differs, and the loop that keeps you correct.

## The loop

```text
edit -> oxi check --json -> apply machine-applicable fixes -> repeat until "ok": true
```

* `oxi check --json` prints one JSON document (schema 1). Every diagnostic has a stable `code` (`OXS-E0005`), a `range`, and `fixes`. Apply fixes whose `applicability` is `machine-applicable` without asking; `oxi check --fix` does exactly that and rewrites the files. `maybe-incorrect` fixes are suggestions: read them. `advice` fixes have no edit.
* Syntax errors hide type errors: after the syntax is clean, expect a second wave. Keep looping.
* `oxi explain OXS-E0100` explains any code with an example. `oxi fmt` formats (no options; it keeps comments, a BOM and CRLF line endings, and writes raw control or invisible characters inside string literals as escapes); run it before finishing.
* Never invent library functions. Everything a program can call is in its own code, the built-in members listed below, and the host interfaces under `idl/` (`import { Log } from "host:log"`).

<!-- oxs-core:begin -->
## What differs from TypeScript

1. **Numbers.** There is no `number`. Integers are `i8 i16 i32 i64 u8 u16 u32 u64`, floats are `f32 f64`. An unsuffixed integer literal takes the type its context needs (default `i32`), a float literal defaults to `f64`; suffixes fix the type (`200u8`, `1.5f32`; `1f32` is wrong, write `1.0f32`). Types never mix inside an expression: `a + b` with `i32` and `i64` is an error, so is `a < b`; convert with `as` (`n as f64`). The one exception is a lossless widening of a whole value at an assignment or initialiser with a declared type (`const x: f64 = n` with `n: i32`), a call argument (functions, methods, constructors, host calls) and a `return`. Allowed: `i8`→`i16`→`i32`→`i64`, `u8`→`u16`→`u32`→`u64`, an unsigned type to a strictly wider signed one (`u8`→`i16`, `u16`→`i32`, `u32`→`i64`), `f32`→`f64`, `i8 i16 u8 u16`→`f32`, `i8 i16 i32 u8 u16 u32`→`f64`. Everything else needs `as`: narrowing, signed to unsigned, `i32`→`f32`, `i64`/`u64`→`f64`, float to integer. It never applies to array element types (`i32[]` is not `i64[]`), to `T | null`, to object-literal fields (`{ x: n }`), array-literal elements, `Ok(n)`, `c ? a : b`, or a parameter whose type parameter is inferred from this call's own arguments (`pick(a, b)`, `mk(n)`); `id<i64>(n)` and a method of a `Box<i64>` widen. Widening an integer `a / b` or `a * b` still computes it in the narrow type (`const m: f64 = a / b` divides integers, warning `OXS-W0006`): convert the operands first. `as` binds looser than `+ - * /`, so `a + b as f64` is `(a + b) as f64`: write `(a as f64) + (b as f64)`. Integer `/` yields an integer: to average, convert both operands first. Integer overflow traps; `+%` wraps and `+|` saturates; integer `/` truncates.
2. **`===` and `!==` only.** `==` is `OXS-E0005`. Classes compare by identity (`===` compares references); structs and discriminated unions get structural `===`/`!==` and compiler-generated `equals`/`hash` only by opting in with `implements Eq` (or `HashEq` / `Hash`, e.g. `struct Point implements Eq { x: f64; y: f64; }`, `type Shape implements Eq = ...`). Float fields allow `Eq` with IEEE semantics (`NaN !== NaN`, `-0.0 === 0.0`), while derived `Hash` refuses float fields (`OXS-E0129`). On structs/unions without `implements Eq` and on arrays, `===` is `OXS-E0110`; arrays use `equals(a, b)` from `std/array` and `.clone()`.
3. **`;` is mandatory** after every statement (`OXS-E0004`). `oxi check --fix` inserts it (`oxi check --fix-only semicolons` inserts only the `;`, and the VS Code extension does that on save; a `;` is never added where it would change the meaning, e.g. before a line that starts with `(` or `[`). `oxi fmt` refuses a file with syntax errors: fix first, then format.
4. **No exceptions.** No `throw`, `try`, `catch`. A function that can fail returns `Result<T, E>` (`Ok(v)`, `Err(e)`); `e?` unwraps `Ok` or returns the `Err` from the current function, which must itself return `Result<_, E>` with the same `E` (there is no automatic error conversion: map a different error with a `switch` first).
5. **`struct` is a value, `class` is a reference.** Data is a `struct` (copied on assignment; a method that assigns `this.x` must be `mutating`). Identity and shared mutation need a `class` (`new Counter(0)`). No `extends`; use `interface` + composition. `interface` describes behaviour only.
6. **No anonymous object types.** An object literal `{ x: 1.0 }` needs a type from context (a declared `struct`, a parameter, a return type). Sum types are TypeScript's discriminated unions: `type Shape = { kind: "circle"; r: f64 } | { kind: "rect"; w: f64; h: f64 };`. A `switch` over a union, an enum, a `bool` or `T | null` must be exhaustive and has no fall-through.
7. **Capabilities come in through `main`.** There are no globals such as `console`, `fetch`, `Math`, `process`. A program touches the outside world only through values its `export function main(log: Log, ...)` receives; their types come from `import { Log } from "host:log";`. Host calls return `Result<T, i32>` when they can fail (the `i32` is a host status code). `oxi run` also provides `host:clock` (wall clock and monotonic stopwatch; a run that reads it is not reproducible) and, only for directories the operator names with `--allow-fs=DIR[:ro]`, `host:fs` (relative paths under a directory handle, never `..`, absolute paths or symlinks that lead out), `host:proc` (only for programs the operator allows with `--allow-proc=/abs/path`: an argument list, no shell, empty environment) and `host:net` (TCP only to `--allow-net=HOST:PORT` and from `--allow-listen=IP:PORT` grants, picked by index; read with `recv` then `chunk`); none of these exists in the playground or in page scripts. In a project, `oxi check` enforces `oxi.toml` `needs`: every `host:` module the program imports must be listed (`OXS-E0400`), and `needs` must equal the host interfaces `main` takes, in parameter order (`OXS-E0402`). Local Rust crates (`import { f } from "rust:./crates/<name>"`) and inline `rust function` blocks (compiled with `#![forbid(unsafe_code)]`) require conscious opt-in (`[rust] crates` / `inline = true` in `oxi.toml`, or `@rust(...)` on single-file `main`; `OXS-E0412`) and are unavailable in the browser playground/course.
8. **Strings are UTF-8.** `s.byteLength`, not `.length`; no `s[i]`; iterate with `s.chars()` (code points) or `s.bytes()`. Template literals work: `` `n = ${n}` ``. `+` does not join a string and a number.
9. **The `?` whitespace rule.** `f()?` (no space before `?`) is the try operator; `c ? a : b` (space before `?`) is the conditional; `a?.b` is optional chaining on `T | null`. Do not write `f() ?`.
10. **No `any`, `undefined`, `var`, `typeof`, `instanceof`, `for...in`, `delete`.** Absence is `T | null` (`null`, `??`, `?.`). Declarations need explicit parameter and return types where exported. `export` is module visibility, exactly like TypeScript, in every module including the entry module: any signature is allowed, generics included. A function the *host* calls is marked `@host` and must be exported from the entry module: `@host export function step(dt: f64): void`. Only `main` and `@host` functions become Wasm exports, and a `@host` signature must fit the host boundary: parameters are numbers, `bool`, enums, at most one `string` or `u8[]`; the result is a number, `bool`, enum or `void`; not generic (`OXS-E0121`). Do not put `@host` on helpers. `i++` is a statement, not a value. Mixing `&`, `|`, `<<`, `??` with other operators needs parentheses (`OXS-E0007`..`E0009`).
11. **Resources are asked for, never taken.** A program that needs more than the default budget says so on `main`: `@limits(fuel: 50000000, pump_fuel: 100000000, memory: 64)` (instructions per call, per pump, MiB) or, in a project, `[limits]` in `oxi.toml` (not both: `OXS-E0431`). `fuel: "unlimited"` is only a request. The host compares it with its policy before the program starts and grants, refuses (`OXS-E0432`) or grants less (`OXS-W0430`); it never grants above its maximum, the playground and OxiUI page scripts never grant unlimited, and time and memory limits always stay. `oxi run --fuel unlimited` / `--allow-unlimited` are the operator's switches. Module size budgets (`@limits(module: N)` or `[limits] module_mib = N`, MiB) warn without blocking on `oxi build` and `oxi run` (`OXS-W0432`; `oxi check` does not emit Wasm). Host module size ceilings are optional (`None` by default in `oxi run`, `oxi test`, and local `oxi-native`, enabled with `--max-module-mib N`; 8 MiB by default in the playground and OxiUI page scripts unless changed/disabled by the operator; exceeding an active ceiling fails instantiation with `OXS-E0409`).
12. **Async runs (stage 8.4).** `async function`, `await e` (`await e?` is `(await e)?`), `defer { }`, `select { case v = await e: ... }` and `await scope(async (s: Scope): R => { ... })` / `tryScope` with `s.spawn(p)` pass `oxi check` and compile to state machines that run on `oxi run` / `oxi test` (the awaitable host operations are `host:timer` today; the `name_async` members of net, fs and proc come with step A4). `OXS-E0800` says where a missing `async` goes, with a machine-applicable fix. A call of an `async` function only builds a `Pending<R>`; it must be awaited or spawned exactly once (`OXS-E0802`, `OXS-E0803`). `defer { }` runs at the end of its enclosing block (last registered first, also on `return`, `?`, `break`, `continue` and, in an `async` function, on cancellation); it works in every function. A chain of awaited `async` calls is not bounded by the Wasm stack (every 64th level runs as its own scheduler task). The reference is `docs/oxiscript/grammar.md` section 3.5.

## Complete examples

Every block below is a whole module that passes `oxi check`.

```oxs
export function average(total: i64, count: i32): f64 {
  return (total as f64) / (count as f64);
}
```

A lossless widening needs no `as` at an assignment, a call argument or a `return` (`i32` to `f64`, `u8` to `i32`, `f32` to `f64`), never inside `a + b`.

```oxs
function half(x: f64): f64 {
  return x / 2.0;
}

export function mean(n: i32, small: u8): f64 {
  const wide: i64 = small;
  return half(n) + half(wide as f64);
}
```

```oxs
function parsePort(n: i32): Result<u16, string> {
  if (n < 1 || n > 65535) {
    return Err("port out of range");
  }
  return Ok(n as u16);
}

export function describe(n: i32): Result<string, string> {
  const port = parsePort(n)?;
  return Ok(`port ${port}`);
}
```

```oxs
import { Log } from "host:log";
import { State } from "host:state";

function bump(state: State, key: string): Result<i64, i32> {
  const slot = state.open(key)?;
  const next = state.get_i64(slot)? + 1;
  state.set_i64(slot, next)?;
  return Ok(next);
}

export function main(log: Log, state: State): void {
  const r = bump(state, "taps");
  switch (r.kind) {
    case "ok":
      log.write(2, `taps = ${r.value}`);
    case "err":
      log.write(4, `state failed with status ${r.error}`);
  }
}
```

```oxs
struct Point {
  x: f64;
  y: f64;
}

type Shape = { kind: "circle"; r: f64 } | { kind: "rect"; w: f64; h: f64 };

export function area(s: Shape): f64 {
  switch (s.kind) {
    case "circle":
      return 3.14159 * s.r * s.r;
    case "rect":
      return s.w * s.h;
  }
}

export function origin(): Point {
  return { x: 0.0, y: 0.0 };
}

law area_of_rect_is_commutative(w: f64, h: f64) {
  area({ kind: "rect", w: w, h: h }) === area({ kind: "rect", w: h, h: w })
}
```

A program that asks the host for more fuel and memory than the default (a request; the host decides).

```oxs
import { Log } from "host:log";

@limits(fuel: 50000000, memory: 64)
export function main(log: Log): void {
  log.write(2, "a big job");
}
```

A digit parser over code points; note the parentheses around the cast.

```oxs
export function parseDigits(s: string): Result<i32, string> {
  let total: i32 = 0;
  for (const ch of s.chars()) {
    if (ch < 48 || ch > 57) {
      return Err("not a digit");
    }
    total = total * 10 + ((ch - 48) as i32);
  }
  return Ok(total);
}
```

## Frequent mistakes and what the checker says

```oxs-err OXS-E0110
export function digit(total: i32, ch: u32): i32 {
  return total * 10 + (ch - 48) as i32;
}
```

```oxs-err OXS-E0104
function a(): Result<i32, i32> {
  return Ok(1);
}

export function b(): Result<i32, string> {
  const v = a()?;
  return Ok(v);
}
```

```oxs-err OXS-E0005
export function same(a: i32, b: i32): bool {
  return a == b;
}
```

```oxs-err OXS-E0300
export function half(x: number): number {
  return x / 2;
}
```

```oxs-err OXS-E0121
struct P {
  x: i32;
}
@host export function f(p: P): i32 {
  return p.x;
}
```

```oxs-err OXS-E0108
export function size(s: string): i32 {
  return s.length;
}
```

```oxs-err OXS-E0100
export function widen(n: i64): f64 {
  return n;
}
```

```oxs-err OXS-E0103
const p = { x: 1.0, y: 2.0 };
```

## Standard library and built-in members

* **Built-in members (no import needed):**
  * arrays `T[]`: `length`, `push`, `pop` (returns `T | null`), `map`, `filter`, `reduce`, `forEach`, `slice`, `some`, `every`, `concat`, `clone`
  * strings: `byteLength`, `bytes()`, `chars()`, `slice`, `startsWith`, `endsWith`, `includes`, `indexOf`, `hash()`, `equals(other)`
  * numbers: `toString()`, `x.wrapping<u8>()`, `x.saturating<u8>()`, `hash()`, `equals(other)`; bools: `toString()`, `hash()`, `equals(other)`; unions: `x.downcast<Variant>()`
  * prelude: `Result`, `Ok`, `Err`, and `range(a, b)` for `for (const i of range(0, n))`.
* **Bundled standard library modules (`import { ... } from "std/...";`, reference in `docs/oxiscript/std.md`):**
  * `std/math`: float intrinsics (`abs`, `sqrt`, `floor`, `ceil`, `trunc`, `round`, `roundHalfUp`, `clampToByte`, `toUint32Wrapping`, `min`, `max`, `copysign`, `bitsOf`, `fromBits`, `isNaN`, `isFinite`, `isInfinite`, `clamp`, `sign`, `scalbn`, plus `*F32` variants), deterministic transcendentals (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `log`, `log2`, `log10`, `pow`, `cbrt`, `hypot`), integer bit/math helpers (`clz*`, `ctz*`, `popcnt*`, `rotl*`, `rotr*`, `min*`, `max*`, `abs*`, `clamp*`, `wrapping*`, `saturating*`), constants (`PI`, `TAU`, `E`, `LN2`, `SQRT2`, `INF`, `NEG_INF`, `NAN`, `EPSILON`, type `MIN`/`MAX`).
  * `std/string`: `isEmpty`, `charCount`, `byteAt`, `compare`, `fromUtf8`, `fromCodePoint`, `trim`, `trimStart`, `trimEnd`, `split`, `replace`, `replaceAll`, `repeat`, `padStart`, `padEnd`, `toUpperAscii`, `toLowerAscii`, `indexOfFrom`, `startsWithAt`, `lastIndexOf`, `parseInt`, `parseInt32`, `parseFloat`, `toRadix`, `toRadixU64`, `toRadixI32`, `toFixed`.
  * `std/array`: `isEmpty`, `first`, `last`, stable merge sort `sortBy`, `sortI32`, `sortI64`, `sortU32`, `sortU64`, `sortF64`, `sortString`, `isSortedBy`, `reverse`, `reverseInPlace`, `indexOf`, `includes`, `find`, `findIndex`, `join`, `fill`, `flatMap`, `insertAt`, `removeAt`, `clone`, `equals`.
  * `std/result`: `isOk`, `isErr`, `unwrapOr`, `unwrapOrElse`, `unwrapErrOr`, `okValue`, `errValue`, `map`, `mapErr`, `mapOr`, `andThen`, `orElse`, `flatten`, `all`.
  * `std/collections`: `Hash`, `Eq<T>`, `HashEq<T>`, `hashCombine`, `MapEntry<K, V>`, insertion-ordered `Map<K, V>` and `Set<T>` (`size`, `isEmpty`, `has`, `get`, `getOr`, `set`/`add`, `remove`, `clear`, `keys`, `values`, `entries`, `forEach`).
  * `std/date`: UTC proleptic Gregorian `Date`, `DateTime` (millisecond precision), and ISO 8601 `Duration` (`date`, `dateTime`, `fromEpochMs`, `toEpochMs`, `daysFromCivil`, `civilFromDays`, `parseDate`, `parseDateTime`, `parseDuration`, `formatDate`, `formatDateTime`, `formatDuration`, `isLeapYear`, `daysInMonth`, `daysInYear`, `dayOfWeek`, `dayOfYear`, `addDays`, `addMonths`, `addYears`, `addDuration`, `diffDays`, `diffMs`, `compareDates`, `compareDateTimes`).
  * `std/csv`: RFC 4180 CSV parser and serializer (`parse`, `parseBytes`, `parseTable`, `parseTableBytes`, `unparse`, `unparseTable`, `parseOptions`, `formatOptions`, `detectDelimiter`, `CsvTable`, `CsvError`, `CsvErrorCode`, `CsvNewline`, `SkipEmptyLines`).
  * `std/encoding`: RFC 4648 Base64/Base64URL (`base64Encode`, `base64Decode`, `base64UrlEncode`, `base64UrlDecode`), hex (`hexEncode`, `hexDecode`), and UTF-16 interop (`utf16Length`, `utf16Units`, `fromUtf16`, `fromUtf16Lossy`, `utf8ToUtf16Offset`, `utf16ToUtf8Offset`).
  * `std/random`: deterministic seeded `xoshiro256**` + `SplitMix64` PRNG (`Rng`, `RngState`, `seedRng`, `fromState`, `nextU32`, `nextU64`, `nextF64`, `nextF32`, `nextBool`, `chance`, `nextBytes`, `below*`, `range*`, `shuffle`, `shuffled`, `pick`, `sample`, `fork`, `split`, `clone`).
  * `std/regex`: linear-time Thompson NFA + Pike VM regular expressions over UTF-8 code points with byte-offset `Match`/`Captures` spans, ASCII classes `\d`/`\w`/`\s`, `^`/`$`/`\b`, named/numbered captures, greedy/lazy quantifiers, flags `i`/`m`/`s`/`U`, `Regex.compile`, `compileWith`, `regexOptions`, `isMatch`, `find`, `findAt`, `findIter`, `findAll`, `captures`, `capturesAt`, `capturesIter`, `replace`, `replaceAll`, `replaceWith`, `replaceAllWith`, `split`, `splitN`, `escape`.
  * `std/js`: ECMAScript porting helpers (`isJsSpace`, `trimJs`, `trimJsStart`, `trimJsEnd`, `toJsString`, `jsNumber`, `parseIntPrefix`, `parseFloatPrefix`, `jsRound`, `jsMod`).
  * `std/json`: strict RFC 8259 JSON parser (`parse`, `parseBytes`, `validate`), typed `JsonValue` (`null`, `bool`, `int` `i64`, `float` `f64`, `string`, `array`, insertion-ordered `Map` `object`), `JsonError` (`code`, `message`, `offset`, `line`, `col`), `ParseOptions` (`maxDepth`, `duplicateKeys`: `LastWins`/`FirstWins`/`Error`, `maxObjectKeys`, `maxTotalKeys`), `stringify` (compact and indented), `stringifyStrict`, `escapeString`, `quoteString`, constructors/accessors, `equals`, `clone`.
  * `std/supervise`: failure policy for isolates started with `start_supervised_async` (`failureOf`, `reasonName`, `Supervisor`: `restart(maxRestarts, windowMs)`, `ignore()`, `escalate()`, `decide(now)`).
  * `std/serve`: a TCP server, one supervised isolate per connection (`serve(net, iso, timer, clock, listener, "entry", policy, options, server)`, `defaultOptions()`, `Server.drain()`); the entry is an exported function marked `@isolate_entry` (or listed in `oxi.toml` `[isolates] entries`) that takes its connection with `net.adopted()`; per-connection limits in `oxi.toml` `[limits.connection]`; `oxi new NAME --template server` shows it.
  * `std/supervise`: what to do when an isolate started with `start_supervised_async` stops (`failureOf`, `reasonName`, `Supervisor` with `restart(maxRestarts, windowMs)`, `ignore()`, `escalate()` and `decide(now)`); pure policy, no host interface.
* **Linked Rust crates (`import { ... } from "rust:<crate>";`, requires opt-in via `@rust("<crate>")` or `[rust] crates`):**
  * `rust:miniz` / `rust:miniz_oxide`, `rust:regex`, `rust:json`, `rust:serde_json`, `rust:jiff`, `rust:image`, `rust:glam`, `rust:unicode_segmentation`, `rust:semver`, `rust:base64`, `rust:hex`, `rust:sha2`, `rust:crc32fast`, `rust:url`, `rust:oxi_algo` (generated via `oxi-bindgen`).
<!-- oxs-core:end -->

## Where things live

* `main.oxs`: the program. `oxi.toml`: name, version, `needs` (the host interfaces `main` receives, in parameter order; `oxi check` enforces it). `idl/*.idl`: host interfaces declared by this project (placeholders until the real capabilities ship).
* `oxi explain <code>`: every diagnostic code. Language reference: `docs/oxiscript/grammar.md` in the OxiScript repository (section 6 is the list of differences above, with reasons).
* `oxi run [file]` compiles and runs `main` in the sandboxed wasmi runtime (`host:log@1`, `host:state@1`); `oxi build [file] [-o out.wasm]` emits a `.wasm` module; `oxi check` is the fast type-check gate; `oxi test [paths]` runs `law` declarations as property tests.
