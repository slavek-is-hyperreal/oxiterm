---
title: Błędy, które podróżują
summary: Operator ? przekazuje błąd wyżej, do wywołującego, więc ścieżka bez błędów zostaje czytelna.
checks:
  check_age_ok: parseAge(" 42 ") to Ok(42)
  check_age_range: parseAge("200") to Err("age out of range")
  check_age_text: parseAge("abc") to Err
  check_sum: sumAges dodaje dwa wieki albo przekazuje pierwszy błąd
  check_describe: describeAge() pisze zdanie dla użytkownika
---
W lekcji 5 każdy `Result` był otwierany przez `switch`. Wyobraź sobie funkcję z trzema krokami, z których każdy może zawieść. Trzy zagnieżdżone `switch` zasłoniłyby to, do czego funkcja służy. Znak zapytania robi za Ciebie to, co zwykle:

```oxs
import { trim, parseInt32 } from "std/string";

function readTwice(s: string): Result<i32, string> {
  const n = parseInt32(trim(s))?;
  return Ok(n * 2);
}
```

`parseInt32(...)?` znaczy: „jeśli się udało, daj mi wartość i idź dalej; jeśli nie, **zatrzymaj się tu i zwróć ten sam błąd** z mojej funkcji”. Linijka czyta się tak, jakby nic nie mogło pójść źle, a mimo to nic nie jest ignorowane.

Dwie zasady. **Bez spacji** przed znakiem zapytania: `f()?` to operator próby, a `c ? a : b` (ze spacjami) to coś innego, wybór znany z innych języków. Oraz `?` działa tylko w funkcji, która sama zwraca `Result` z **takim samym typem błędu**. Tu oba to `string`. Jeśli typy się różnią, zamień błąd najpierw przez `switch`; kompilator Ci to powie (kod `OXS-E0104`).

Na brzegu programu, gdzie nie ma już komu przekazać błędu, otwierasz go wreszcie przez `switch` i mówisz użytkownikowi. Tak robi `describeAge`.

## Twoja kolej

1. `parseAge(s)`: przytnij i odczytaj liczbę przez `?`. Jeśli jest poniżej 0 lub powyżej 150, oddaj `Err("age out of range")`; w przeciwnym razie `Ok` z wiekiem.
2. `sumAges(a, b)`: użyj `parseAge` dwa razy z `?` i dodaj wyniki.
3. `describeAge(s)`: `switch` na wyniku: `"age 42"` albo `"error: ..."` z powodem.

:::details Podpowiedź
`const n = parseInt32(trim(s))?;`, potem `if (n < 0 || n > 150)` zwracający `Err`. W `sumAges` wystarczy `const x = parseAge(a)?;`, `const y = parseAge(b)?;` i `return Ok(x + y);`.
:::
