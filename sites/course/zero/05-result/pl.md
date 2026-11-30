---
title: Gdy coś może pójść nie tak
summary: Result, Ok i Err oraz switch, żeby zajrzeć do środka.
checks:
  check_divide_ok: divide(10, 2) to Ok(5)
  check_divide_zero: divide(1, 0) to Err z czytelnym tekstem
  check_describe: describe() mówi, co się stało
---
Niektóre rzeczy nie zawsze się udają: dzielenie przez zero, wczytanie liczby z tekstu, który liczbą nie jest, otwarcie pliku, którego nie ma. W wielu językach „rzuca się wyjątek” i program się przewraca. OxiScript nie ma wyjątków. Funkcja, która może zawieść, mówi o tym w swoim typie:

```oxs
function half(n: i32): Result<i32, string> {
  if (n % 2 !== 0) {
    return Err("odd number");
  }
  return Ok(n / 2);
}
```

`Result<i32, string>` znaczy: „albo się udało i oto `i32`, albo się nie udało i oto `string` z powodem”. Oba przypadki robisz przez `Ok(wartość)` i `Err(powód)`.

## Zaglądanie do środka

Wywołujący musi poradzić sobie z obiema możliwościami. `switch` patrzy na `kind` wyniku i wykonuje pasujący `case`. W przypadku `"ok"` odpowiedź to `r.value`, w przypadku `"err"` powód to `r.error`:

```oxs
function show(n: i32): string {
  const r = half(n);
  switch (r.kind) {
    case "ok":
      return `half is ${r.value}`;
    case "err":
      return `no: ${r.error}`;
  }
}
```

`switch` musi obejmować wszystkie przypadki, a przypadki nie „przelewają się” jeden w drugi. Jeśli któryś pominiesz, edytor Ci powie. O to chodzi: nie da się zapomnieć o porażce.

## Twoja kolej

1. `divide(a, b)`: `Err("cannot divide by zero")`, gdy `b` to 0, w przeciwnym razie `Ok` z wynikiem.
2. `describe(a, b)`: wywołaj `divide`, potem użyj `switch`. Sukces daje tekst w stylu `"10 / 2 = 5"`, porażka daje `"error: "` i powód.

:::details Podpowiedź
W `describe`: `const r = divide(a, b);`, potem `switch (r.kind)`, a w nim `case "ok":` zwracający tekst z `${r.value}` i `case "err":` zwracający tekst z `${r.error}`.
:::
