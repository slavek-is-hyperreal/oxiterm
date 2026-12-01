---
title: if i else, program wybiera
summary: Program może zrobić jedno, gdy odpowiedź to true, a coś innego, gdy to false. Poznaj if, else i znak "nie jest równe".
checks:
  check_choose_1: Dla 3 żyć program wypisuje linię o grze toczącej się dalej
  check_choose_2: Dla 0 żyć wypisuje linię o końcu gry
---
**Cel.** Na końcu potrafisz napisać program, który wybiera jedną z dwóch rzeczy.

**Potrzebujesz:** porównań z lekcji 6 (odpowiedź to `true` albo `false`).

Dotąd każda linia się wykonywała. Gra musi też **decydować**: przy 0 żyć gra się kończy, w przeciwnym razie toczy się dalej. Decyzję zaczyna słowo **`if`**. W nawiasie po nim stoi **warunek**: porównanie, czyli pytanie z odpowiedzią `true` albo `false`. **Blok** to grupa linii w nawiasach klamrowych `{ }`. Linie bloku wykonują się razem albo wcale.

```oxs
// {{cLivesNow}}
let {{lives}} = 2;
// {{cDecide}}
if ({{lives}} === 0) {
  {{show}}("{{msgGameOver}}");
} else {
  {{show}}("{{msgPlayOn}}");
}
```

Pierwszy blok wykonuje się, gdy warunek to `true`. Blok po słowie **`else`** wykonuje się, gdy warunek to `false`. Wykonuje się **dokładnie jeden** z dwóch bloków, nigdy oba. Przy 2 życiach program wypisze `{{msgPlayOn}}`. Dwie spacje na początku wewnętrznych linii tylko pomagają ludziom czytać.

Warunek może też zadać odwrotne pytanie. Jeszcze jeden znak: {{ps:!==}}. Zapis `{{lives}} !== 0` pyta "życia różne od 0?" i jest `true` zawsze, gdy życia to cokolwiek innego niż 0.

## Przewidź

:::predict
id: p_which
q: Bohater ma 2 życia. Co wypisze ten program?
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgPlayOn}}");
  }
options:
- {{msgGameOver}}
- {{msgPlayOn}}
- {{msgGameOver}} / {{msgPlayOn}}
answer: 2
tags:
- reversed_branches
- -
- both_blocks_run
why:
- Nie. Warunek `{{lives}} === 0` dla 2 żyć jest fałszywy, więc pierwszy blok jest pomijany.
- Tak. Warunek jest fałszywy, więc wykonuje się blok po `else`, i tylko on.
- Nie. Wykonuje się tylko jeden z dwóch bloków. Odpowiedź na warunek to true albo false, nigdy obie.
verify: output
:::

:::predict
id: p_after
q: Bohater ma 0 żyć. Co wypisze ten program?
code:
  let {{lives}} = 0;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgPlayOn}}");
  }
  {{show}}("{{msgBye}}");
options:
- {{msgGameOver}}
- {{msgGameOver}} / {{msgBye}}
- {{msgGameOver}} / {{msgPlayOn}} / {{msgBye}}
answer: 2
tags:
- after_if_runs
- -
- both_blocks_run
why:
- Nie. Ostatnia linia jest poza blokami, za zamykającym nawiasem. To zwykła linia i wykonuje się niezależnie od wybranego bloku.
- Tak. Najpierw wykonuje się wybrany blok, a potem program idzie dalej do następnej linii, która jest poza decyzją.
- Nie. Blok po `else` jest pomijany, gdy warunek to true. Wykonuje się tylko jeden blok.
verify: output
:::

:::predict
id: p_neq
q: Jak przeczytasz na głos `{{lives}} !== 0`?
options:
- {{lives}} nie jest równe 0
- {{lives}} jest równe 0
- {{lives}} jest mniejsze niż 0
answer: 1
tags:
- -
- neq_vs_eq
- neq_vs_eq
why:
- Tak. Wykrzyknik przed znakami równości odwraca pytanie: "nie jest równe".
- Nie. To jest `===`. Znak `!==` jest jego przeciwieństwem: jest true, gdy te dwie rzeczy się różnią.
- Nie. "Mniejsze niż" to `<`. Tu pytanie brzmi tylko, czy wartość różni się od 0.
explain: `!==` czytamy "nie jest równe".
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem zmień 2 na 0 i uruchom jeszcze raz. Który blok wykonuje się teraz?

## Śledź program

Które linie wykonują się dla różnej liczby żyć? Wpisz tak albo nie, małymi literami.

:::trace
id: tr_blocks
q: Dla każdej liczby żyć: czy linia się wykonuje? Jedna kolumna na każdą liczbę.
code:
  let {{lives}} = 2;
  if ({{lives}} !== 0) {
    {{show}}("{{msgPlayOn}}");
  } else {
    {{show}}("{{msgGameOver}}");
  }
vars: życia 2, życia 0, życia 5
rows:
- 3 | tak | nie | tak
- 5 | nie | tak | nie
explain: Warunek `{{lives}} !== 0` jest true dla 2 i dla 5, więc wykonuje się pierwszy blok. Dla 0 jest false, więc wykonuje się blok po `else`. Nigdy oba.
hint: Zadaj pytanie z linii 2 dla liczby z tej kolumny. Jeśli odpowiedź to true, wykonuje się pierwszy blok, a jeśli false, drugi.
:::

## Uzupełnij luki

:::faded
id: fd_else
q: Dokończ decyzję: koniec gry, gdy życia są równe 0, w przeciwnym razie gramy dalej.
code:
  let {{lives}} = 0;
  if ({{lives}} ___ 0) {
    {{show}}("{{msgGameOver}}");
  } ___ {
    {{show}}("{{msgPlayOn}}");
  }
answers:
- ===
- else
explain: `===` pyta "równe?", a `else` zaczyna blok dla odpowiedzi false.
hint: Pierwsza luka to pytanie o równość: trzy znaki. Druga luka to słowo, które zaczyna drugi blok.
:::

## Teraz Ty

W edytorze są życia bohatera. Pod nimi napisz decyzję. Gdy życia są równe 0, program wypisuje `{{msgGameOver}}`. W przeciwnym razie wypisuje `{{msgPlayOn}}`. Ma pojawić się dokładnie jedna linia. Testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
