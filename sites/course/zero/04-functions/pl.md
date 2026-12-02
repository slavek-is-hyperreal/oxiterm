---
title: Funkcje i tekst
summary: Pisanie własnych funkcji i korzystanie z biblioteki standardowej do pracy z tekstem.
checks:
  check_biggest: biggest(3, 8) daje 8
  check_stars: stars(3) daje "***"
  check_shout: shout("hi") daje "HI!"
  check_vowels: countVowels("banana") daje 3
---
Funkcje pojawiały się już bez wielkich ceremonii. Pora powiedzieć, czym są.

**Funkcja** to nazwana receptura: coś dostaje (**parametry**), coś robi i oddaje jedną rzecz (**wynik**, po słowie `return`). Typy piszemy po dwukropkach:

```oxs
function area(width: i32, height: i32): i32 {
  return width * height;
}
```

`area(3, 4)` **wywołuje** funkcję i zamienia się na `12`. Funkcje czynią program czytelnym: długie zadanie dzieli się na małe, nazwane kroki. Funkcja, która nic nie oddaje, ma `: void`, jak `main`.

## Biblioteka standardowa

Język ma w komplecie gotowych pomocników, zebranych w modułach. Sprowadzasz je przez `import`, podając, czego chcesz:

```oxs
import { repeat, toUpperAscii } from "std/string";

export function demo(): string {
  return repeat("ab", 3) + toUpperAscii("hey");
}
```

`+` skleja dwa teksty: `"ab" + "cd"` to `"abcd"`. Nie skleja tekstu z liczbą: do tego służą odwrotne apostrofy.

## Przechodzenie po literach tekstu

`for (const c of s.chars())` odwiedza każdy znak tekstu `s`. Każde `c` jest liczbą: **kodem** znaku (a to 97, e to 101, i to 105, o to 111, u to 117). Porównuj je przez `===` jak każdą liczbę.

## Twoja kolej

1. `biggest(a, b)`: większa z dwóch liczb.
2. `stars(n)`: n gwiazdek w rzędzie. Robotę robi `repeat`.
3. `shout(s)`: wielkie litery i `!`, z użyciem `toUpperAscii`.
4. `countVowels(s)`: przejdź po `s.chars()` i policz kody 97, 101, 105, 111 i 117. Pięć testów połącz przez `||`.

:::details Podpowiedź
`shout`: `return toUpperAscii(s) + "!";`. `stars`: `return repeat("*", n);`. W `countVowels`: `if (c === 97 || c === 101 || ...)`.
:::
