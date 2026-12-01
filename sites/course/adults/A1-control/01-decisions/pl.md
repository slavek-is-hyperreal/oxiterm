---
title: Decyzje z if i else
summary: Wykonuje się jedna gałąź: pierwsza, której warunek jest prawdziwy. Pokaż, czy liczba jest ujemna, zerowa czy dodatnia.
checks:
  check_negative: Dla -5 program pokazuje {{msgNegative}}
  check_zero: Dla 0 pokazuje {{msgZero}} i tylko to
  check_positive: Dla 7 pokazuje {{msgPositive}}
---
**Cel.** Do tej pory każda linia się wykonywała. Teraz program **wybierze**, które linie się wykonają, używając pytania typu tak lub nie z lekcji od A0.3 do A0.5. Pokażesz, czy liczba jest ujemna, zerowa czy dodatnia.

Słowo `if` zaczyna decyzję. Po nim idą warunek w nawiasach i **{{block}}**: linie między klamrami `{ }`, które wykonują się tylko wtedy, gdy warunek jest `true`. Słowo `else` otwiera **{{branch}}** na wszystkie pozostałe przypadki.

```oxs
let {{points}} = 12;
if ({{points}} >= 10) {
  {{show}}("{{msgWin}}");
} else {
  {{show}}("{{msgGo}}");
}
```

Przy trzech lub więcej przypadkach `else if` dodaje gałąź z własnym warunkiem. Warunki są sprawdzane **od góry, jeden po drugim**; wykonuje się pierwszy prawdziwy, a wszystko po nim jest pomijane, nawet jeśli też byłoby prawdziwe.

```oxs
let {{number}} = 0;
if ({{number}} < 0) {
  {{show}}("{{msgNegative}}");
} else if ({{number}} === 0) {
  {{show}}("{{msgZero}}");
} else {
  {{show}}("{{msgPositive}}");
}
```

Zauważ, że drugi warunek jest sprawdzany tylko wtedy, gdy pierwszy był `false`. Dlatego `else if` oznacza "w przeciwnym razie, jeśli".

## Przewidź

:::predict
id: p_branch
q: Co wypisze ten program?
code:
  let {{number}} = 5;
  if ({{number}} > 3) {
    {{show}}("A");
  } else if ({{number}} > 1) {
    {{show}}("B");
  } else {
    {{show}}("C");
  }
options:
- A
- A / B
- B
answer: 1
tags:
- -
- all_branches_run
- first_true_wins
why:
- Zgadza się. 5 > 3 jest prawdziwe, więc wykonuje się pierwsza gałąź i wypisuje A. Dwie pozostałe są pomijane, choć 5 > 1 też jest prawdziwe.
- Ta odpowiedź wykonuje dwie gałęzie. W łańcuchu `if` / `else if` / `else` zawsze wykonuje się tylko jedna gałąź: po pierwszym prawdziwym warunku reszta nie jest nawet sprawdzana.
- Ta odpowiedź wybiera gałąź, która pasuje "najlepiej". Program nie szuka najlepszego dopasowania: sprawdza od góry i bierze PIERWSZY prawdziwy warunek, czyli 5 > 3.
verify: output
explain: Warunki są sprawdzane od góry i wygrywa pierwszy prawdziwy. Kolejność ma znaczenie: pozostałe gałęzie są pomijane, nawet gdy ich warunki też byłyby prawdziwe.
:::

:::predict
id: p_read
q: Jak przeczytasz słowami `} else if ({{number}} === 0) {`?
options:
- a także, jeśli liczba to zero
- w przeciwnym razie, jeśli liczba to zero (sprawdzane tylko wtedy, gdy warunek wyżej był fałszywy)
- jeśli liczba to zero, zamiast wszystkiego
answer: 2
tags:
- all_branches_run
- -
- -
why:
- Ta odpowiedź czyta `else if` jak dodatkowe sprawdzenie, które zawsze się odbywa. To sprawdzenie, które odbywa się tylko wtedy, gdy wszystkie warunki wyżej były fałszywe.
- Zgadza się. `else if` znaczy "w przeciwnym razie, jeśli": dochodzi do niego tylko wtedy, gdy warunki wyżej były fałszywe, i wtedy zadaje własne pytanie.
- Blisko, ale `else if` nie zastępuje pozostałych gałęzi: to kolejny krok w łańcuchu. Gdy wcześniejszy warunek jest prawdziwy, nigdy do niego nie dochodzi.
explain: `else if` = "w przeciwnym razie, jeśli". Dochodzi do niego tylko wtedy, gdy warunki wyżej były fałszywe, dlatego wykonuje się tylko jedna gałąź łańcucha.
:::

## Wypełnij tabelę

Tabela zawiera tylko linie, które się wykonują. Linii pominiętych gałęzi w niej nie ma.

:::trace
id: tr_branch
q: Wpisz wartości po każdej linii.
code:
  let {{points}} = 0;
  let {{number}} = 0;
  if ({{number}} < 0) {
    {{points}} = {{points}} - 1;
  } else if ({{number}} === 0) {
    {{points}} = {{points}} + 10;
  } else {
    {{points}} = {{points}} + 1;
  }
vars: {{points}}, {{number}}
rows:
- 1 | 0 | -
- 2 | =0 | 0
- 3 | =0 | =0
- 5 | =0 | =0
- 6 | 10 | =0
slip: Idź za łańcuchem od góry. Linia 3 pyta, czy liczba jest poniżej zera: nie jest, więc linia 4 jest pominięta. Linia 5 pyta, czy jest dokładnie zerem: jest, więc wykonuje się linia 6 i dodaje 10. Gałąź `else` (linia 8) nigdy się nie wykonuje, bo łańcuch skończył się na pierwszym prawdziwym warunku.
explain: Linia 3 jest fałszywa (0 nie jest poniżej 0), więc program idzie do linii 5. Linia 5 jest prawdziwa, więc wykonuje się linia 6: 0 + 10 = 10. Potem cały łańcuch jest skończony, a `else` zostaje pominięte.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_two
q: Ułóż linie w kolejności, która działa: najpierw liczba, potem decyzja "jeśli liczba jest mniejsza od zera, pokaż ujemna, w przeciwnym razie pokaż dodatnia".
lines:
  let {{number}} = 3;
  if ({{number}} < 0) {
    {{show}}("{{msgNegative}}");
  } else {
    {{show}}("{{msgPositive}}");
  }
slip: Decyzja zaczyna się od `if` i jego warunku. Każda gałąź ma linię, która pokazuje swoje słowo, a `else` otwiera drugą. Zamykająca klamra `}` całej decyzji jest ostatnią linią.
explain: Linia z `if` otwiera pierwszy blok i zawiera warunek. Linia `} else {` zamyka ten blok i otwiera drugi, a ostatnia `}` zamyka całą decyzję.
:::

## Uzupełnij luki

:::faded
id: fd_chain
q: Uzupełnij program tak, żeby dla temperatury 15 wypisał {{msgWarm}}.
code:
  let {{temperature}} = 15;
  if ({{temperature}} ___ 10) {
    {{show}}("{{msgCold}}");
  } ___ if ({{temperature}} < 25) {
    {{show}}("{{msgWarm}}");
  } ___ {
    {{show}}("{{msgHot}}");
  }
answers:
- <
- else
- else
slip: Pierwszy warunek pyta o "poniżej 10" znakiem, który czytasz "mniejsze niż". Dwie pozostałe luki to to samo słowo: to, które otwiera "w przeciwnym razie", użyte najpierw przed `if`, a potem samo dla ostatniej gałęzi.
explain: `<` pyta, czy temperatura jest poniżej 10; `else if` dodaje następne pytanie, a ostatnie `else` bierze wszystko, co zostało. Dla 15 pierwszy warunek jest fałszywy, a drugi prawdziwy, więc program wypisuje {{msgWarm}}.
:::

## Teraz Ty

Kod startowy zapisuje liczbę w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz: z liczbą ujemną, z zerem i z dodatnią. Napisz pod nią decyzję: pokaż {{msgNegative}}, {{msgZero}} albo {{msgPositive}}, dokładnie jedno z nich. Potem naciśnij **Sprawdź odpowiedzi**. Gdy test dla 0 się nie udaje, zapytaj, który z Twoich warunków jest prawdziwy dla zera.
