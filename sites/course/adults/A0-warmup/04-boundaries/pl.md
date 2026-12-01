---
title: Wartość na granicy
summary: Dokładnie na granicy odpowiedź zależy od jednego znaku. Przeczytaj i użyj <=, >= oraz !==.
checks:
  check_100: Dla koszyka dokładnie 100 program pokazuje true, false, false
  check_99: Dla koszyka 99 pokazuje false, true, false
  check_120: Dla koszyka 120 pokazuje true, true, false
  check_50: Dla koszyka dokładnie 50 pokazuje false, true, true
---
**Cel.** Napiszesz reguły w rodzaju "darmowa dostawa od 100" i zdecydujesz, co mówią o samej liczbie 100. To miejsce, w którym najczęściej zdarzają się pomyłki z porównaniami.

Sklep daje darmową dostawę "od 100 zł". Czy koszyk dokładnie za 100 ją dostaje? W mowie ludzie się różnią; program nie może, więc decyduje znak. `>` pomija granicę. Trzy kolejne znaki ją obejmują albo odwracają pytanie:

| Znak | Jak czytamy | Przykład | Odpowiedź |
|---|---|---|---|
| `<=` | {{say:<=}} | `5 <= 5` | `true` |
| `>=` | {{say:>=}} | `5 >= 6` | `false` |
| `!==` | {{say:!==}} | `5 !== 6` | `true` |

{{ps:!==}}. To przeciwieństwo `===`: jest `true`, gdy obie wartości się różnią. Oto granica w liczbach:

| `koszyk` | `koszyk > 100` | `koszyk >= 100` |
|---|---|---|
| 99 | `false` | `false` |
| 100 | `false` | `true` |
| 101 | `true` | `true` |

Różni się tylko środkowy wiersz: to jest **{{boundary}}**. W pozostałych miejscach oba znaki dają tę samą odpowiedź.

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos znak w `{{cart}} <= 50`?
options:
- mniejsze niż
- mniejsze lub równe
- mniejsze i równe
answer: 2
tags:
- boundary_excluded
- -
- -
why:
- Tak czyta się `<`, a `<` pomija granicę: dla 50 odpowiedź byłaby `false`. Znak `<=` ma drugą część, "lub równe", która zatrzymuje samą liczbę 50.
- Zgadza się. "Mniejsze lub równe" jest prawdziwe, gdy koszyk jest poniżej 50, a także gdy ma dokładnie 50.
- Brzmi blisko, ale nic nie może być jednocześnie mniejsze niż 50 i równe 50. Słowo to "lub": odpowiedź to `true`, gdy prawdziwe jest którekolwiek z dwóch.
explain: `<=` czytamy "mniejsze lub równe": liczba na granicy się liczy. `<` czytamy "mniejsze niż": liczba na granicy się nie liczy.
:::

:::predict
id: p_boundary
q: Co wypisze ten program? Koszyk jest dokładnie na granicy.
code:
  let {{cart}} = 100;
  {{show}}(`${{{cart}} > 100}`);
  {{show}}(`${{{cart}} >= 100}`);
  {{show}}(`${{{cart}} !== 100}`);
options:
- true / true / false
- false / true / false
- false / true / true
answer: 2
tags:
- boundary_excluded
- -
- not_equal_confused
why:
- Ta odpowiedź liczy 100 jako "większe niż 100". Liczba nigdy nie jest większa od samej siebie, więc `>` daje na granicy `false`. Tylko `>=` jest prawdziwe także dla samej liczby.
- Zgadza się. 100 nie jest większe niż 100 (`false`), jest większe lub równe 100 (`true`) i nie różni się od 100 (`false`).
- Dwie pierwsze odpowiedzi są dobre, ale `!==` pyta, czy wartości się RÓŻNIĄ, a 100 i 100 się nie różnią, więc odpowiedź to `false`. `!==` nie znaczy "równe".
verify: output
explain: Na granicy `>` daje `false`, a `>=` daje `true`; `!==` pyta, czy wartości się różnią, a koszyk nie różni się od 100.
:::

:::predict
id: p_typed
q: Co daje `{{cart}} <= 50`, gdy `{{cart}}` to 50? Wpisz `true` albo `false`.
value: true
tag: boundary_excluded
whyWrong: Jeśli wpisano false, możliwe, że `<=` przeczytano jak `<`. Znak `<=` jest prawdziwy, gdy wartość jest mniejsza LUB równa, więc sama liczba 50 przechodzi ten test.
explain: 50 jest równe 50, a `<=` akceptuje "równe", więc odpowiedź to `true`. Tylko `<` dałoby tu `false`.
:::

## Wypełnij tabelę

:::trace
id: tr_delivery
q: Wpisz wartości po każdej linii.
code:
  let {{cart}} = 99;
  let {{delivery}} = {{cart}} >= 100;
  {{cart}} = 100;
  {{delivery}} = {{cart}} >= 100;
vars: {{cart}}, {{delivery}}
rows:
- 1 | 99 | -
- 2 | =99 | false
- 3 | 100 | =false
- 4 | =100 | true
slip: Licz każde porównanie z wartością z tej chwili. W linii 2 koszyk ma 99, czyli mniej niż 100. W linii 3 zmienia się tylko koszyk. W linii 4 pytanie jest zadane jeszcze raz ze 100, a `>=` akceptuje samą liczbę z granicy.
explain: Koszyk 99 nie jest "100 lub więcej", więc linia 2 daje `false`. Linia 3 zmienia koszyk, ale nie zapisaną odpowiedź. Linia 4 pyta jeszcze raz: 100 jest większe lub równe 100, więc `true`.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_age
q: Ułóż linie w kolejności, która działa: najpierw wiek, potem pytanie "czy wiek wynosi co najmniej 18?", potem "czy wiek jest inny niż 18?", potem "czy wiek wynosi co najwyżej 6?".
lines:
  let {{age}} = 18;
  {{show}}(`${{{age}} >= 18}`);
  {{show}}(`${{{age}} !== 18}`);
  {{show}}(`${{{age}} <= 6}`);
slip: Zmienna musi powstać, zanim pytanie jej użyje. Potem trzymaj się kolejności pytań z zadania: co najmniej, inny niż, co najwyżej.
explain: Wiek powstaje pierwszy, bo używa go każde pytanie. Trzy pytania idą potem w zadanej kolejności. "Co najmniej 18" to `>=`, "inny niż 18" to `!==`, "co najwyżej 6" to `<=`.
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Uzupełnij program. Pierwsze pytanie sprawdza, czy koszyk ma co najmniej 100, drugie, czy różni się od 100, trzecie, czy ma co najwyżej 100.
code:
  let {{cart}} = 100;
  {{show}}(`${{{cart}} ___ 100}`);
  {{show}}(`${{{cart}} ___ 100}`);
  {{show}}(`${{{cart}} ___ 100}`);
answers:
- >=
- !==
- <=
slip: Dopasuj każde sformułowanie do znaku i powiedz je na głos. "Co najmniej" znaczy tę liczbę albo więcej, więc granica się liczy (`>=`). "Różni się od" to przeciwieństwo "jest równe". "Co najwyżej" znaczy tę liczbę albo mniej, więc granica znów się liczy (`<=`).
explain: "Co najmniej 100" to `>=`, "różni się od 100" to `!==`, "co najwyżej 100" to `<=`. Dla koszyka 100 program wypisze `true`, `false`, `true`.
:::

## Teraz Ty

Kod startowy zapisuje koszyk w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz. Napisz pod nią trzy linie, po jednej odpowiedzi w linii, każda pokazana szablonem: **darmowa dostawa od 100** (koszyk ma co najmniej 100), **koszyk nie jest dokładnie 100** i **małe zamówienie, do 50** (koszyk ma co najwyżej 50). Potem naciśnij **Sprawdź odpowiedzi**. Gdy któryś test się nie udaje, spójrz najpierw na koszyk dokładnie 100 albo dokładnie 50: tam decyduje granica.
