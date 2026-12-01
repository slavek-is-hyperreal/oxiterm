---
title: Więcej niż dwie drogi, else if
summary: Gdy możliwe są trzy odpowiedzi, połącz pytania przez else if. Wygrywa pierwsze pytanie z odpowiedzią true, więc kolejność ma znaczenie.
checks:
  check_status_1: Dla 3 żyć program wypisuje, że jest bezpiecznie
  check_status_2: Dla 0 żyć wypisuje koniec gry
  check_status_3: Dla 2 żyć wypisuje ostrzeżenie
---
**Cel.** Na końcu potrafisz napisać decyzję z trzema drogami i wiesz, dlaczego kolejność pytań ma znaczenie.

**Potrzebujesz:** `if`, `else`, porównań i liczb całkowitych 0, 1, 2, 3, ... z wcześniejszych lekcji.

Gra ma trzy stany: brak żyć (koniec gry), mało żyć (uwaga) i dużo żyć (bezpiecznie). Dwie drogi to za mało. Między `if` a `else` można dodać **`else if`**, czyli drugie pytanie, które jest zadawane tylko wtedy, gdy pierwsze miało odpowiedź false.

```oxs
// {{cLivesNow}}
let {{lives}} = 2;
// {{cDecide}}
if ({{lives}} === 0) {
  {{show}}("{{msgGameOver}}");
} else if ({{lives}} < 3) {
  {{show}}("{{msgCareful}}");
} else {
  {{show}}("{{msgSafe}}");
}
```

Pytania zadaje się **od góry**, jedno po drugim. Wygrywa pierwsze, którego odpowiedź to `true`: jego blok się wykonuje, a **cała reszta jest pomijana**. Jeśli żadne nie jest true, wykonuje się blok po ostatnim `else`. Dla 2 żyć: pierwsze pytanie jest false (2 nie jest 0), drugie jest true (2 jest mniejsze niż 3), więc program wypisuje `{{msgCareful}}`, a bloku `else` nawet nie sprawdza.

Dlatego **kolejność pytań** ma znaczenie. Liczba 0 jest też mniejsza niż 3. Gdyby pytanie "mniejsze niż 3" stało pierwsze, złapałoby 0, zanim padłoby pytanie o 0.

## Przewidź

:::predict
id: p_chain
q: Bohater ma 0 żyć. Co wypisze ten program?
code:
  let {{lives}} = 0;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
options:
- {{msgGameOver}}
- {{msgGameOver}} / {{msgCareful}}
- {{msgCareful}}
answer: 1
tags:
- -
- all_branches_run_kids
- test_order
why:
- Tak. Pierwsze pytanie jest true dla 0, więc jego blok się wykonuje, a reszta łańcucha jest pomijana.
- Nie. Po pierwszym pytaniu true pozostałe bloki są pomijane, nawet gdy ich pytania też byłyby true (0 jest mniejsze niż 3).
- Nie. Pytanie o 0 jest zadane pierwsze i jest true, więc do "uwaga" nigdy się nie dochodzi.
verify: output
:::

:::predict
id: p_order
q: Pytania stoją w innej kolejności. Bohater ma 0 żyć. Co wypisze ten program?
code:
  let {{lives}} = 0;
  if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
options:
- {{msgGameOver}}
- {{msgCareful}}
- {{msgCareful}} / {{msgGameOver}}
answer: 2
tags:
- test_order
- -
- all_branches_run_kids
why:
- Nie. Pytanie "mniejsze niż 3" jest zadane pierwsze, a 0 jest mniejsze niż 3. Jest true, więc pytanie o 0 nigdy nie padnie.
- Tak. Wygrywa pierwsze pytanie true. Tutaj to "mniejsze niż 3", więc program wypisuje ostrzeżenie, choć gra jest skończona.
- Nie. Po pierwszym pytaniu true reszta jest pomijana. Wykonuje się tylko jeden blok.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem wypróbuj kolejno liczby 0, 2 i 5. Jaki tekst pojawia się za każdym razem?

## Śledź program

:::trace
id: tr_roads
q: Dla każdej liczby żyć: czy linia się wykonuje? Wpisz tak albo nie. Jedna kolumna na każdą liczbę.
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
vars: życia 0, życia 2, życia 5
rows:
- 3 | tak | nie | nie
- 5 | nie | tak | nie
- 7 | nie | nie | tak
explain: W każdej kolumnie wykonuje się dokładnie jedna linia. Dla 0 pierwsze pytanie jest true. Dla 2 pierwsze jest false, a drugie true. Dla 5 oba są false, więc wykonuje się `else`.
hint: Idź po pytaniach od góry dla liczby z kolumny i zatrzymaj się na pierwszym true. Tylko ten blok się wykonuje.
:::

## Uzupełnij luki

:::faded
id: fd_middle
q: Dokończ łańcuch. Środkowe pytanie zaczyna się od dwóch słów, które stoją po pierwszym bloku.
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } ___ ___ ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
answers:
- else
- if
explain: Środkowe pytanie to `else if`: jest zadawane tylko wtedy, gdy pierwsze miało odpowiedź false.
hint: Spójrz na koniec linii: blok się zamyka, potem stoi słowo oznaczające "w przeciwnym razie", a potem słowo, które zaczyna pytanie.
:::

## Teraz Ty

W edytorze są życia bohatera. Pod nimi napisz łańcuch z trzema drogami. Przy 0 żyć program wypisuje `{{msgGameOver}}`. Przy 1 lub 2 życiach wypisuje `{{msgCareful}}`. Przy 3 życiach lub więcej wypisuje `{{msgSafe}}`. Ma pojawić się dokładnie jedna linia. Testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
