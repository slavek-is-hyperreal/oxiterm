---
title: Łączenie dwóch planów
summary: Połącz filtr i akumulator, żeby dodać tylko liczby, które pasują do reguły.
checks:
  check_10: Dla liczb od 1 do 10 program pokazuje 18 (3 + 6 + 9)
  check_2: Dla liczb od 1 do 2 pokazuje 0
  check_9: Dla liczb od 1 do 9 pokazuje 18, wraz z ostatnią liczbą
  check_12: Dla liczb od 1 do 12 pokazuje 30
---
**Cel.** Każdy plan osobno jest łatwy. Trudne, i dobrze znane jako kłopot początkujących, jest złożenie ich **razem** w jednym programie. W tej lekcji rozwiążesz zadanie, którego nie widziano, najpierw nazywając jego plany i podcele, a dopiero potem pisząc linie.

**Zadanie.** Dodaj tylko te liczby od 1 do `{{n}}`, które dzielą się przez 3. Dla `{{n}}` równego 10 to 3 + 6 + 9 = 18.

**Nazwij plany.** "Dodaj" to **{{accumulator}}** (lekcja A1.3): suma, która startuje od 0. "Tylko liczby podzielne przez 3" to **{{filter}}** (lekcja A1.4): `if` z `%`. Pasują do siebie tak: filtr jest w pętli, a zmiana akumulatora jest w filtrze.

```oxs
let {{n}} = 10;
// {{cGoal1}}
let {{total}} = 0;
// {{cGoal2}}
for (const {{i}} of range(1, {{n}} + 1)) {
  // {{cGoalFilter}}
  if ({{i}} % 3 === 0) {
    {{total}} = {{total}} + {{i}};
  }
}
// {{cGoal3}}
{{show}}(`{{msgSumDivisible}}${{{total}}}`);
```

Porównaj zmianę sumy z licznikiem z lekcji A1.4: licznik dodaje `1`, akumulator dodaje **samą liczbę**. To jedno słowo oddziela "ile liczb pasuje" od "ile wynosi ich suma".

## Przewidź

:::predict
id: p_plans
q: Które dwa plany łączysz, żeby dodać tylko liczby parzyste od 1 do 10?
options:
- licznik i filtr
- akumulator i filtr
- sam akumulator
answer: 2
tags:
- counted_not_summed
- -
- summed_all
why:
- Licznik powie, ile jest liczb parzystych (5), a nie ile wynosi ich suma (30). Żeby dostać sumę, trzeba dodawać same liczby.
- Zgadza się. Akumulator trzyma bieżącą sumę, a filtr przepuszcza do linii dodającej tylko liczby parzyste. Każdy plan robi jedną robotę.
- Sam akumulator dodaje każdą liczbę, parzystą i nieparzystą. Coś musi zatrzymać nieparzyste, i to robi filtr, czyli `if` w pętli.
explain: "Dodaj" wskazuje akumulator, "tylko te, które pasują do reguły" wskazuje filtr. Nazwanie planów najpierw mówi, jakich linii będziesz potrzebować.
:::

:::predict
id: p_run
q: Co wypisze ten program?
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 7)) {
    if ({{i}} % 2 === 0) {
      {{total}} = {{total}} + {{i}};
    }
  }
  {{show}}(`${{{total}}}`);
options:
- 12
- 21
- 3
answer: 1
tags:
- -
- summed_all
- counted_not_summed
why:
- Zgadza się. Liczby od 1 do 6 przechodzą filtr, jeśli są parzyste: 2, 4 i 6. Ich suma to 12.
- To suma WSZYSTKICH liczb od 1 do 6. Dodawanie jest wewnątrz `if`, więc nieparzyste nigdy nie są dodawane.
- To liczba tych, które przechodzą filtr (2, 4 i 6: trzy). Linia dodaje liczbę `{{i}}`, a nie 1, więc wynik jest sumą, a nie liczbą sztuk.
verify: output
explain: Filtr przepuszcza 2, 4 i 6, a akumulator dodaje same liczby: 2 + 4 + 6 = 12.
:::

## Wypełnij tabelę

:::trace
id: tr_combo
q: Wpisz wartości po każdej wykonanej linii. Filtr zostawia tylko liczby nieparzyste.
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 5)) {
    if ({{i}} % 2 === 1) {
      {{total}} = {{total}} + {{i}};
    }
  }
vars: {{i}}, {{total}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | =0
- 4 | =1 | 1
- 2 | 2 | =1
- 3 | =2 | =1
- 2 | 3 | =1
- 3 | =3 | =1
- 4 | =3 | 4
- 2 | 4 | =4
- 3 | =4 | =4
slip: Sumę zmieniają tylko wiersze linii 4, a linia 4 wykonuje się tylko wtedy, gdy linia 3 znalazła liczbę nieparzystą (reszta 1). Dla 2 i 4 test jest fałszywy, więc suma zostaje, jaka była; dla 1 i 3 dodaje samą liczbę.
explain: Nieparzyste to 1 i 3. Linia 4 dodaje 1 (suma 1), a potem 3 (suma 4). Dla 2 i 4 filtr zatrzymuje rundę, więc suma się nie zmienia.
:::

## Ułóż linie w kolejności

Komentarze to podcele. Ułóż każdą linię po komentarzu, do którego należy.

:::parsons
id: ps_plans
q: Ułóż linie w kolejności, która działa: program dodaje liczby parzyste od 1 do 6.
lines:
  // {{cGoal1}}
  let {{total}} = 0;
  // {{cGoal2}}
  for (const {{i}} of range(1, 7)) {
    // {{cGoalFilter}}
    if ({{i}} % 2 === 0) {
      {{total}} = {{total}} + {{i}};
    }
  }
  // {{cGoal3}}
  {{show}}(`{{msgTotal}}${{{total}}}`);
slip: Czytaj etykiety jak listę kroków i stawiaj kod po jego etykiecie. Etykieta filtra stoi w pętli, a linia dodająca stoi w filtrze. Wynik pokazujemy po zamknięciu pętli.
explain: Podcel 1 startuje sumę, podcel 2 otwiera pętlę, etykieta filtra otwiera `if` w niej, a zmiana sumy idzie do wnętrza `if`. Dwie zamykające klamry idą od wewnętrznej, a wynik jest pokazany na końcu.
:::

## Uzupełnij luki

:::faded
id: fd_combo
q: Uzupełnij linię zmiany tak, żeby program dodawał liczby parzyste do sumy.
code:
  let {{n}} = 6;
  let {{total}} = 0;
  for (const {{i}} of range(1, {{n}} + 1)) {
    if ({{i}} % 2 === 0) {
      ___ = ___ + ___;
    }
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- {{total}}
- {{total}}
- {{i}}
slip: Linia zapisuje nową wartość w sumie, więc pierwsza luka to sama suma. Po prawej stronie zostaje stara suma (druga luka) i dochodzi liczba z tej rundy (trzecia luka), a nie 1.
explain: To zmiana akumulatora: `{{total}} = {{total}} + {{i}}`, ustawiona wewnątrz filtra. Dla `{{n}}` równego 6 program wypisze {{msgTotal}}12.
:::

## Teraz Ty

Kod startowy zapisuje liczbę w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz. Dodaj liczby od 1 do `{{n}}`, które dzielą się przez 3, i pokaż sumę jako `{{msgSumDivisible}}` i liczbę. Najpierw nazwij dwa plany i podcele (przykład wyżej jest Twoim wzorem, z inną regułą), a potem napisz linie. Naciśnij **Sprawdź odpowiedzi**. Jeśli wynik to 3 zamiast 18, liczono sztuki: linia ma dodawać samą liczbę.
