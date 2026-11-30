---
title: Praca z tekstem
summary: Tnij, łącz, przycinaj i czytaj liczby z tekstu za pomocą biblioteki standardowej.
checks:
  check_words: wordCount("one two three") to 3
  check_dashed: dashed(["a", "b", "c"]) to "a-b-c"
  check_score: parseScore(" 12 ") to 12, a parseScore("abc") to 0
  check_total: totalScore("10, 20, x, 5") to 35
---
Tekst jest wszędzie: imiona, wiadomości, linijka wpisana przez użytkownika. Biblioteka standardowa ma, czego potrzebujesz.

Z `std/string`:

- `split(tekst, separator)` tnie tekst na tablicę kawałków: `split("a,b", ",")` to `["a", "b"]`. Dwa separatory pod rząd dają pusty kawałek `""`;
- `trim(tekst)` usuwa spacje z obu końców;
- `parseInt32(tekst)` czyta liczbę całkowitą z tekstu. Może się nie udać (`"abc"` nie jest liczbą), więc daje `Result<i32, string>`, jak w lekcji 5.

Z `std/array`: `join(kawałki, separator)` to odwrotność `split`. Z `std/result`: `unwrapOr(wynik, zapas)` otwiera `Result`: daje wartość, gdy się udało, a `zapas`, gdy nie. To szybki sposób na „jeśli to nie liczba, weź 0”.

```oxs
import { trim, parseInt32 } from "std/string";
import { unwrapOr } from "std/result";

export function readAge(s: string): i32 {
  return unwrapOr(parseInt32(trim(s)), 0);
}
```

Pusty tekst ma `byteLength` równe 0. (Czemu bajty, a nie litery? Tekst w OxiScript to UTF-8, w którym litera taka jak `ł` zajmuje dwa bajty. Tanio da się poznać tylko długość w bajtach; `.length` nie istnieje, żebyś nie zgadywał.)

## Twoja kolej

1. `wordCount(text)`: potnij po spacjach, policz niepuste kawałki.
2. `dashed(words)`: jedno wywołanie `join`.
3. `parseScore(s)`: przytnij, odczytaj, w razie porażki weź 0.
4. `totalScore(text)`: potnij po przecinkach i dodaj `parseScore` każdego kawałka. Iks liczy się jako 0.

:::details Podpowiedź
W pętli `for (const piece of split(text, " "))` warunek `piece.byteLength > 0` mówi, że kawałek nie jest pusty. W `totalScore` wykorzystaj `parseScore`: funkcje mogą wywoływać jedna drugą.
:::
