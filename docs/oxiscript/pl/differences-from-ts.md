# Czym OxiScript różni się od TypeScriptu

OxiScript czyta się jak TypeScript, więc plik da się zrozumieć bez uczenia się czegokolwiek. Schody zaczynają się przy pisaniu: dziesięć reguł jest ostrzejszych albo innych. Każda sekcja ma jedno zdanie streszczenia, kilka punktów i tę samą myśl w obu językach. Gdy sprawdzacz coś odrzuci, kod błędu prowadzi do jego strony.

## Liczby mają rozmiary

Nie ma typu `number`: wybierasz typ całkowity albo zmiennoprzecinkowy, a typy nigdy nie mieszają się same.

- Całkowite to `i8 i16 i32 i64 u8 u16 u32 u64`, zmiennoprzecinkowe to `f32 f64`.
- Literał całkowity bez przyrostka dostaje typ, którego wymaga kontekst (domyślnie `i32`); literał zmiennoprzecinkowy to `f64`. Przyrostek ustala typ: `200u8`, `1.5f32` (`1f32` jest błędem, pisz `1.0f32`).
- `a + b` i `a < b` z dwoma różnymi typami to błąd ([`OXS-E0110`](/reference/codes/OXS-E0110/)). Konwertuj przez `as`.
- Przepełnienie liczby całkowitej kończy się pułapką (trap). `+%` zawija, a `+|` nasyca. Dzielenie całkowite `/` obcina.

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

`as` wiąże słabiej niż `+ - * /`, więc `a + b as f64` znaczy `(a + b) as f64`. Pisz `(a as f64) + (b as f64)`.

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

### Poszerzanie bez `as`

Jeden wyjątek: wartość może urosnąć do typu, który mieści wszystkie jej wartości, bez `as`, tylko w trzech miejscach: przypisanie lub inicjalizator z zadeklarowanym typem (`const x: f64 = n`), argument wywołania (funkcje, metody, konstruktory, wywołania hosta) oraz `return`.

| Z typu | Dozwolone cele bez `as` |
|---|---|
| `i8` | `i16` `i32` `i64` `f32` `f64` |
| `i16` | `i32` `i64` `f32` `f64` |
| `i32` | `i64` `f64` |
| `i64` | brak |
| `u8` | `u16` `u32` `u64` `i16` `i32` `i64` `f32` `f64` |
| `u16` | `u32` `u64` `i32` `i64` `f32` `f64` |
| `u32` | `u64` `i64` `f64` |
| `u64` | brak |
| `f32` | `f64` |
| `f64` | brak |

Wszystko inne wymaga `as`: zawężanie, typ ze znakiem na bez znaku, `i32` na `f32`, `i64` lub `u64` na `f64`, liczba zmiennoprzecinkowa na całkowitą.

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

Gdzie poszerzanie nigdy nie działa:

- Operandy operatorów i porównań (`a + b`, `a < b`): nie ma promocji jak w C.
- Typy elementów tablic (`i32[]` to nie `i64[]`) oraz `T | null`.
- Pola literału obiektu (`{ x: n }`), elementy literału tablicy, `Ok(n)`, gałęzie `c ? a : b`.
- Parametr, którego parametr typowy jest wywnioskowany z argumentów tego samego wywołania (`pick(a, b)`). Jawne `id<i64>(n)` poszerza.

Poszerzenie całkowitego `a / b` lub `a * b` nadal liczy działanie w wąskim typie: `const m: f64 = a / b` dzieli liczby całkowite i ostrzega ([`OXS-W0006`](/reference/codes/OXS-W0006/)). Najpierw przekonwertuj operandy.

## Tylko === i !==

Jest jedna równość i żadnego rzutowania, więc `==` nie istnieje.

- `==` jest błędem ([`OXS-E0005`](/reference/codes/OXS-E0005/)). Pewnie i tak piszesz `===`.
- Klasy porównują tożsamość referencji (`===`). Struktury i unie z dyskryminatorem dostają strukturalne `===` oraz generowane `equals`/`hash` po dopisaniu `implements Eq` (lub `HashEq`); bez tego `===` zgłasza [`OXS-E0110`](/reference/codes/OXS-E0110/). Tablice używają `equals(a, b)` z `std/array`.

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

## Średniki są obowiązkowe

Każda instrukcja kończy się `;`, bo nie ma automatycznego wstawiania średników.

- Brakujący `;` to [`OXS-E0004`](/reference/codes/OXS-E0004/).
- `oxi check --fix` wstawia je; `oxi check --fix-only semicolons` wstawia tylko je. Rozszerzenie VS Code robi to przy zapisie.
- `;` nigdy nie jest dodawany tam, gdzie zmieniłby znaczenie, na przykład przed linią zaczynającą się od `(` lub `[`.
- `oxi fmt` odmawia pracy na pliku z błędami składni: najpierw napraw, potem formatuj.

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

## Błędy są wartościami, nie wyjątkami

Nie ma `throw`, `try` ani `catch`: funkcja, która może zawieść, zwraca `Result<T, E>`.

- `Ok(v)` to sukces, a `Err(e)` to porażka.
- `e?` rozpakowuje `Ok` albo od razu zwraca `Err` z bieżącej funkcji.
- Ta funkcja musi sama zwracać `Result<_, E>` z tym samym `E`. Nie ma automatycznej konwersji błędów ([`OXS-E0104`](/reference/codes/OXS-E0104/)): inny błąd przetłumacz wcześniej przez `switch`.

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

Typy błędów muszą się zgadzać. Gdy się nie zgadzają, przetłumacz błąd sam przez `switch`:

:::compare
```ts
// każdy błąd może się propagować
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

## struct to wartość, class to referencja

Dane to `struct` i są kopiowane przy przypisaniu; wspólna, zmienna tożsamość wymaga `class`.

- `struct` jest kopiowany przy przypisaniu i przekazaniu. Metoda, która przypisuje `this.x`, musi być oznaczona `mutating`.
- `class` to referencja: `new Counter()`. Dwie zmienne mogą wskazywać ten sam obiekt.
- Nie ma `extends`. Używaj `interface` i kompozycji.
- `interface` opisuje tylko zachowanie, nie dane.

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

Tu `demo` zwraca `1`: `c` i `same` to jeden obiekt.

## Literały obiektów potrzebują typu

Nie ma anonimowych typów obiektowych, a typy sumy to unie z dyskryminatorem, takie jak w TypeScripcie.

- `{ x: 1.0 }` potrzebuje typu z kontekstu: zadeklarowanego `struct`, parametru albo typu zwracanego ([`OXS-E0103`](/reference/codes/OXS-E0103/)).
- Unię w rodzaju `{ kind: "circle"; ... } | { kind: "rect"; ... }` zapisujesz dokładnie jak w TypeScripcie.
- `switch` po unii, enumie, `bool` lub `T | null` musi pokryć każdy przypadek. Nie ma przechodzenia do następnego `case`.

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

## Możliwości wchodzą przez main

Nie ma globalnych `console`, `fetch`, `Math` ani `process`; program sięga do świata tylko przez wartości przekazane do `main`.

- `export function main(log: Log, ...)` dostaje to, czego program może użyć. Typy pochodzą z `import { Log } from "host:log";`.
- Wywołanie hosta, które może się nie udać, zwraca `Result<T, i32>`; `i32` to kod statusu hosta.
- W projekcie `oxi check` porównuje importy z `needs` w `oxi.toml`: każdy importowany moduł `host:` musi być wymieniony ([`OXS-E0400`](/reference/codes/OXS-E0400/)), a `needs` musi być równe interfejsom hosta, które bierze `main`, w kolejności parametrów ([`OXS-E0402`](/reference/codes/OXS-E0402/)).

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

## Napisy to UTF-8

Napis to ciąg bajtów UTF-8, więc jego rozmiar jest w bajtach, a indeksowania nie ma.

- Używaj `s.byteLength`, nie `.length` ([`OXS-E0108`](/reference/codes/OXS-E0108/)).
- Nie ma `s[i]`. Iteruj przez `s.chars()` (punkty kodowe) albo `s.bytes()`.
- Szablony napisów działają: `` `n = ${n}` ``.
- `+` nie skleja napisu z liczbą. Użyj szablonu.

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

Tu `97` to punkt kodowy litery `a`.

## Reguła spacji przy ?

Ten sam znak `?` znaczy trzy rzeczy, a rozróżnia je spacja.

- `f()?` (bez spacji przed `?`) to operator try z sekcji o błędach.
- `c ? a : b` (spacja przed `?`) to operator warunkowy.
- `a?.b` to opcjonalne łańcuchowanie dla `T | null`.
- Nie pisz `f() ?`: zostanie odczytane jako warunek i zakończy się błędem ([`OXS-E0006`](/reference/codes/OXS-E0006/)).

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

## Usunięte elementy i drobne reguły

Wszystko, co dynamiczne, zniknęło, a kilka zapisów jest ostrzejszych niż w TypeScripcie.

- Nie ma `any`, `undefined`, `var`, `typeof`, `instanceof`, `for...in`, `delete`; większość z nich daje [`OXS-E0900`](/reference/codes/OXS-E0900/), który wskazuje zamiennik. Brak wartości to `T | null`, z `null`, `??` i `?.`.
- `async function`, `await`, `defer` i `select` są opisane w opisie języka (`grammar.md`, sekcja 3.5) i przechodzą `oxi check`, ale program, który ich używa, nie da się jeszcze skompilować ani uruchomić (etap 8.4, krok A3).
- Eksportowane deklaracje wymagają jawnych typów parametrów i wyniku. `export` oznacza widoczność modułu, jak w TypeScripcie.
- Funkcję wywoływaną przez host oznaczasz `@host` i eksportujesz z modułu wejściowego; tylko `main` i funkcje `@host` stają się eksportami Wasm, więc nie dawaj `@host` na funkcje pomocnicze. Jej sygnatura musi pasować do granicy hosta: parametry to liczby, `bool`, enumy, co najwyżej jeden `string` lub `u8[]`; wynik to liczba, `bool`, enum lub `void`; bez generyków ([`OXS-E0121`](/reference/codes/OXS-E0121/)).
- `i++` jest instrukcją, nie wartością.
- Mieszanie `&`, `|`, `<<` lub `??` z innymi operatorami wymaga nawiasów ([`OXS-E0007`](/reference/codes/OXS-E0007/), [`OXS-E0008`](/reference/codes/OXS-E0008/), [`OXS-E0009`](/reference/codes/OXS-E0009/)).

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
// host wywołuje to w każdej klatce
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

Funkcja `@host` nie może brać struktury:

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
