---
title: Listy wartości
summary: Tablica trzyma wiele wartości jednego typu; map, filter i pętle przechodzą po niej; biblioteka standardowa ją sortuje.
checks:
  check_even: onlyEven([1, 2, 3, 4, 6]) to [2, 4, 6]
  check_doubled: doubled([1, 2, 3]) to [2, 4, 6]
  check_total: total([1, 2, 3, 4]) to 10
  check_smallest: smallest() znajduje 2 w [5, 2, 8, 3] i null w pustej liście
---
**Tablica** (po angielsku *array*) to uporządkowana lista wartości **tego samego** typu. Typ `i32[]` znaczy „lista liczb `i32`”. Zapisujesz ją w nawiasach kwadratowych: `[5, 2, 8]`.

- `xs.length` to liczba elementów, `xs[0]` to pierwszy element (liczenie zaczyna się od **0**, więc ostatni to `xs[xs.length - 1]`; sięgnięcie po nieistniejący zatrzymuje program z błędem);
- `xs.push(9)` dokłada na końcu (tablica musi być zrobiona przez `let`);
- `for (const x of xs)` przechodzi po elementach jeden po drugim.

## Robienie czegoś z każdym elementem

Dwa gotowe narzędzia przyjmują jako argument małą funkcję. Piszesz ją ze strzałką `=>`:

```oxs
export function demo(xs: i32[]): i32[] {
  const big = xs.filter((x: i32): bool => x > 10);
  return big.map((x: i32): i32 => x + 1);
}
```

- `filter` zostawia elementy, dla których funkcja mówi `true`;
- `map` buduje nową listę, stosując funkcję do każdego elementu.

Obie zostawiają oryginalną listę w spokoju.

## Gdy czegoś nie ma: null

Jaka jest najmniejsza liczba w pustej liście? Żadna. OxiScript nie ma ukrytego „braku wartości” walającego się po programie: wartość, której może brakować, ma typ z `| null`, na przykład `i32 | null`, i zanim użyjesz liczby, musisz poradzić sobie z `null`. `first(xs)` z `std/array` daje pierwszy element albo `null` dla pustej listy, a `sortI32(xs)` daje posortowaną kopię.

## Twoja kolej

1. `onlyEven(xs)`: zostaw liczby parzyste (reszta z dzielenia przez 2 to 0).
2. `doubled(xs)`: każda liczba razy 2.
3. `total(xs)`: dodaj wszystkie pętlą `for`, jak w lekcji 3.
4. `smallest(xs)`: posortuj i weź pierwszy. Dwa importy są już na górze.

:::details Podpowiedź
`return xs.filter((x: i32): bool => x % 2 === 0);` oraz `return xs.map((x: i32): i32 => x * 2);`. Dla `smallest`: `return first(sortI32(xs));`.
:::
