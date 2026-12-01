---
title: Licznik i filtr
summary: if w pętli wybiera, które rundy się liczą, a licznik dodaje 1 za każdą. Użyj %, żeby sprawdzić podzielność.
checks:
  check_10: Dla liczb od 1 do 10 program liczy 3 podzielne przez 3
  check_2: Dla liczb od 1 do 2 liczy 0
  check_9: Dla liczb od 1 do 9 liczy 3, wraz z ostatnią liczbą
  check_12: Dla liczb od 1 do 12 liczy 4
---
**Cel.** Policzysz, ile liczb w pętli spełnia regułę, na przykład ile liczb od 1 do 10 dzieli się przez 3. Do tego potrzebne są dwa plany i dwa nowe znaki.

**Dwa znaki.** Dzielenie liczb całkowitych ma wynik całkowity i resztę. Znak `/` daje część całkowitą, a `%` daje to, co zostaje, czyli **{{remainder}}**:

- `/` czytamy "{{say:/}}": `10 / 3` to 3, bo 3 mieści się w 10 trzy razy. Część po przecinku jest odrzucana: to **{{integerDivision}}**, więc `7 / 2` to 3, a nie 3,5.
- `%` czytamy "{{say:%}}": `10 % 3` to 1, bo 10 = 3 · 3 + 1. Liczba dzieli się przez 3 dokładnie wtedy, gdy `liczba % 3` daje 0.

Pomyśl o podziale 10 zł między 3 osoby: każda dostaje 3 zł (`10 / 3`), a 1 zł zostaje (`10 % 3`).

**Dwa plany.** **{{counter}}** zaczyna od 0 i rośnie o 1 za każdym razem, gdy coś się zdarzy. **{{filter}}** to `if` w pętli, który przepuszcza tylko pasujące rundy. Razem:

```oxs
let {{n}} = 6;
let {{count}} = 0;
for (const {{i}} of range(1, {{n}} + 1)) {
  if ({{i}} % 2 === 0) {
    {{count}} = {{count}} + 1;
  }
}
{{show}}(`{{msgPoints}}${{{count}}}`);
```

Licznik rośnie tylko wewnątrz `if`: dla liczb od 1 do 6 to 2, 4 i 6, więc program wypisuje {{msgPoints}}3.

## Przewidź

:::predict
id: p_div
q: Co wypisze ten program?
code:
  {{show}}(`${7 / 2}`);
  {{show}}(`${7 % 2}`);
  {{show}}(`${10 / 3}`);
  {{show}}(`${10 % 3}`);
options:
- 3 / 1 / 3 / 1
- 3.5 / 1 / 3.33 / 1
- 1 / 3 / 1 / 3
answer: 1
tags:
- -
- integer_division
- remainder_vs_quotient
why:
- Zgadza się. 7 / 2 to 3 (dwójka mieści się w siódemce trzy razy), 7 % 2 to reszta 1, i tak samo dla 10 i 3: 3 oraz 1.
- Ta odpowiedź oczekuje ułamków dziesiętnych, jak z kalkulatora. Dzielenie dwóch liczb całkowitych daje liczbę całkowitą: część po przecinku jest odrzucana, więc `7 / 2` to 3. Liczba z kropką dziesiętną to inny rodzaj liczby, który pojawi się znacznie później.
- Ta odpowiedź zamienia dwa znaki miejscami. `/` daje całą część dzielenia, a `%` daje resztę, nie odwrotnie.
verify: output
explain: Dzielenie całkowite daje część całkowitą (`7 / 2` to 3), a `%` daje resztę (`7 % 2` to 1). Razem odtwarzają liczbę: 7 = 2 · 3 + 1.
:::

:::predict
id: p_rem
q: Co daje `17 % 5`? Wpisz liczbę.
value: 2
tag: remainder_vs_quotient
whyWrong: Jeśli wpisano 3, podano wynik dzielenia (17 / 5 to 3). Znak `%` daje to, co zostaje: 5 mieści się w 17 trzy razy (15) i zostają 2.
explain: 17 = 5 · 3 + 2, więc reszta to 2. `%` dotyczy tego, co zostaje, a liczba dzieli się przez inną dokładnie wtedy, gdy reszta wynosi 0.
:::

:::predict
id: p_filter
q: Co wypisze ten program?
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 7)) {
    if ({{i}} % 2 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
  {{show}}(`${{{count}}}`);
options:
- 3
- 6
- 2
answer: 1
tags:
- -
- counter_every_round
- range_end_excluded
why:
- Zgadza się. Liczby to od 1 do 6, a parzyste to 2, 4 i 6: licznik rośnie trzy razy.
- Ta odpowiedź liczy każdą rundę. Licznik jest wewnątrz `if`, więc rośnie tylko dla liczb, które przechodzą test. `if` jest filtrem: jedne rundy przepuszcza, a inne zatrzymuje.
- Ta odpowiedź zatrzymuje się przed 6, więc znajduje tylko 2 i 4. `range(1, 7)` kończy się przed 7, więc 6 jest uwzględnione: liczby to od 1 do 6.
verify: output
explain: Filtr `i % 2 === 0` przepuszcza 2, 4 i 6, a licznik dodaje 1 za każdą z nich: razem 3.
:::

## Wypełnij tabelę

:::trace
id: tr_filter
q: Wpisz wartości po każdej wykonanej linii. Pętla jest dla liczb od 1 do 4.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 5)) {
    if ({{i}} % 2 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
vars: {{i}}, {{count}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | =0
- 2 | 2 | =0
- 3 | =2 | =0
- 4 | =2 | 1
- 2 | 3 | =1
- 3 | =3 | =1
- 2 | 4 | =1
- 3 | =4 | =1
- 4 | =4 | 2
slip: Linia 4 wykonuje się dopiero wtedy, gdy linia 3 stwierdziła resztę 0, więc w wierszach linii 3 licznik zostaje taki, jaki był. Tylko wiersze linii 4 dodają 1: dla liczb 2 i 4.
explain: Test `if` (linia 3) wykonuje się w każdej rundzie, ale linia 4 tylko dla 2 i 4, bo tylko one dają resztę 0 z dzielenia przez 2. Licznik kończy na 2.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_count
q: Ułóż linie w kolejności, która działa: program liczy, ile liczb od 1 do 10 dzieli się przez 5.
lines:
  let {{count}} = 0;
  for (const {{i}} of range(1, 11)) {
    if ({{i}} % 5 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
  {{show}}(`{{msgPoints}}${{{count}}}`);
slip: Licznik musi istnieć przed pętlą. Linia, która dodaje 1, idzie do wnętrza `if`, a `if` jest w pętli: każdy blok zamyka własna klamra, najpierw wewnętrzna. Wynik pokazujemy po pętli.
explain: Najpierw startuje licznik. Filtr (`if`) jest w pętli, a linia dodająca 1 jest w filtrze. Dwie zamykające klamry idą w odwrotnej kolejności, wewnętrzna pierwsza, a wynik jest pokazany na końcu.
:::

## Uzupełnij luki

:::faded
id: fd_filter
q: Uzupełnij program tak, żeby liczył liczby od 1 do 10 podzielne przez 5.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 11)) {
    if ({{i}} ___ 5 === 0) {
      {{count}} = ___ + 1;
    }
  }
  {{show}}(`${{{count}}}`);
answers:
- %
- {{count}}
slip: Pierwsza luka to znak, który daje resztę z dzielenia: liczba dzieli się przez 5, gdy reszta wynosi 0. Druga luka to stara wartość licznika, ten sam plan co akumulator, tylko krok wynosi 1.
explain: `%` daje resztę, a `i % 5 === 0` znaczy "podzielne przez 5". Zmiana licznika zachowuje starą wartość i dodaje 1: `{{count}} + 1`.
:::

## Teraz Ty

Kod startowy zapisuje liczbę w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz. Napisz pod nią licznik i filtr: policz, ile liczb od 1 do `{{n}}` dzieli się przez 3, i pokaż wynik jako `{{msgDivisible}}` i liczbę. Potem naciśnij **Sprawdź odpowiedzi**. Zbyt duży wynik zwykle znaczy, że licznik jest poza `if`; zbyt mały często znaczy, że zakres kończy się o jedną liczbę za wcześnie.
