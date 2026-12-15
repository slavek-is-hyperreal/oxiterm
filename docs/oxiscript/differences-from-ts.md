# What differs from TypeScript

OxiScript reads like TypeScript, so you can read a file without learning anything. Writing is where it bites: ten rules are stricter or different. Each section below has a one-line summary, a few bullets, and the same idea in both languages. When the checker rejects something, the error code links to its page.

## Numbers have sizes

There is no `number`: you pick an integer or float type, and types never mix by themselves.

- Integers are `i8 i16 i32 i64 u8 u16 u32 u64`; floats are `f32 f64`.
- An unsuffixed integer literal takes the type its context needs (default `i32`); a float literal is `f64`. Suffixes fix the type: `200u8`, `1.5f32` (`1f32` is wrong, write `1.0f32`).
- `a + b` and `a < b` with two different types is an error ([`OXS-E0110`](/reference/codes/OXS-E0110/)). Convert with `as`.
- Integer overflow traps. `+%` wraps and `+|` saturates. Integer `/` truncates.

:::compare
```ts
function half(n: number): number {
  return n / 2;
}
```
```oxs
export function half(n: i32): f64 {
  return (n as f64) / 2.0;
}
```
:::

`as` binds looser than `+ - * /`, so `a + b as f64` means `(a + b) as f64`. Write `(a as f64) + (b as f64)`.

:::compare
```ts
function mix(a: number, b: number): number {
  return a + b;
}
```
```oxs
export function mix(a: i32, b: i64): i64 {
  return (a as i64) + b;
}
```
:::

```oxs-err OXS-E0110
export function mix(a: i32, b: i64): i64 {
  return a + b;
}
```

### Widening without `as`

One exception: a value may grow to a type that holds every one of its values, without `as`, in three places only: an assignment or initialiser with a declared type (`const x: f64 = n`), a call argument (functions, methods, constructors, host calls) and a `return`.

| From | Allowed targets without `as` |
|---|---|
| `i8` | `i16` `i32` `i64` `f32` `f64` |
| `i16` | `i32` `i64` `f32` `f64` |
| `i32` | `i64` `f64` |
| `i64` | none |
| `u8` | `u16` `u32` `u64` `i16` `i32` `i64` `f32` `f64` |
| `u16` | `u32` `u64` `i32` `i64` `f32` `f64` |
| `u32` | `u64` `i64` `f64` |
| `u64` | none |
| `f32` | `f64` |
| `f64` | none |

Everything else needs `as`: narrowing, signed to unsigned, `i32` to `f32`, `i64` or `u64` to `f64`, float to integer.

:::compare
```ts
function average(total: number, count: number): number {
  return total / count;
}
```
```oxs
export function average(total: i64, count: i32): f64 {
  return (total as f64) / (count as f64);
}
```
:::

Where widening never applies:

- Operands of operators and comparisons (`a + b`, `a < b`): there is no C-style promotion.
- Array element types (`i32[]` is not `i64[]`) and `T | null`.
- Object-literal fields (`{ x: n }`), array-literal elements, `Ok(n)`, the branches of `c ? a : b`.
- A parameter whose type parameter is inferred from this call's own arguments (`pick(a, b)`). An explicit `id<i64>(n)` does widen.

Widening an integer `a / b` or `a * b` still computes it in the narrow type: `const m: f64 = a / b` divides integers and warns ([`OXS-W0006`](/reference/codes/OXS-W0006/)). Convert the operands first.

## Only === and !==

There is one equality and no coercion, so `==` does not exist.

- `==` is an error ([`OXS-E0005`](/reference/codes/OXS-E0005/)). You probably write `===` already.
- Classes compare by reference identity (`===`). Structs and discriminated unions opt into structural `===` and compiler-generated `equals`/`hash` via `implements Eq` (or `HashEq`); without it `===` is [`OXS-E0110`](/reference/codes/OXS-E0110/). Arrays use `equals(a, b)` from `std/array`.

:::compare
```ts
function same(a: number, b: number): boolean {
  return a == b;
}
```
```oxs
export function same(a: i32, b: i32): bool {
  return a === b;
}
```
:::

```oxs-err OXS-E0005
export function same(a: i32, b: i32): bool {
  return a == b;
}
```

## Semicolons are mandatory

Every statement ends with `;`, because there is no automatic semicolon insertion.

- A missing `;` is [`OXS-E0004`](/reference/codes/OXS-E0004/).
- `oxi check --fix` inserts them; `oxi check --fix-only semicolons` inserts only those. The VS Code extension does it on save.
- A `;` is never added where it would change the meaning, for example before a line that starts with `(` or `[`.
- `oxi fmt` refuses a file with syntax errors: fix first, then format.

:::compare
```ts
const total = 1 + 2
console.log(total)
```
```oxs
export function total(): i32 {
  const t = 1 + 2;
  return t;
}
```
:::

```oxs-err OXS-E0004
export function total(): i32 {
  const t = 1 + 2
  return t;
}
```

## Errors are values, not exceptions

There is no `throw`, `try` or `catch`: a function that can fail returns `Result<T, E>`.

- `Ok(v)` is success and `Err(e)` is failure.
- `e?` unwraps an `Ok`, or returns the `Err` from the current function right away.
- That function must itself return `Result<_, E>` with the same `E`. There is no automatic error conversion ([`OXS-E0104`](/reference/codes/OXS-E0104/)): map a different error with a `switch` first.

:::compare
```ts
function parsePort(n: number): number {
  if (n < 1 || n > 65535) {
    throw new Error("port out of range");
  }
  return n;
}
function describe(n: number): string {
  return `port ${parsePort(n)}`;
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
:::

The error types must match. When they do not, translate the error yourself with a `switch`:

:::compare
```ts
// any error can propagate
function b(): number {
  return a();
}
```
```oxs
function a(): Result<i32, i32> {
  return Ok(1);
}

export function b(): Result<i32, string> {
  const r = a();
  switch (r.kind) {
    case "ok":
      return Ok(r.value);
    case "err":
      return Err(`status ${r.error}`);
  }
}
```
:::

```oxs-err OXS-E0104
function a(): Result<i32, i32> {
  return Ok(1);
}

export function b(): Result<i32, string> {
  const v = a()?;
  return Ok(v);
}
```

## struct is a value, class is a reference

Data is a `struct` and is copied on assignment; shared, mutable identity needs a `class`.

- A `struct` is copied when assigned or passed. A method that assigns `this.x` must be marked `mutating`.
- A `class` is a reference: `new Counter()`. Two variables can point at the same object.
- There is no `extends`. Use `interface` and composition.
- An `interface` describes behaviour only, not data.

:::compare
```ts
interface Point { x: number; y: number }
class Counter {
  n = 0;
  bump() { this.n += 1; }
}
```
```oxs
struct Point {
  x: f64;
  y: f64;

  mutating moveRight(dx: f64): void {
    this.x = this.x + dx;
  }
}

class Counter {
  n: i32 = 0;

  bump(): void {
    this.n = this.n + 1;
  }
}

export function demo(): i32 {
  const c = new Counter();
  const same = c;
  same.bump();
  return c.n;
}
```
:::

Here `demo` returns `1`: `c` and `same` are one object.

## Object literals need a type

There are no anonymous object types, and sum types are TypeScript's discriminated unions.

- `{ x: 1.0 }` needs a type from context: a declared `struct`, a parameter or a return type ([`OXS-E0103`](/reference/codes/OXS-E0103/)).
- A union such as `{ kind: "circle"; ... } | { kind: "rect"; ... }` is written exactly as in TypeScript.
- A `switch` over a union, an enum, a `bool` or `T | null` must cover every case. It has no fall-through.

:::compare
```ts
const p = { x: 1, y: 2 };
```
```oxs
struct Point {
  x: f64;
  y: f64;
}

export function origin(): Point {
  const p: Point = { x: 1.0, y: 2.0 };
  return p;
}
```
:::

```oxs-err OXS-E0103
const p = { x: 1.0, y: 2.0 };
```

:::compare
```ts
type Shape =
  | { kind: "circle"; r: number }
  | { kind: "rect"; w: number; h: number };

function area(s: Shape): number {
  switch (s.kind) {
    case "circle": return Math.PI * s.r * s.r;
    case "rect": return s.w * s.h;
  }
}
```
```oxs
type Shape = { kind: "circle"; r: f64 } | { kind: "rect"; w: f64; h: f64 };

export function area(s: Shape): f64 {
  switch (s.kind) {
    case "circle":
      return 3.14159 * s.r * s.r;
    case "rect":
      return s.w * s.h;
  }
}
```
:::

## Capabilities come in through main

There are no globals such as `console`, `fetch`, `Math` or `process`; a program reaches the outside world only through values handed to `main`.

- `export function main(log: Log, ...)` receives what the program may use. The types come from `import { Log } from "host:log";`.
- A host call that can fail returns `Result<T, i32>`; the `i32` is a host status code.
- In a project, `oxi check` compares the imports with `needs` in `oxi.toml`: every imported `host:` module must be listed ([`OXS-E0400`](/reference/codes/OXS-E0400/)), and `needs` must equal the host interfaces `main` takes, in parameter order ([`OXS-E0402`](/reference/codes/OXS-E0402/)).

:::compare
```ts
console.log("hello");
const res = await fetch(url);
```
```oxs
import { Log } from "host:log";

export function main(log: Log): void {
  log.write(2, "hello");
}
```
:::

## Strings are UTF-8

A string is a sequence of UTF-8 bytes, so its size is in bytes and there is no indexing.

- Use `s.byteLength`, not `.length` ([`OXS-E0108`](/reference/codes/OXS-E0108/)).
- There is no `s[i]`. Iterate with `s.chars()` (code points) or `s.bytes()`.
- Template literals work: `` `n = ${n}` ``.
- `+` does not join a string and a number. Use a template literal.

:::compare
```ts
function size(s: string): number {
  return s.length;
}
```
```oxs
export function size(s: string): i32 {
  return s.byteLength;
}
```
:::

```oxs-err OXS-E0108
export function size(s: string): i32 {
  return s.length;
}
```

:::compare
```ts
function countA(s: string): number {
  let n = 0;
  for (const ch of s) {
    if (ch === "a") n++;
  }
  return n;
}
```
```oxs
export function countA(s: string): i32 {
  let n: i32 = 0;
  for (const ch of s.chars()) {
    if (ch === 97) {
      n += 1;
    }
  }
  return n;
}
```
:::

Here `97` is the code point of `a`.

## The ? whitespace rule

The same `?` means three things, and a space tells them apart.

- `f()?` (no space before `?`) is the try operator from the errors section.
- `c ? a : b` (space before `?`) is the conditional.
- `a?.b` is optional chaining on `T | null`.
- Do not write `f() ?`: it is read as a conditional and fails ([`OXS-E0006`](/reference/codes/OXS-E0006/)).

:::compare
```ts
const len = user?.name?.length ?? 0;
const label = ok ? "yes" : "no";
```
```oxs
function g(): Result<i32, string> {
  return Ok(1);
}

export function f(c: bool): Result<i32, string> {
  const a = g()?;
  return Ok(c ? a : 0);
}
```
:::

## Removed features and small rules

Anything dynamic is gone, and a few spellings are stricter than in TypeScript.

- No `any`, `undefined`, `var`, `typeof`, `instanceof`, `for...in`, `delete`; most of them give [`OXS-E0900`](/reference/codes/OXS-E0900/), which points at the replacement. Absence is `T | null`, with `null`, `??` and `?.`.
- `async function`, `await`, `defer` and `select` are in the language reference (`grammar.md` section 3.5) and pass `oxi check`; a program that uses them compiles to state machines and runs (stage 8.4, step A3).
- Exported declarations need explicit parameter and return types. `export` is module visibility, as in TypeScript.
- A function the host calls is marked `@host` and exported from the entry module; only `main` and `@host` functions become Wasm exports, so do not put `@host` on helpers. Its signature must fit the host boundary: parameters are numbers, `bool`, enums, at most one `string` or `u8[]`; the result is a number, `bool`, enum or `void`; not generic ([`OXS-E0121`](/reference/codes/OXS-E0121/)).
- `i++` is a statement, not a value.
- Mixing `&`, `|`, `<<` or `??` with other operators needs parentheses ([`OXS-E0007`](/reference/codes/OXS-E0007/), [`OXS-E0008`](/reference/codes/OXS-E0008/), [`OXS-E0009`](/reference/codes/OXS-E0009/)).

:::compare
```ts
function pick(v: string | undefined): string {
  return v ?? "none";
}
```
```oxs
export function pick(v: string | null): string {
  return v ?? "none";
}
```
:::

:::compare
```ts
// the host calls this every frame
export function step(x: number): number {
  return x;
}
```
```oxs
@host
export function step(x: i32): i32 {
  return x;
}
```
:::

A `@host` function cannot take a struct:

```oxs-err OXS-E0121
struct P {
  x: i32;
}

@host
export function f(p: P): i32 {
  return p.x;
}
```

:::compare
```ts
const ok = (a ?? b) || c;
```
```oxs
export function f(a: bool | null, b: bool, c: bool): bool {
  return (a ?? b) || c;
}
```
:::

```oxs-err OXS-E0009
export function f(a: bool | null, b: bool, c: bool): bool {
  return a ?? b || c;
}
```
