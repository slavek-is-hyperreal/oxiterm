---
title: Mały projekt, kalkulator
summary: Połącz wszystko: tekst na wejściu, Result na wyjściu i obsłużone każdy rodzaj pomyłki.
checks:
  check_plus: "12 + 30" to 42
  check_minus_times: "10 - 3" to 7, a "6 * 7" to 42
  check_divide: "20 / 4" to 5, a "7 / 0" zostaje odrzucone
  check_bad_number: "x * 2" mówi, że to nie liczba
  check_bad_shape: linia o złym kształcie albo z nieznanym działaniem zostaje odrzucona
  check_report: report() pisze jedną linijkę dla użytkownika
---
Czas zbudować coś, co wykorzystuje większość tego, co pojawiło się w poprzednich lekcjach. Kalkulator, który czyta linijkę tekstu, jak `12 + 30`, i odpowiada `42`, a gdy linijka nie ma sensu, mówi dlaczego zamiast się przewrócić.

Plan to trzy małe funkcje i jedna, która je łączy, każda łatwa do przemyślenia osobno:

1. `apply(a, op, b)`: wykonuje jedno działanie. Porównywanie tekstu przez `===` działa: `op === "+"`.
2. `readNumber(s)`: zamienia tekst na liczbę albo na czytelny błąd. Standardowe `parseInt32` już daje `Result`; Ty tylko podmieniasz jego błąd na przyjaźniejszy.
3. `calculate(expr)`: tnie linijkę po spacjach, sprawdza, że części są dokładnie trzy, i przekazuje każdy błąd wyżej przez `?`. Jest już napisana, więc możesz przeczytać, jak elementy do siebie pasują.
4. `report(expr)`: brzeg programu, gdzie `Result` wreszcie otwierasz przez `switch`.

Zauważ, czego nie robisz: nigdzie w środku `calculate` nie pytasz „czy pierwsza liczba się wczytała?”. Robi to za Ciebie `?`. Ten styl, małe funkcje zwracające `Result`, połączone przez `?` i otwierane raz na brzegu, to sposób, w jaki pisze się większe programy w OxiScript.

Pracuj małymi krokami: uruchamiaj po każdej funkcji, a lista **Sprawdź odpowiedzi** powie Ci, jaki rodzaj pomyłki jest jeszcze nieobsłużony.

## Twoja kolej

1. W `apply` dodaj `-`, `*` i `/`. Dzielenie przez zero to `Err("cannot divide by zero")`; pamiętaj, że dzielenie liczb całkowitych gubi resztę (`7 / 2` to 3), co tu nam nie przeszkadza.
2. `readNumber`: `switch` na `parseInt32(s)`; sukces daje `Ok(r.value)`, porażka `Err(`not a number: ${s}`)`.
3. `report`: `"12 + 30 = 42"` przy sukcesie, w przeciwnym razie `"error: ..."`.

Gdy wszystkie światełka są zielone, wypróbuj kalkulator na własnych linijkach w `main`. Powstał mały interpreter: program, który czyta język i go wykonuje. Sam OxiScript jest zbudowany tak samo, tylko większy.

:::details Podpowiedź
Każde działanie w `apply` to `if (op === "-") { return Ok(a - b); }`. Test zera włóż do gałęzi `"/"` przed dzieleniem. `report` wygląda jak `describeAge` z poprzedniej lekcji.
:::
