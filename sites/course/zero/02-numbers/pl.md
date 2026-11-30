---
title: Liczby
summary: Liczby całkowite i z ułamkiem, dlaczego mają różne typy i jak je zamieniać słowem as.
checks:
  check_average: average(1, 2) daje 1.5
  check_minutes: minutes(125) daje 2
  check_fahrenheit: toFahrenheit(100.0) daje 212.0
---
Komputer rozróżnia dwa rodzaje liczb, bo przechowuje je inaczej.

- **Liczby całkowite**: `7`, `-3`. Typ `i32`. Są też inne rozmiary (`i64` na większe liczby, `u8` na małe, nigdy ujemne), ale na co dzień wybieraj `i32`.
- **Liczby z ułamkiem**: `2.5`, `100.0`. Typ `f64` (liczba „zmiennoprzecinkowa”: przecinek, a u nas kropka, może się „przesuwać”). Zapisuj `.0` nawet gdy ułamek jest zerem, bo bez niego to liczba całkowita. Uwaga: w programie ułamek oddziela kropka, nie przecinek.

## Rachunki

`+`, `-`, `*` to dodawanie, odejmowanie i mnożenie, a `/` to dzielenie. Dwie rzeczy zaskakują:

1. Dzielenie dwóch liczb całkowitych daje liczbę całkowitą: `7 / 2` to `3`. Reszta przepada. Samą resztę daje `7 % 2`, czyli `1`.
2. Liczby całkowitej i liczby z ułamkiem nie wolno mieszać: mówisz wprost, o co Ci chodzi, słowem `as`:

```oxs
function half(n: i32): f64 {
  return (n as f64) / 2.0;
}
```

`n as f64` znaczy „użyj tej liczby całkowitej jako liczby z ułamkiem”. Każdą zamienianą część ujmij w nawiasy, jak w `(a as f64) + (b as f64)`, bo `as` wiąże słabiej niż `+`.

## Pokazywanie liczby z ułamkiem

Wstawienie `f64` wprost między odwrotne apostrofy na razie nie działa. Użyj `toFixed(liczba, miejsca)` z biblioteki standardowej (pudełka gotowych pomocników, które przychodzi razem z językiem): `import { toFixed } from "std/string";`. Wtedy `toFixed(1.5, 1)` to tekst `"1.5"`. Szablon już to importuje.

## Twoja kolej

1. `average(a, b)`: średnia dwóch liczb całkowitych, z ułamkiem. `average(1, 2)` to `1.5`.
2. `minutes(seconds)`: ile pełnych minut mieści się w sekundach. Które z dwóch dzieleń z tej lekcji jest Ci potrzebne?
3. `toFahrenheit(celsius)`: pomnóż przez 9, podziel przez 5, dodaj 32. Liczby we wzorze potrzebują `.0`.

:::details Podpowiedź
`average`: `return ((a as f64) + (b as f64)) / 2.0;`. `minutes`: dzielenie liczb całkowitych przez 60. `toFahrenheit`: `celsius * 9.0 / 5.0 + 32.0`.
:::
