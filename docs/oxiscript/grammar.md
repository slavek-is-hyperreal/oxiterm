# OxiScript grammar and deviations from TypeScript

Status: **current language reference for OxiScript 0.0.4 and `main` after it** (checked 2026-12-02). It started as the MVP specification of slice 8.C (2026-11-24), was implemented by 8.P, 8.T, 8.L, 8.D0, 8.HX, 8.2a and 8.Std v0, and was checked against the implementation in 8.Spec (2026-11-26). Implicit lossless numeric widening ([D-37](../roadmap/oxiscript.md#d-37), stage 8.Widen) is in the language (section 1.1 rule 4 and section 6 row 21). The async effect (`async`, `await`, `defer`, `select`, `scope`/`tryScope`, `s.spawn`; section 3.5) is **runnable** since stage 8.4 step A3 (`oxi check` accepts it since step A2; the state-machine transform compiles it). Where this file says "MVP", it means "the language as it is today". Roadmap: [../roadmap/oxiscript.md](../roadmap/oxiscript.md). The AST it produces is `oxiscript/oxiscript-syntax/src/ast.rs`; the frozen word lists are `oxiscript-syntax/src/keywords.rs`. Source files use the extension `.oxs`.

**Design rule (owner decision 2):** a TypeScript developer must be able to *read* an OxiScript file without learning anything. Same keywords, braces, `import`/`export`, `let`/`const`, arrow functions, template strings, type annotations after `:`. Where soundness, determinism or an unambiguous grammar forces a difference, the spelling stays familiar and the difference is listed in section 6 with a side-by-side example and a reason. Real TypeScript is never parsed: nothing is accepted and then rejected later.

Notation: EBNF with `"x"` for terminals, `{ x }` repetition, `[ x ]` optional, `( a | b )` grouping, `(* comment *)`. Nonterminals are `CamelCase`, lexical tokens are `UPPER`.

---

## 1. Lexical structure

* **Source text** is UTF-8. A leading byte-order mark is ignored. Line terminators: `\n`, `\r\n`.
* **Whitespace** separates tokens and is otherwise insignificant, with exactly one exception: the `?` rule in section 1.5.
* **Comments:** `// to end of line`, `/* block, not nested */`, and `/// doc comment` (attached to the following item or member; text kept in the AST). Comments are trivia and live outside the AST (the formatter keeps them).
* **Identifiers:** `IDENT = [A-Za-z_][A-Za-z0-9_]*` (ASCII in the MVP: no homoglyph attacks, simple tooling; Unicode identifiers are reserved for a later edition). Strings and comments are full UTF-8. The exception is invisible and direction-changing characters (bidi controls such as U+202E and U+2066, zero-width characters U+200B-U+200D and U+2060, a byte order mark inside the file, control characters, and the like): they are error `OXS-E0018` everywhere in the source, in literals and comments too. Write one in a string as an escape (`\u{200d}`); a leading byte order mark is accepted. The set is Unicode's `Default_Ignorable_Code_Point` plus the bidi controls, U+2028/U+2029, U+FFF9-U+FFFB and the control characters other than tab and line breaks. Variation selectors (U+FE00-U+FE0F, U+E0100-U+E01EF) are the one contextual case: a single selector right after a visible character is ordinary text (`"❤️"`, a keycap, a CJK variant); a selector after a space, a line break, an escape, an invisible character or another selector is `OXS-E0018`.
* **Keywords** (never identifiers): `as break case class const continue default do else enum export extends false for function if implements import interface let new null private readonly return static struct switch this true while`.
* **Contextual keywords** (keywords in one position, identifiers elsewhere): `constructor from law mutating of type when`.
* **Reserved words** (frozen now so that adding a feature never breaks a program; using one is `OXS-E0900`): future features `arena async await decreases defer dyn ensures ghost impl inout invariant isolate kernel match move parallel pure region requires spawn trait trusted unsafe weak where yield` (`async`, `await`, `defer`, `spawn` and `isolate` are reserved everywhere except in the positions of section 3.5); TypeScript words that do not exist here `any debugger declare delete instanceof namespace protected public super typeof undefined unknown var with`.
* **Builtin type names** (ordinary identifiers, resolved by the checker): `bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 string void never Array Result`.

### 1.1 Numeric literals

```
INT     = ( DEC | "0x" HEX | "0b" BIN | "0o" OCT ) [ NUMSUFFIX ] ;
DEC     = DIGIT { [ "_" ] DIGIT } ;                 (* separators between digits only *)
FLOAT   = ( DEC "." DEC | "." DEC | DEC EXP | DEC "." DEC EXP | "." DEC EXP ) [ FLOATSUFFIX ] ;
EXP     = ( "e" | "E" ) [ "+" | "-" ] DEC ;
NUMSUFFIX   = "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" ;   (* integer suffixes: INT tokens only *)
FLOATSUFFIX = "f32" | "f64" ;
```

`.5` is a literal, as in TypeScript (a `.` immediately followed by a digit always starts a number; so `a ?.5 : 1` is `a ? .5 : 1`); `5.` is not a literal (a digit must follow the point). Tuple/field access by number is therefore never `t.0` (reserved: `t[0]`).

**INT and FLOAT are disjoint.** A float suffix is allowed only on a FLOAT token (`1.0f32`, `1e3f64`, `.5f32`); `1f32` is an error with the fix `1.0f32`. Integer suffixes attach to INT tokens, including hex/octal/binary (`0xffu8`, `0b1010u8`); a hex literal never takes a float suffix, so `0x1f32` is simply the hex number `0x1f32` (no suffix) and there is no ambiguity. A leading `-` is the unary operator, not part of the literal (so `-128i8` is `-(128i8)`; the checker special-cases the minimum value).

**Typing rules** (the "explicit numeric types" decision made light to write):
1. A suffix fixes the type: `42u8`, `1.5f32`, `7i64`. `1u8` is a `u8` constant, range-checked at compile time (`OXS-E0102`).
2. An unsuffixed integer literal takes the type its context demands if the value fits (`let x: u8 = 200`, `f(3)` where the parameter is `i64`, `a + 1` where `a: u16`). If the context demands a float type, an integer literal is accepted when it is exactly representable (`let x: f64 = 1`). With no context the default is **`i32`** (and `OXS-E0102` if it does not fit).
3. An unsuffixed float literal takes `f32` or `f64` from context, default **`f64`**. A float literal never adapts to an integer type.
4. There is no `number`. Arithmetic never mixes numeric types: `a + b` and `a < b` need equal types; use `as`. The only implicit conversion between numeric types is the lossless widening of a whole value at an assignment, a call argument or a `return` (section 6 row 21).

### 1.2 Strings and template literals

```
STRING   = '"' { CHAR | ESCAPE } '"' | "'" { CHAR | ESCAPE } "'" ;   (* no raw newline *)
ESCAPE   = "\" ( "n" | "r" | "t" | "0" | "\" | '"' | "'" | "`" | "$" | "x" HEX HEX | "u{" HEX{1,6} "}" ) ;
TEMPLATE = "`" { CHAR | ESCAPE | "${" Expr "}" } "`" ;               (* newlines allowed *)
```

`\xHH` must be ASCII (`<= 0x7F`); `\u{...}` must be a Unicode scalar value (no surrogates). A `string` is UTF-8, immutable, with byte length; there is no O(1) code-point indexing (library: `bytes()`, `chars()`). A template literal is sugar for string concatenation with `toString`-style formatting of each interpolation (numbers, bool, string; other types need an explicit conversion). **Number text.** The text is the **shortest decimal that parses back to the same bits of the value's own type** (Rust's `{:?}` with a trailing `.0` removed): positional notation when the magnitude is in `[1e-4, 1e16)` or the value is zero, otherwise scientific `<mantissa>e<exp>` (mantissa with at most one leading digit and a `.` only if more digits follow; exponent in plain decimal, no `+`, no padding: `1e21`, `1.5e-7`, `5e-324`); an integral value has no `.0` (`3.0` -> `"3"`, `1e15` -> `"1000000000000000"`, `1e16` -> `"1e16"`); `-0.0` -> `"-0"`; `"NaN"`; `"Infinity"` and `"-Infinity"`. `${f}` and `f.toString()` are the same text, on every target (the formatting lives in the linked runtime, so `device`, `web`, `server` and the playground run the same code; the w2c2 native build links the same module and is compared against wasmi by the native differential test whenever its toolchain is installed). An `f32` is formatted as an `f32` (`0.1f32` -> `"0.1"`, not the widened `"0.10000000149011612"`). It is not fixed-point: use `toFixed` from `std/string` for a fixed number of fractional digits (`toFixed(212.0, 1)` -> `"212.0"`). Integers print in decimal without padding (`-5`, `255`), `bool` as `true` / `false`. (Exact table: `abi.md` 3.1.)

### 1.3 Operators and punctuation

```
{ } ( ) [ ] ; , . : ? ?. ?? @ @@ => 
+ - * / %   +% -% *%   +| -| *|   & | ^ ~ << >>   ! && ||
=== !==   < <= > >=   = += -= *= /= %= +%= -%= *%= +|= -|= *|= &= |= ^= <<= >>=   ++ --
```

`+% -% *%` wrap, `+| -| *|` saturate (Zig spelling); plain `+ - *` trap on overflow. `==` and `!=` are *not* tokens of the language: writing them is `OXS-E0005` with the fix "use `===`". `>>>` does not exist (`>>` is arithmetic on signed and logical on unsigned types).

### 1.4 Semicolons

Semicolons are **mandatory** statement terminators (no automatic semicolon insertion). A statement that ends with a block (`if`, `while`, `for`, `switch`, function/struct declarations) needs none. Missing `;` is `OXS-E0004` with an insert-here fix. The formatter inserts them.

### 1.5 The one whitespace-sensitive rule: `?`

`?` has three jobs: ternary `a ? b : c`, the try operator `f()?`, and optional chaining `a?.b`.
* `?.` followed by an identifier, `[` or `(` is **always** optional chaining, whatever precedes it: `foo()?.bar`, `foo() ?.bar`, and a continuation after a line break (`foo()` newline `  ?.bar`) all mean optional chaining (a line break before `?.` does not end the expression). `?.` followed by a digit is `?` then the literal `.5` (`a ?.5 : 1` is a ternary).
* Otherwise a lone `?` **preceded by whitespace or a line break** is the ternary operator.
* A lone `?` **not preceded by whitespace** (`f()?`, `x?;`) is the try operator.

`f() ? a : b`, `f()?` and `a ?.b` are therefore unambiguous for the lexer, and this is the **only** whitespace-sensitive rule in the language (casts, operators and literals never depend on spacing). The formatter canonicalises (`a ? b : c`, `f()?`). A `?` after whitespace with no matching `:` is `OXS-E0006`. (Precedent: Swift's whitespace rules for operators.) *Owner: see decision 1 in section 7.*

Consequence: `f()?.x` is optional chaining on the value of `f()`. To propagate the error first and then access, write `(f()?).x`; applying `?.` to a `Result` is `OXS-E0106` with that fix.

---

## 2. Modules and declarations

```
Module     = { InnerAttr ";" } { Item } EOF ;
InnerAttr  = "@@" Ident [ AttrArgs ] ;                       (* applies to the whole module *)
Item       = { DocComment } { Attribute } [ "export" ] ItemBody ;
ItemBody   = ImportDecl | VarDecl ";" | FnDecl | RecordDecl | InterfaceDecl
           | EnumDecl | TypeAlias | LawDecl ;
```

`export` is not allowed on `import`. There is no `export default`, no re-export, no `declare`, no namespaces and no declaration merging (modules only).

### 2.1 Imports

```
ImportDecl   = "import" ImportClause "from" STRING ";" ;
ImportClause = "{" ImportSpec { "," ImportSpec } [ "," ] "}" | "*" "as" Ident ;
ImportSpec   = Ident [ "as" Ident ] ;
```

The source string is one of: a relative path (`"./geometry"`, resolved against the importing file, extension `.oxs` implied), a package name (`"std/math"`, resolved through the manifest), or a **host module** `"host:name"` (a capability interface declared by the host IDL, see `abi.md`; for example `import { Log } from "host:log";` brings the *type* `Log`, never an ambient value). A fourth form, `"rust:<crate>"`, is reserved for **Rust libraries linked into the program** (section 2.7). Cyclic imports are an error in the MVP.

**Entry point and capabilities.** A program receives its capabilities as parameters of an exported function named **`main`**: every parameter of `main` has a host-interface type (an imported `host:` type such as `Log`), no other parameter kinds are allowed, and the return type is `void`. The compiler writes one `needs` line per `main` parameter into the manifest, in parameter order; the host passes the matching capability handles, in that order, to `oxi_init` (see `abi.md` 3.1), and `oxi_init` runs the module-level initialisers and then calls `main`. A module without `main` simply needs no capabilities. `main` is host-called through `oxi_init` and needs no `@host`. Capability values cannot be created inside the program, can be stored in variables, struct fields and closures, and can be passed to functions; code that is not handed one cannot use it (no ambient authority).
```ts
import { Log } from "host:log";
import { State } from "host:state";
export function main(log: Log, state: State): void {
  log.write(2, "started");
}
```

**Module export versus host export.** `export` means module visibility only, exactly as in TypeScript, in every module including the entry module; it has no ABI restriction (any parameter and result types, generics included). A function the *host* calls is marked `@host` and must be exported from the entry module: `@host export function step(dt: f64): void`. Only `main`, the `@host` functions and the compiler-generated exports (`abi.md` 3.1) become Wasm exports; every other function is an ordinary internal function that is compiled only if reachable. A `@host` signature must fit ABI 1.0 (`OXS-E0121`): parameters are numbers, `bool`, enums, `string` or `u8[]` (at most one `string`/`u8[]`), the result is a number, `bool`, enum or `void`. `@host` on a function that is not exported, nested, generic, a method, in a module other than the entry module, or on `main` is `OXS-E0121`.

### 2.2 Variables

```
VarDecl = ( "let" | "const" ) Pattern [ ":" Type ] [ "=" Expr ] ;
Pattern = Ident | "_" | "{" PatField { "," PatField } [ "," ] "}" ;
PatField = Ident [ ":" Pattern ] ;                           (* struct destructuring *)
```

`const` is an immutable binding and requires an initialiser; `let` is mutable and, without an initialiser, requires a type annotation and definite assignment (checked). `var` does not exist. Module-level `let` is module-local state: it resets on hot reload (state that must survive lives in the host's state capability). Array destructuring `[a, b]` is reserved.

### 2.3 Functions

```
FnDecl     = [ "rust" | "kernel" | "async" ] "function" Ident [ TypeParams ] "(" [ Params ] ")"
             [ ":" Type ] { Contract } ( Block | RustBlock ) ;                 (* "kernel", Contract: reserved; "async": section 3.5 *)
Params     = Param { "," Param } [ "," ] ;
Param      = [ "inout" ] Ident [ ":" Type ] [ "=" Expr ] ;      (* "inout" reserved; type required in declarations *)
TypeParams = "<" TypeParam { "," TypeParam } [ "," ] ">" ;
TypeParam  = Ident [ "extends" Type ] ;
Contract   = ( "requires" | "ensures" ) Expr ;                  (* reserved *)
```

* `export` carries no ABI limit; only `@host` functions must fit ABI 1.0 (2.1).
* Exported function signatures need explicit parameter and return types (local inference stops at module boundaries); a missing return type on a non-exported function is inferred from the body (the `void` default when no `return` carries a value).
* Default parameter values are evaluated at each call that omits the argument and must not reference other parameters.
* No rest parameters, no overloads, no `arguments`, no `this` rebinding.
* Closures: arrow functions capture variables by reference to a shared cell when the variable is mutated after capture and by value otherwise (compiler decision, not observable).

```
ArrowFn    = ( Ident | "(" [ Params ] ")" [ ":" Type ] ) "=>" ( Expr | Block ) ;
```

### 2.4 Structs, classes, interfaces

```
RecordDecl = ( "struct" | "class" ) Ident [ TypeParams ] [ "implements" TypeList ] "{" { Member } "}" ;
Member     = { DocComment } { Attribute } ( FieldDecl | MethodDecl | CtorDecl ) ;
FieldDecl  = { "private" | "readonly" | "static" } Ident ":" Type [ "=" Expr ] ( ";" | "," ) ;   (* the last terminator may be omitted *)
MethodDecl = { "private" | "static" | "mutating" } Ident [ TypeParams ] "(" [ Params ] ")"
             [ ":" Type ] Block ;
CtorDecl   = "constructor" "(" [ Params ] ")" Block ;            (* classes only *)

InterfaceDecl = "interface" Ident [ TypeParams ] [ "extends" TypeList ] "{" { MethodSig } "}" ;
MethodSig     = Ident [ TypeParams ] "(" [ Params ] ")" [ ":" Type ] ";" ;
TypeList      = Type { "," Type } ;
```

* **`struct`**: a *value type*. Assignment and argument passing have value semantics (copy-on-write under the hood); a struct has no identity and no `null` unless the type says `| null`. Created with an object literal whose type comes from context (`const p: Point = { x: 1.0, y: 2.0 }`) or by a function. Methods that assign to `this` fields must be declared `mutating`. Declaring `implements Eq` (or `Hash` / `HashEq<T>`) opts the struct into structural `===`/`!==` and compiler-derived `equals`/`hash` (generated field-by-field if not written by hand; float fields allow `Eq` with IEEE `===` semantics and refuse derived `Hash` with `OXS-E0129`).
* **`class`**: a *reference type* (reference counted, identity, `===` compares identity even if the class defines `equals` by hand). Created with `new Counter(0)`; fields are initialised by field initialisers and the constructor; all fields must be definitely assigned. No inheritance (`extends` on a class is `OXS-E0900`; use interfaces and composition).
* **Interfaces are structural for satisfaction, nominal for opt-in derivation:** a struct or class satisfies an interface if it has the required methods with matching signatures; `implements` is verified by the checker and, for `Eq`/`Hash`/`HashEq` on `struct` and discriminated `union` declarations, opts into compiler-derived `equals`/`hash` and structural `===`/`!==`. A struct that writes `equals` by hand and implements `Hash` or `HashEq` must write `hash()` by hand too (a derived `hash` covers every field and would disagree with an `equals` that ignores some; `OXS-E0117`). Generic containers that derive `Eq` or `HashEq` require the corresponding bound on used type parameters (for example `struct Box<T extends Eq> implements Eq`). In the MVP checker, interfaces are usable as **generic bounds** (`<T extends Shape>`, monomorphised); using an interface as a value type (dynamic dispatch) is parsed but gated until a later slice (the AST needs nothing new).
* No getters/setters, no parameter properties, no `abstract`, no decorators (`@name` is the attribute syntax of section 4).

### 2.5 Enums and unions

```
EnumDecl  = "enum" Ident [ ":" Type ] "{" EnumVar { "," EnumVar } [ "," ] "}" ;
EnumVar   = Ident [ "=" Expr ] ;                                   (* constant integer expression *)
TypeAlias = "type" Ident [ TypeParams ] [ "implements" TypeList ] "=" Type ";" ;   (* "implements" on discriminated unions only *)
```

* **`enum`** is the C-like integer enumeration (default underlying `i32`, `enum Color: u8 { ... }`); members are `Color.Red`. It is not a sum type.
* **Sum types are TypeScript's discriminated unions**, spelled exactly as in TypeScript:
  ```ts
  type Shape =
    | { kind: "circle"; r: f64 }
    | { kind: "rect"; w: f64; h: f64 };
  ```
  Rules: every member is an object type (or a named struct type); all members share one **discriminant** field whose type is a distinct *literal type* (string, integer or bool literal) per member; the compiler lowers the union to a tagged heap object (see `abi.md`). Members get compiler names (`Shape#circle`) and can also be written as named aliases (`type Circle = { kind: "circle"; r: f64 }; type Shape = Circle | Rect;`). Narrowing: `switch (s.kind)`, `if (s.kind === "circle")`.
  **The discriminant is not stored data.** `kind` is derived from the union tag (the variant index in the ABI, `abi.md` 2.3): a union object holds the tag and the *other* fields only. Reading `s.kind` yields the literal of the variant the tag selects (as a `string`/integer/`bool` value; a table lookup or comparison chain generated by the compiler), `s.kind` is read-only, and an object literal `{ kind: "circle", r: 1 }` selects the variant (it sets the tag, stores `r`). Consequently `kind` never appears in a struct layout and a union member without other fields costs only the tag.
* `T | null` is the only other union form in the MVP (one absence value). `string | number` style unions are not supported (`OXS-E0100` suggests a discriminated union).
* **`Result<T, E>`** is not special syntax; it is the standard-library union
  ```ts
  type Result<T, E> = { kind: "ok"; value: T } | { kind: "err"; error: E };
  function Ok<T, E>(value: T): Result<T, E> { return { kind: "ok", value }; }
  function Err<T, E>(error: E): Result<T, E> { return { kind: "err", error }; }
  ```
  with one language hook: the postfix `?` (section 3.3).

### 2.6 Laws

```
LawDecl  = "law" Ident [ TypeParams ] "(" [ Params ] ")" [ "when" Expr ] LawBlock ;
LawBlock = "{" { Stmt } Expr "}" ;                                 (* the tail expression has no ";" *)
```

A law is a declaration of a property the program must satisfy; the body's tail expression is a `bool`. `when` restricts the inputs (a precondition: counterexamples must satisfy it). Laws are checked at three levels (tested in dev builds via `oxi test`, solver-proven under the `safety` profile, hand/AI proofs only when the solver fails) described in [../roadmap/oxiscript.md](../roadmap/oxiscript.md#d-11) (decision `D-11`); the *syntax* is the same at every level. `oxi test [paths] [--seed N] [--cases N] [--fuel N] [--json]` generates deterministic inputs by parameter type (with boundary values, UTF-8 strings, enums, structs, unions, and arrays), shrinks counterexamples on failure (`OXS-L0001`), and prints the seed to reproduce. Law bodies may call any pure function; they may not use host capabilities, module-level `let` state, mutate arrays or objects, or call function values that come from module state, fields or elements (`OXS-E0125`); a function reference passed to a callback is judged by the effects of that function. `law` is a contextual keyword: it starts an item only when followed by `Ident` and `(` or `<`.
```ts
law sorted_stays_sorted(xs: i32[]) {
  isSorted(sort(xs))
}
law add_commutes(a: i32, b: i32) when a > -1000 && b > -1000 { add(a, b) === add(b, a) }
```
The block is the only place a block ends in an expression; everywhere else a final expression without `;` is `OXS-E0004`.

### 2.7 Rust libraries (linked crates): a deliberate trade-off

Status: rule of the language from 2026-11-25 (owner decision). Slice 1–3b of 8.N ship `oxi-bindgen` (`#[oxi::module]`, `#[oxi::export]`) generating Wasm bindings and `.oxs` shims for **16 bundled modules**: `rust:miniz` / `rust:miniz_oxide`, `rust:regex` (incl. `CompiledRegex`), `rust:json`, `rust:serde_json` (`JsonValue`), `rust:jiff` (bundled tzdb, zero OS calls), `rust:image` (PNG/JPEG/GIF/BMP), `rust:glam`, `rust:unicode_segmentation`, `rust:semver`, `rust:base64`, `rust:hex`, `rust:sha2`, `rust:crc32fast`, `rust:url`, and `rust:oxi_algo`, including handle classes with `deinit`, callbacks bounded by `&Oxi<'a>` / `&mut Oxi<'a>`, value structs, and generics (`docs/stages/8.N/implementation-slice3-bindgen.md`).

A program may use a Rust library through `import { Regex } from "rust:regex";`. The crate, compiled for `wasm32-unknown-unknown`, and a binding generated by `oxi-bindgen` are **statically linked into the program's own Wasm module**: one module, one linear memory, one allocator (Rust's global allocator is `oxi_alloc`), and callbacks from Rust into OxiScript closures are ordinary calls. This is the main way to get a working library before it has been ported to OxiScript; ports replace linked crates over time.

What a linked crate keeps and what it gives up. Using one is always the programmer's informed choice, never silent:

| Property | OxiScript code | Linked Rust crate |
|---|---|---|
| Host safety (sandbox, fuel, capabilities only) | yes | **yes**: the crate is inside the same sandbox, metered by the same fuel, and reaches the host only through capabilities |
| Memory safety *of the program itself* | yes (checked types, RC, verifier) | **only as good as the crate**: Rust can be written with `unsafe`, and a bug there can corrupt this program's heap (never the host) |
| Effects, laws, placement report, bug shapes (8.T, 8.S4) | yes | **no**: these analyses run on OxiScript code only; the crate's effects are what its binding declares |
| Determinism (canonical NaN, fixed iteration order) | yes (`ir.md` section 6) | **not guaranteed**: NaN bits inside the crate are not canonicalised; the toolchain fixes hash seeds, everything else is the crate's behaviour |
| Size | small | adds the crate's code (often tens to hundreds of KB): a consequence of the choice, not an error |
| Failure | trap with a reason | a Rust panic is `abort` on wasm32 = a trap of the instance |
| Borrows across callbacks | n/a | enforced by the Rust compiler in the binding: borrowing program data needs `&Oxi<'a>`, calling back into OxiScript needs `&mut Oxi<'a>`, so no Rust borrow survives a callback |

**Conscious opt-in (slice 2, reason code `OXS-E0412`).** A `rust:` import or inline `rust function` is refused unless the caller explicitly enabled it: `[rust] crates = ["regex", "./crates/name"]` / `[rust] inline = true` in `oxi.toml` (a project), `@rust("regex", "inline")` on `main` (a single file under `oxi`; in a project the attribute is ignored), `rust="regex"` on a page's `<script lang="oxs">` (OxiUI; the server prints the trust-model notice for the page, and the operator may forbid linked crates server-wide with `OXITERM_FORBID_RUST_CRATES`). The playground refuses every `rust:` import unless its operator config allows it, and refuses inline `rust function` blocks (`OXS-E0413`, no `rustc` in the browser). The decision belongs to the caller and never to a Cargo feature: the refusal names the crates and the trust model. Names are compared exactly (no wildcard, no prefix). **Crates with `unsafe`.** The build report says per linked crate whether it (or a crate of its graph) uses `unsafe`, and how that was decided (a token walk, not a probe build). A local crate with `unsafe` is "capsule by default" ([8.Capsule](../roadmap/oxiscript.md#s-8-capsule)); capsules do not exist yet, so linking it into the module needs the explicit choice `[rust] allow_unsafe_link = ["./crates/name"]` (or `oxi --allow-unsafe-link ./crates/name`), with the warning `OXS-W0433`, and is otherwise refused with `OXS-E0436`. The bundled crates are vetted: they link as before and the report still names their `unsafe`.

**Own Rust code (slice 3a, `OXS-E0413` / `OXS-E0414`).** Two ways to write custom Rust code for `oxi`:
* *Local crates (`import { f } from "rust:./crates/<name>"`):* a Cargo library (`src/lib.rs` with committed `Cargo.lock`) inside a relative `./` subdirectory of the project root (no `..`, no symlinks leaving the project), compiled offline and locked to `wasm32-unknown-unknown` and linked like bundled crates (`oxi new <name> --template rust-crate`). Exposed `pub fn` items and boundary types are restricted to numbers (`i8..i64`, `u8..u64`, `f32`, `f64`), `bool`, `&str`/`String`, `&[u8]`/`Vec<u8>`, `()`, and `Result<T, String>`; unsupported exports (`OXS-E0413`) and `rustc` errors mapped back to `.rs` lines or offline lock/cache mismatches against the embedded bridge lockfile (`OXS-E0414`) fail cleanly.
* *Inline `rust function` blocks (`[export] rust function hash(s: string): u64 { ... }`):* top-level syntax sugar compiled into an isolated `#![forbid(unsafe_code)]` crate restricted to `core`/`std` plus crates already opted into; `rustc` errors map back to `.oxs` lines (`OXS-E0414`). Note that `rust` bodies follow Rust syntax rather than OxiScript (e.g. `==` instead of `===`, implicit tail expressions without `;`, no OxiScript numeric coercion); both `[rust] inline = true` and `"inline"` in `[rust] crates` opt in.

**The toolchain tells the user, every build.** Preparing a program that links crates prints a notice listing each crate (and its dependencies) with version, whether it contains `unsafe` code, and which rows of the table above it drops; the placement report carries the same list. A profile may forbid linked crates or crates with `unsafe`.

**Getting a crate.** Only crates that build for `wasm32-unknown-unknown` can be linked (no files, threads, sockets or OS clocks; those are capabilities). The documentation shows how to build any such crate yourself, and a set of ready-made, prebuilt bindings for common libraries is shipped (needed in the browser and on devices, where no `rustc` is available).

**Native libraries outside the sandbox** (`native` in the manifest) exist only for what cannot run in Wasm at all (operating-system services); they are chosen by the host operator, never by a script.

C and C++ libraries follow the same route (compiled to Wasm and linked, C++ exceptions disabled).

---

## 3. Types, statements, expressions

### 3.1 Type syntax

```
Type        = FnType | UnionType ;
FnType      = "(" [ FnTypeParam { "," FnTypeParam } ] ")" "=>" Type ;
FnTypeParam = Ident ":" Type ;
UnionType   = [ "|" ] ArrayType { "|" ArrayType } ;
ArrayType   = PrimaryType { "[" "]" } ;
PrimaryType = TypePath [ "<" TypeList ">" ] | LiteralType | "null" | ObjectType | "(" Type ")" ;
TypePath    = Ident { "." Ident } ;
LiteralType = STRING | INT | "true" | "false" ;                    (* discriminants only *)
ObjectType  = "{" [ FieldSig { ( ";" | "," ) FieldSig } [ ";" | "," ] ] "}" ;
FieldSig    = [ "readonly" ] Ident ":" Type ;
```
`T[]` and `Array<T>` are the same type. Anonymous object types are only legal as union members and alias right-hand sides (each becomes a named struct); there are no structural object types elsewhere. Reserved: tuples `[A, B]`, fixed arrays `[T; N]`, `dyn Interface`.

### 3.2 Statements

```
Stmt      = { Attribute } StmtBody ;
StmtBody  = VarDecl ";" | ExprStmt | IfStmt | WhileStmt | DoWhileStmt | ForStmt | ForOfStmt
          | SwitchStmt | "return" [ Expr ] ";" | "break" [ Ident ] ";" | "continue" [ Ident ] ";"
          | Block | Ident ":" Stmt | Item | ";" ;
Block     = "{" { Stmt } "}" ;
ExprStmt  = Expr ";" ;                                             (* assignment, call, ++/--, new, ... *)
IfStmt    = "if" "(" Expr ")" Stmt [ "else" Stmt ] ;
WhileStmt = "while" "(" Expr ")" Stmt ;
DoWhileStmt = "do" Stmt "while" "(" Expr ")" ";" ;
ForStmt   = "for" "(" ( VarDecl | [ Expr ] ) ";" [ Expr ] ";" [ Expr ] ")" Stmt ;
ForOfStmt = "for" "(" ( "const" | "let" ) Pattern "of" Expr ")" Stmt ;
SwitchStmt = "switch" "(" Expr ")" "{" { CaseClause } "}" ;
CaseClause = CaseLabel { CaseLabel } { Stmt } ;
CaseLabel  = "case" Expr { "," Expr } ":" | "default" ":" ;
```
* `ForOfStmt` iterates arrays and `range(a, b)`; the loop variable is a fresh binding per iteration. A C-style `for (let i = ...; ...; ...)` follows TypeScript/JavaScript (`CreatePerIterationEnvironment`): every iteration has its own binding of each `let` declared in the initialiser; the binding of the next iteration starts from the value of the previous one **before** the update expression runs, so a closure created in iteration *n* sees the value that iteration *n* left behind (`for (let i = 0; i < 3; i++) fs.push(() => i)` yields `0, 1, 2`), and a closure that assigns the variable changes only its own iteration's binding (and what the next iteration starts from, if it runs before the next iteration begins). `for (const k in obj)` does not exist.
* An expression statement must have an effect: a bare `a + b;` is a warning (`OXS-W0004`); `i++` and `--i` are valid only as expression statements and `for` updates (they yield no value).
* **No fall-through.** Control never runs from one case clause into the next; a clause ends at the next `case`/`default`/`}`. `break` exits the switch early and is never required. Several labels stack on one clause (`case "a": case "b": ...` or `case "a", "b":`), which replaces TypeScript's empty-case fall-through idiom. A `default` may share a clause with other labels.
* **Termination analysis:** an exhaustive `switch` in which every clause ends in `return`/`break`-free terminating control flow (all clauses return, trap or `continue`) terminates the enclosing function body, so `area` below needs no final `return`; a function whose return type is not `void` must return on every path (`OXS-E0114`).
* **Exhaustiveness:** a `switch` over an `enum`, a discriminated union (`switch (s.kind)`), a `bool` or a `T | null` must cover every possibility or have `default`; otherwise `OXS-E0101` lists the missing cases. Cases narrow the scrutinee's owner (`s.r` is available under `case "circle":`).
* Attributes before a statement attach to it (`@expect(simd) for (...) ...`). Reserved: `parallel for`, `arena { }`, `trusted { }`.

### 3.3 Expressions

```
Expr       = Assign ;
Assign     = Cond [ AssignOp Assign ] ;                            (* target must be a place *)
AssignOp   = "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "+%=" | "-%=" | "*%=" | "+|=" | "-|=" | "*|="
           | "&=" | "|=" | "^=" | "<<=" | ">>=" ;
Cond       = Coalesce [ "?" Expr ":" Cond ] ;                      (* "?" preceded by whitespace, 1.5 *)
Coalesce   = Or { "??" Or } ;                                      (* mixing with || or && needs parentheses *)
Or         = And { "||" And } ;
And        = BitOr { "&&" BitOr } ;
BitOr      = BitXor { "|" BitXor } ;
BitXor     = BitAnd { "^" BitAnd } ;
BitAnd     = Equality { "&" Equality } ;
Equality   = Relational { ( "===" | "!==" ) Relational } ;
Relational = Shift { ( ( "<" | "<=" | ">" | ">=" ) Shift | "as" CastType ) } ;   (* "as" sits at this level, as in TS *)
CastType   = ArrayType ;                                            (* a non-union type; a union needs parentheses: x as (A | B) *)
Shift      = Additive { ( "<<" | ">>" ) Additive } ;
Additive   = Multiplicative { ( "+" | "-" | "+%" | "-%" | "+|" | "-|" ) Multiplicative } ;
Multiplicative = Unary { ( "*" | "/" | "%" | "*%" | "*|" ) Unary } ;
Unary      = ( "-" | "!" | "~" | "++" | "--" ) Unary | Postfix ;
Postfix    = Primary { "." Ident | "?." Ident | "[" Expr "]" | "?." "[" Expr "]"
                     | [ "<" TypeList ">" ] "(" [ Args ] ")" | "?." "(" [ Args ] ")"
                     | "?" (* try *) | "++" | "--" } ;
Args       = Expr { "," Expr } [ "," ] ;
Primary    = Literal | Ident | "this" | "(" Expr ")" | ArrayLit | ObjectLit | TEMPLATE
           | ArrowFn | "new" Type "(" [ Args ] ")" | SwitchExpr ;
ArrayLit   = "[" [ Expr { "," Expr } [ "," ] ] "]" ;
ObjectLit  = "{" [ ObjField { "," ObjField } [ "," ] ] "}" ;
ObjField   = Ident [ ":" Expr ] ;                                  (* shorthand { x } *)
SwitchExpr = "switch" "(" Expr ")" "{" Arm { Arm } "}" ;
Arm        = ( "case" Expr { "," Expr } | "default" ) ":" Expr [ "," ] ;   (* arms use ":" never an arrow; the last "," is optional *)
```
**Precedence and associativity are exactly TypeScript's** (including `as`, which sits at the relational level, so `a * b as T` is `(a * b) as T`). Loosest to tightest: assignment (right), `?:` (right), `??`, `||`, `&&`, `|`, `^`, `&`, `=== !==`, `< <= > >= as`, `<< >>`, `+ - +% -% +| -|`, `* / % *% *|`, prefix `- ! ~ ++ --`, postfix. All binary levels are left-associative; relational operators are non-associative.

**Must-parenthesise rules (syntax errors, never silently reinterpreted).** Where TypeScript/JavaScript parses an expression legally but it is a well-known trap, OxiScript keeps TS's parse tree for the parenthesised form and **rejects the unparenthesised mix**, so a TS developer never gets a different meaning, only an error with a fix-it that inserts the parentheses:
| Mix (direct operands, no parentheses) | Example | Code |
|---|---|---|
| bitwise `&` `\|` `^` with a comparison or equality operator | `a & b === c`, `x \| y < z` | `OXS-E0007` |
| shift `<<` `>>` with `+ - +% -% +\| -\|` | `a << b + c`, `x + y >> 1` | `OXS-E0008` |
| `??` with `\|\|` or `&&` | `a ?? b \|\| c` | `OXS-E0009` |
| chained relational / equality | `a < b < c`, `a === b === c` | `OXS-E0001` |
| `as` followed by `\|` | `x as u8 \| 1` | `OXS-E0010` |
| `&` `\|` `^` mixed with each other | `a & b \| c` | `OXS-E0007` |
Rationale: the first two are the classic JS precedence surprises (`x & 1 === 0` means `x & (1 === 0)`), and the third is already required by TS. An error keeps the TS reading available (add the parentheses you meant) while making a wrong guess impossible. Parenthesised operands are exempt, as is the same operator repeated (`a & b & c`, `a + b + c`). The formatter never removes parentheses required by these rules.

* **Casts:** `x as T` converts numerics losslessly or traps if the value is out of range (float to int also traps on NaN). There is no assertion-style cast: `x as T` never lies about a type. Spellings that glue a sign onto the keyword (the wrapping, saturating and downcast variants) would differ from `as` followed by an operator only by whitespace, so those conversions are **ordinary generic method calls**, not syntax: `x.wrapping<u8>()` (two's complement truncation), `x.saturating<u8>()` (clamp; NaN gives 0) and `x.downcast<Circle>()` (checked reference downcast, yields `Circle | null`). They are lang-item methods of the standard library, readable by any TS developer, parse with the generic-call rule of 3.4, and give the checker/IR a name to hang the `conv.wrap`/`conv.sat` semantics on. `as` takes a non-union type; see 3.4 rule 8 for `x as u8 | 1`.
* **Equality `===`/`!==`** is defined for numbers (IEEE for floats: `NaN !== NaN`, `-0.0 === 0.0`), `bool`, `string` (by value), enums, `null` comparisons, **classes by identity** (`===` compares references, as in JavaScript; classes may still define `equals` by hand), and **structs and discriminated unions that opt in with `implements Eq`** (or `HashEq<T>` from the prelude / `std/collections`: `===` and `!==` mean "same contents", calling the user-written `equals` or compiler-derived field-by-field comparison). Float fields are allowed in derived `Eq` with IEEE semantics (`NaN !== NaN`, `-0.0 === 0.0`), while derived `Hash` (`implements Hash` / `HashEq`) refuses float fields with `OXS-E0129` so `NaN` can never break a `Map` or `Set`. On any other `struct` or union, or on an array or a closure, `===`/`!==` is a compile error (`OXS-E0110`), with a fix adding `implements Eq` for structs/unions or suggesting `equals(a, b)` from `"std/array"` for arrays. A local variable declared `T | null` and narrowed to `null` may be compared with a plain `T` (`x === y`): the result is the constant `false` (`!==`: `true`), `y` is still evaluated; the declared types must have been comparable (`i32 | null` against `i64` stays `OXS-E0110`), and the literal `null` or a narrowed field path (`s.f`) against a non-null value stays an error.
* **Try operator `e?`:** `e` must have type `Result<T, E>` and the enclosing function must return `Result<_, E>` (the same `E` in the MVP): `e?` evaluates to the `value` if `ok`, otherwise returns the `err` from the function. Otherwise `OXS-E0104`.
* **Optional chaining and null:** `a?.b` is `null` when `a` is `null`, else `a.b`; `a ?? b` supplies a default. There is no `undefined`, no postfix `!` assertion and no `?.` on non-nullable types (`OXS-E0127`).
* **Object literals** `{ ... }` get their struct type from context (declared type, parameter type, return type, union expectation); with no context it is `OXS-E0103`. A `{` at the start of a statement is always a block; to start an expression statement with an object literal, parenthesise it. After `=>` a `{` is a block body; return an object literal as `=> ({ x: 1 })`.
* **`SwitchExpr` versus `SwitchStmt`:** position decides. A `switch` at statement start is the statement form; a `switch` anywhere an expression is expected (right of `=`, after `return`, as an argument, as an arrow body, ...) is an expression and every arm is `case a, b: expr,` or `default: expr,` with exactly one expression (to use a `switch` expression as an expression statement, parenthesise it). Arms deliberately use `:` and never `=>`: a label such as `case x => v` can therefore never be mistaken for an arrow function, and `case x => v` is **not an arrow function** here, it is a syntax error (`OXS-E0001`, fix: use `:`). A label that itself contains a top-level `?:` must be parenthesised (`case (a ? b : c):`). A `switch` expression must be exhaustive.
```ts
const name = switch (c) { case Color.Red: "red", case Color.Green, Color.Blue: "cool", };
```
* **`this`** is only valid in methods and constructors; it never rebinds.

### 3.4 Disambiguation rules for the parser (8.P)

1. **Generic call versus comparison (TypeScript's rule, restricted to calls):** after an expression, `<` begins type arguments iff a speculative parse of `"<" TypeList ">"` succeeds **and** the token after the closing `>` is `(`; otherwise `<` is the relational operator and the parser rewinds. This is what TypeScript does for calls (TS additionally allows tagged templates and instantiation expressions, which OxiScript lacks). Consequences, identical to TypeScript: `f<i32>(x)` is a generic call; `a < b > (c)` **is** the generic call `a<b>(c)`; `f(a < b, c > (d))` is a call with **one** argument, the generic call `a<b, c>(d)`. To compare, parenthesise: `(a < b) > c`, `f((a < b), (c > d))`. The formatter adds such parentheses when it would otherwise change the reading.
2. **Arrow function versus parenthesised expression:** at `(`, scan to the matching `)`; it is an arrow function iff the next token is `=>`, or `:` followed by a type and then `=>`. `Ident =>` is an arrow function with one parameter. **Inside the true branch of a ternary** (`c ? ( ... ) : T => body ...`) the second form is ambiguous with the ternary's own `:`; the rule is TypeScript's: `(...) : T => body` is an arrow function with a return type only if, after its body, the next token is `:` (the else separator); otherwise the `(...)` is a parenthesised expression, the `:` belongs to the ternary and `T => body` is the else branch. So `x ? (y) : z => w` is a ternary whose else branch is the arrow function `z => w`, and `x ? (y): T => y : z` is a ternary whose true branch is an arrow function.
3. **Block versus object literal:** `{` at the start of a statement is a block; `{` where an expression is expected is an object literal; `=> {` is a block body.
4. **`?`:** lexical rule of section 1.5; `?.` followed by an identifier, `[` or `(` is always optional chaining (also after whitespace or a line break).
5. **Switch:** position decides (3.3): at statement start the statement form (`case a: stmts`), elsewhere the expression form (`case a: expr,`). Statement-form clauses may stack labels (`case a: case b: stmts`) and contain statements; expression-form arms contain exactly one expression and end in `,`. Neither form uses `=>`.
6. **`type` and `law`** start an item only when followed by an identifier and `=`/`<` (`type`) or `(`/`<` (`law`); otherwise they are identifiers.
7. **`>>`** (and likewise `>=` and `>>=`) are split while parsing type arguments: after a type argument list the leading `>` is consumed and the rest becomes the next token (`Array<Array<i32>>` splits `>>`; `let a: Array<i32>= x` splits `>=` into `>` and `=`; `let b: Array<Array<i32>>= x` splits `>>=`).
8. **`as`** takes a **non-union** type (`CastType = ArrayType`): after `x as u8`, a following `|` is not part of the type. TypeScript would read `x as u8 | 1` as a cast to the union `u8 | 1`, while C-family readers see `(x as u8) | 1`; since the two disagree, OxiScript rejects the unparenthesised form with `OXS-E0010` and offers both fixes: `(x as u8) | 1` and `x as (u8 | 1)`. Type arguments in `as` types close greedily (`a as Array<T> < b`).
9. **Must-parenthesise mixes** (section 3.3 table) are reported by the parser with `OXS-E0007`/`E0008`/`E0009` (chained comparisons `OXS-E0001`), each carrying a fix that inserts parentheses around the tighter-binding pair of TS's parse.

---

### 3.5 The async effect (stage 8.4, steps A2 and A3)

Specification: `docs/stages/8.4a/async-spec.md` (decisions AS-n). This section says what `oxi check` accepts; since step A3 such a program also compiles (frames and poll / cancel functions, spec section 7) and runs on wasmi and native. Limits of the first lowering: a `scope` / `tryScope` body must be an `async` arrow literal that is awaited directly; at most 1024 tasks per instance (`T_OOM`). A chain of `await`s of async callees (also async recursion) is not bounded by the Wasm stack: up to 64 awaited callees are polled inside one another, the next one is started as a scheduler task of its own that the awaiting frame waits for, so the chain length is limited by the task count (about 64 times 1022 levels) and ends in the scheduler's out-of-memory trap, never in a stack overflow. Past those 64 levels an `await` always suspends once (it cannot finish inside the same poll). Cancelling such a chain cancels it segment by segment: the defers of a very deep chain run in an order where an outer segment may finish before an inner one (within one segment, innermost first as always). A `select` arm polls its awaitable inside the poll and does not count toward that limit.

```
FnModifier   += "async" ;                       (* before "function", before a method or interface member name,
                                                   before an arrow's parameter list *)
FnType       += "async" "(" [ Params ] ")" "=>" Type ;
Unary        += "await" Unary ;                  (* "await e?" is "(await e)?"; "await (e?)" keeps the other reading *)
Member       += "." "spawn" ;                    (* the one reserved word allowed after "." *)
StmtBody     += DeferStmt | SelectStmt ;
DeferStmt     = "defer" Block ;
SelectStmt    = "select" "{" SelectArm { SelectArm } "}" ;     (* "select" is contextual: "select" "{" at the start of a statement *)
SelectArm     = "case" ( Ident | "_" ) "=" "await" Expr ":" { Stmt } ;
```

* **The effect is written and checked.** A function, method or arrow that contains `await` (or `select`) must be declared `async` (`OXS-E0800`, with a machine-applicable fix that inserts the keyword); an `async` body that never awaits is `OXS-W0800` (fix: remove `async`). Calling an `async` function evaluates its arguments and returns a `Pending<R>` without running the body; `await p` runs it to completion. An `async` function body returns `R`; its call has type `Pending<R>`; `async (P) => R` is the function type, and a sync function type never accepts an async function. An interface member may be `async`; a class satisfies it only with an `async` method of the same signature. `@host export async function f(...): void` is allowed (the result must be `void`, `OXS-E0801`); `export async function main(...)` is allowed.
* **`Pending<R>` and `Task<R>` are affine.** Each must be consumed exactly once on every path: `await` it, give a `Pending` to `s.spawn(p)`, `await` or `.cancel()` a `Task`, pass it on or return it (`OXS-E0802` when it is not, including a call of an `async` function whose result is dropped; `OXS-E0803` when it is used again). They cannot be stored in module state, fields or arrays, nor captured by a closure that is not `async` (`OXS-E0804`); an `async` closure that captures one takes ownership of it. A `Task` still live when an early `?` leaves its scope is not reported: leaving a scope cancels its unfinished children.
* **Scopes.** `await scope(async (s: Scope): R => { ... })` opens a scope; `s.spawn(p)` starts a child task (`Task<R>`) owned by `s`; the body may not return a `Task` or the `Scope` handle (`OXS-E0804`). `await tryScope(async (s: TryScope<E>): Result<T, E> => { ... })` is the fail-fast form: its children and its body must all fail with the same `E` (`OXS-E0808`). `scope` and `tryScope` are language-level names; a declaration of the same name in the program shadows them. `Pending`, `Task`, `Scope` and `TryScope` cannot be created with `new`.
* **`select`** waits for the first of several awaitables: every arm names one `Pending`/`Task` and binds its result (`_` discards it).
* **`defer { ... }`** runs when the **enclosing block** is left, on every way out of it: falling off its end, `return`, `?`, `break`, `continue`. Several defers of one block run last registered first, interleaved with the release of the block's locals in reverse declaration order; a `defer` in a loop body runs once per iteration. It works in ordinary functions, methods and closures too, not only in `async` ones. A `return v` evaluates `v` first, then runs the defers. A `defer` sees the current value of the locals it names (not a copy made when it was registered). In an `async` function a task that is cancelled while parked also runs the defers of every block that is still open, innermost first (a block already left has run its own). A `defer` inside the body of a `scope` / `tryScope` literal runs when that body ends, before the scope cancels its children. It cannot `await`, `spawn` or `cancel` (`OXS-E0805`, which also covers `await` in a law, a module or field initialiser, a constructor and a default parameter value).
* `isolate f(args)` parses (it is part of the spec's grammar delta) but belongs to 8.4 proper: the checker reports `OXS-E0900`.

## 4. Attributes

```
Attribute = "@" Ident [ AttrArgs ] ;
AttrArgs  = "(" [ AttrArg { "," AttrArg } [ "," ] ] ")" ;
AttrArg   = [ Ident ":" ] ( STRING | INT | "true" | "false" | Ident { "." Ident } ) ;
```
Attributes attach to the following item, member or statement; `@@name(...)` at the top of a file attaches to the module. Unknown attribute names are errors (typos must not be silent). Registered in the MVP (semantics owned by the named slice):

| Attribute | Meaning |
|---|---|
| `@expect(simd)`, `@expect(no_alloc)`, ... | performance/safety assertion; a failed assertion is a compile error with the placement reason code (parsed/validated today; not yet enforced until 8.S4b / 8.3) |
| `@profile(realtime)` / `@@profile(safety)` | restriction set checked by the compiler (`kernel` is reserved; `@profile` argument is validated today, restrictions are not yet enforced until 8.2c) |
| `@allow("OXS-P0102", "reason")` | suppress one report/warning; the reason string is mandatory (`OXS-W0002`) |
| `@inline`, `@noinline` | optimisation hints |
| `@host` | on an exported function of the entry module: the host can call it; it becomes a Wasm export (2.1) |
| `@limits(fuel: 50000000, pump_fuel: 100000000, memory: 64)`, `@limits(fuel: "unlimited")`, `@limits(module: 8)` | on `export function main` of the entry module only (stage 8.Lim, D-44, D-61): the program's **request** for resources and compile-time size budget; never a grant. Keys `fuel` (instructions per call, an integer `1..=2^50` or the string `"unlimited"`), `pump_fuel` (integer; not with unlimited fuel), `memory` (MiB, `1..=4095`), `module` (MiB, `1..=4095`, non-blocking build-time Wasm size budget checking `oxi build` output against `OXS-W0432`; written in `oxi.toml` as `[limits] module_mib = N`; omitted from `oxi.manifest`), each at most once, decimal digits only (no `0x` / `0b`, `_`, leading zero, type suffix or sign). The host compares `fuel`/`pump_fuel`/`memory` with its own policy before the program is instantiated and may grant, refuse (`OXS-E0432`) or grant less (`OXS-W0430`); it never grants above its maximum, and time and memory limits always stay. A malformed or misplaced attribute is `OXS-E0430`; any `@limits(...)` when `oxi.toml` also has `[limits]` is `OXS-E0431`. |
| `@isolate_entry` | on an exported, non-generic function of the entry module (stage 8.4 G3, D-64): an isolate entry, a function a parent can start in a child isolate by name (`iso.entry("name")`, `std/serve`). Parameters: capabilities a child can receive (`Log`, `Net`, `Tx`, `Rx`) and at most one trailing `i32` start argument; result `void` or `i32` (an `async` entry returns `void`). `oxi.toml` `[isolates] entries = ["name"]` marks the same thing without the attribute; naming it in both is fine. `OXS-E0450` for a bad placement or signature, `OXS-E0451` for a manifest name that is no exported function. The attribute is spelled `isolate_entry` because `isolate` is a reserved word |
| `@export_name("init")` | with `@host`: name of the Wasm export (non-empty ASCII letters, digits, `_`; default: the function name); without `@host` it is `OXS-E0123` |

---

## 5. Reserved syntax for future features (frozen shapes)

Nothing below is accepted by the checker (it reports `OXS-E0900`), but the AST already has the slot, so adding it never reshapes the tree and the keywords are already reserved.

| Future feature | Reserved syntax | AST slot |
|---|---|---|
| Kernel profile (data-parallel functions, GPU) | `kernel function f(...)`, `@profile(kernel)` | `FnModifiers::kernel` |
| Parallel loops | `parallel for (const i of range(0, n)) { }` | `For{,Of}::parallel` |
| Isolates (8.4 proper; async itself is section 3.5) | `isolate f(args)` | `ExprKind::Isolate` (parsed, refused by the checker with `OXS-E0900`) |
| Mutable value parameters | `function f(inout p: Point)` | `ParamMode::Inout` |
| Contracts | `function f(x: i32): i32 requires x > 0 ensures ...` | `FnDecl::contracts` |
| Arenas, trusted blocks | `arena { ... }`, `trusted { ... }` | new `StmtKind` |
| SIMD types | `Simd<f32, 4>` is an ordinary generic type (no syntax) | none |
| Tuples, fixed arrays, array patterns | `[A, B]`, `[T; N]`, `const [a, b] = ...` | new `TypeExprKind` / `PatternKind` |
| Dynamic interface values | `dyn Shape` | new `TypeExprKind` |
| Unicode identifiers | next edition | lexer only |

---

## 6. Deviations from TypeScript (reading stays free, writing may need a fix)

Each row: what a TS developer would write, what OxiScript requires, and why.

| # | TypeScript | OxiScript | Reason |
|---|---|---|---|
| 1 | `let n: number = 1;` | `let n: i32 = 1;` (or inferred `i32`/`f64`) | No `number`: integers and floats are different types, overflow is defined and traps. |
| 2 | `a == b` | `a === b` (`==` is `OXS-E0005`); `implements Eq` on `struct`/`union` for structural `===`; `equals(a, b)` in `std/array` for arrays | One equality, no coercion; deep comparison cost is explicit in the type declaration (`implements Eq`), while classes keep reference identity. |
| 3 | `x as Circle` (assertion) | `x.downcast<Circle>()` (checked, `Circle \| null`); numeric `x as i64` checks the range, `x.wrapping<u8>()` / `x.saturating<u8>()` for the other modes | Soundness: no cast may lie about a type. |
| 4 | `let v: string \| undefined; v?.length` | `let v: string \| null = null; v?.length` | One absence value. |
| 5 | `a ?? b \|\| c` | needs parentheses | Same as TS (it also rejects the mix). |
| 6 | `try { f() } catch (e) {}` / `throw` | `const v = f()?;` with `Result<T, E>`; traps for bugs | Errors are values; no exceptions in the runtime. |
| 7 | `switch` with fall-through, `default` optional | no fall-through, exhaustive over unions/enums; a `switch` over `enum \| null` or `bool \| null` is exhaustive when every value and `case null` are named (no `default` needed) | Soundness and determinism; stacking labels replaces the empty-case idiom. |
| 8 | `type Shape = {kind:"circle";r:number} \| ...` | identical, with `f64` | Kept exactly: discriminated unions are what TS developers already write. |
| 9 | `enum Color { Red }` (number/string mix) | `enum Color: u8 { Red }` (C-like integers only) | Sum types are the unions above. |
| 10 | `interface Point { x: number }` as a data shape, structural everywhere | `struct Point { x: f64; y: f64; }` for data; `interface` for behaviour, structural satisfaction | Nominal data gives direct field offsets; structural behaviour keeps TS-style duck typing for functions. |
| 11 | `class B extends A` | not supported; use interfaces/composition | No virtual dispatch cost or fragile base classes in the MVP. |
| 12 | `for (const k in obj)`, `var`, `with`, `eval`, `any`, `undefined`, `typeof x`, `instanceof` | reserved/removed (`OXS-E0900` with a pointer to the replacement) | No dynamic features. |
| 13 | ASI (optional semicolons) | `;` mandatory | Unambiguous grammar (also friendlier to AI tooling). |
| 16 | `i++` anywhere | statement/for-update only | No evaluation-order puzzles (determinism). |
| 17 | `Math.floor(a / b)`, `a / b` on numbers | integer `/` truncates toward zero and traps on zero; float `/` is IEEE | Defined behaviour for every operation. |
| 18 | `{ x: 1, y: 2 }` has an inferred anonymous type | needs a contextual struct type | Anonymous property bags would need dynamic layout. |
| 19 | `arr[i]` out of range gives `undefined` | traps `bounds`; the index may be of any integer type (`i8` to `i64`, `u8` to `u64`): a negative value, a value past the end, or a 64-bit value outside the `i32` range traps `bounds`, nothing wraps | Defined behaviour; no `undefined`. |
| 20 | `str.length`, `str[i]` (UTF-16) | `str.byteLength`, iteration by code point; no O(1) code-point index | UTF-8 strings. |
| 21 | `const x: number = n;` with `n` any numeric type | `const x: f64 = n;` is accepted when `n` is `i8 i16 i32 u8 u16 u32` (or `f32`): a **lossless widening**, written without `as`, at (a) an assignment or initialiser with a declared type (`x = n`, `s.v = n`, `a[i] = n`, a field or default-parameter initialiser), (b) a call argument (function, method, constructor, host call, built-in method such as `push`), (c) `return` (including a closure's). Allowed pairs, exactly: signed to wider signed (`i8`→`i16`→`i32`→`i64`); unsigned to wider unsigned (`u8`→`u16`→`u32`→`u64`); unsigned to a strictly wider signed (`u8`→`i16`/`i32`/`i64`, `u16`→`i32`/`i64`, `u32`→`i64`); `f32`→`f64`; `i8 i16 u8 u16`→`f32`; `i8 i16 i32 u8 u16 u32`→`f64`. Every other pair keeps `OXS-E0100` with an `as` fix: narrowing, signed to unsigned, `i32`→`f32`, `i64`/`u64`→`f64`, float to integer. The converted value equals `n as T` for every value. **Not a widening site:** operands of operators and comparisons (`a + b` with `i32` and `i64` is `OXS-E0110`; there is no C-style promotion); array types (`i32[]` is not `i64[]`, the elements are not converted); `T \| null` (an `i32 \| null` does not become `i64 \| null`, nor does an `i32` become `i64 \| null`: use `as` inside); object-literal fields (`{ x: n }`), array-literal elements (`[n]`), the arguments of the `Ok`/`Err` constructors (`Ok(n)` into `Result<i64, E>`: write `Ok(n as i64)`), the branches of `c ? a : b` and `a ?? b`, `switch` case labels; a parameter whose type parameter is inferred from this call's own arguments or from its expected type (`pick(a, b)` with `T` from `i32` and `i64`; `mk(n)` into `i64[]`): widening never chooses a type argument. A parameter whose type is known before the arguments are looked at widens like any other: explicit type arguments (`id<i64>(n)`, `new Box<i64>(n)`), an instantiated class (`box.set(n)` on a `Box<i64>`). **Warning `OXS-W0006`:** when the widened value is an integer `+ - * / %` (`const m: f64 = a / b`, `return a * b` into `i64`) the operation is still computed in the narrow type (7 / 2 is 3, and it traps on overflow there); the warning's fix converts each operand (`(a as f64) / (b as f64)`). `+% +|` and friends, plain variables and literals do not warn. Literals keep their context typing. | Less friction for TypeScript developers where no information can be lost; every place where a value could change stays explicit ([D-37](../roadmap/oxiscript.md#d-37)). |

*(Note: rows 14 and 15 were removed; numbering is not renumbered so citations by row number stay stable.)*

Side-by-side sample:

```ts
// TypeScript
type Shape = { kind: "circle"; r: number } | { kind: "rect"; w: number; h: number };
export function area(s: Shape): number {
  switch (s.kind) {
    case "circle": return Math.PI * s.r * s.r;
    case "rect":   return s.w * s.h;
  }
}
```
```ts
// OxiScript: the same text with f64 (and no fall-through, exhaustiveness checked)
type Shape = { kind: "circle"; r: f64 } | { kind: "rect"; w: f64; h: f64 };
export function area(s: Shape): f64 {
  switch (s.kind) {
    case "circle": return PI * s.r * s.r;
    case "rect":   return s.w * s.h;
  }
}
```
```ts
// Errors as values (TypeScript would throw)
function parsePort(text: string): Result<u16, string> {
  const n = parseInt(text)?;                         // returns early on Err
  if (n < 1 || n > 65535) { return Err("port out of range"); }
  return Ok(n as u16);
}
```

### Compilation targets are not a language construct

`oxi build --target device|web|server` (and `oxi.toml` `[package] target`) is a build setting. The language, the type system and every program's observable behaviour are **identical on every target**: there is no `#if target`, no target-specific syntax or standard library, and `oxi check` gives the same diagnostics for all targets. A target only changes which Wasm features the code generator may use (`abi.md` 3.5). Profiles (`realtime`, `safety`, `kernel`) are a different axis: they restrict programs.

---

## 7. Language design decisions (implemented; owner sign-off status)

All seven items below are implemented in `oxiscript-syntax` and `oxiscript-check`; formal owner sign-off is tracked in `Q-LANG-1` and `Q-LANG-2` of [../roadmap/oxiscript.md](../roadmap/oxiscript.md#q-lang).

1. **Whitespace-sensitive `?`** (section 1.5; `Q-LANG-1`): implemented and shipped. The only whitespace-significant rule in an otherwise whitespace-free grammar. Alternatives: a different spelling for the try operator (`expr!`?, `try expr`), or dropping the ternary. Chosen because `f()?` (Rust) and `a ? b : c` (TS) both read naturally.
2. **`===` only** (`Q-LANG-2`): implemented (`==` rejected as `OXS-E0005` with a machine-applicable fix).
3. **Mandatory semicolons** (`Q-LANG-2`, `Q-DX-5`): implemented and in force (`OXS-E0004` with fix-on-save in the VS Code extension).
4. **`struct` is a copy-on-write heap value** (`Q-LANG-2`): implemented in the MVP (`is_unique`/`clone`; scalar replacement is stage `8.Perf`). Affects performance, not syntax.
5. **Precedence is TypeScript's, with must-parenthesise errors** (`Q-LANG-2`): implemented for bitwise-vs-comparison, shift-vs-additive and `??`-vs-`||`/`&&` mixes (section 3.3).
6. **ASCII-only identifiers** (`Q-LANG-2`): implemented in the MVP (Unicode identifiers reserved for a later edition).
7. **Braces optional** after `if`/`while`/`for` (`Q-LANG-2`): implemented (TS parity; the formatter canonicalises by adding braces). Requiring them would remove goto-fail bugs at the cost of `if (x) return;` habits.
