---
title: Nowa wartość zastępuje starą
summary: Zmienna może dostać nową wartość, a stara przepada. Zabierz życie, dodaj punkty i śledź tabelę.
checks:
  check_hit_1: Dla 3 żyć i 0 punktów, po jednym ciosie i jednej monecie, program wypisuje 2 życia i 10 punktów
  check_hit_2: Dla 5 żyć i 20 punktów wypisuje 4 życia i 30 punktów
---
**Cel.** Na końcu potrafisz zmienić to, co pamięta zmienna, i wiesz, że stara wartość przepada.

**Potrzebujesz:** zmiennych i szablonów z lekcji 2 i 3 oraz małych liczb całkowitych: 3 - 1 = 2, 0 + 10 = 10. W tym kursie nie pojawiają się liczby ujemne.

W grze życia i punkty ciągle się zmieniają. Zmienna nie jest stała: linia może **zapisać nową wartość** pod nazwą, która już istnieje. To się nazywa **przypisanie**. Zwróć uwagę, że za drugim razem nie ma `let`: nazwa już istnieje.

```oxs
// {{cStart}}
let {{lives}} = 3;
// {{cHit}}
{{lives}} = {{lives}} - 1;
// {{cShowLeft}}
{{show}}(`{{msgLivesLeft}}${{{lives}}}`);
```

Dwa nowe znaki: {{ps:-}} oraz {{ps:+}}. I jeszcze raz `=`: {{ps:=}}. Druga linia mówi więc: "{{lives}} staje się {{lives}} minus 1".

W matematyce "{{lives}} = {{lives}} - 1" byłoby niemożliwe. Tutaj to **nie** jest zdanie, które twierdzi, że coś jest prawdą. To polecenie, wykonywane w trzech krokach:

1. weź wartość, która jest zapisana teraz (3),
2. policz z nią działanie (3 - 1 = 2),
3. zapisz wynik pod tą samą nazwą. **Stara wartość** przepada.

| po linii | {{lives}} teraz | stara wartość |
|---|---|---|
| 1 | 3 | jeszcze nie ma |
| 2 | 2 | 3, przepadła |

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos linię `{{lives}} = {{lives}} - 1;`?
options:
- {{lives}} staje się {{lives}} minus 1
- {{lives}} jest równe {{lives}} minus 1
- {{lives}} minus 1 staje się {{lives}}
answer: 1
tags:
- -
- equation
- equation
why:
- Tak. Nowa wartość (stara wartość minus 1) trafia do nazwy po lewej.
- Nie. To czyta `=` jak twierdzenie, a takie twierdzenie nigdy nie byłoby prawdziwe. Tu `=` jest poleceniem, które zapisuje wartość.
- Nie. Kierunek jest odwrócony. Działanie jest po prawej, a jego wynik trafia do nazwy po lewej.
explain: Najpierw liczy się prawa strona, z wartością, która jest zapisana teraz. Potem wynik trafia na lewą stronę.
:::

:::predict
id: p_copy
q: Co wypisze ten program? Pierwsza liczba to `{{record}}`, druga to `{{points}}`.
code:
  let {{points}} = 1;
  let {{record}} = {{points}};
  {{points}} = 5;
  {{show}}(`${{{record}}} ${{{points}}}`);
options:
- 1 5
- 5 5
- 1 1
answer: 1
tags:
- -
- b_follows_a
- old_value_kept
why:
- Tak. Linia 2 kopiuje wartość 1 do {{record}}. Linia 3 zmienia tylko {{points}}. {{record}} zachowuje kopię.
- Nie. {{record}} nie poszło za {{points}}. Linia 2 skopiowała wartość raz i na tym koniec. Późniejsza zmiana {{points}} nie dociera do {{record}}.
- Nie. {{points}} dostało w linii 3 nową wartość i nowa zastąpiła starą. Stara wartość 1 przepadła z {{points}}.
verify: output
:::

:::predict
id: p_twice
q: Co wypisze ten program?
code:
  let {{lives}} = 3;
  {{lives}} = {{lives}} - 1;
  {{lives}} = {{lives}} - 1;
  {{show}}(`${{{lives}}}`);
options:
- 1
- 2
- błąd, bo {{lives}} nie może być równe {{lives}} - 1
answer: 1
tags:
- -
- old_value_kept
- equation
why:
- Tak. Po linii 2 jest 2. Linia 3 startuje od 2, a nie od 3: 2 - 1 = 1.
- Nie. To byłaby dobra odpowiedź po jednym ciosie. Ale linia 3 pracuje z tym, co jest zapisane teraz, czyli 2, więc drugi cios daje 1.
- Nie. To nie jest twierdzenie, że obie strony są równe. To polecenie i komputer po prostu je wykonuje.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem dopisz drugą linię, która zabiera życie, i uruchom jeszcze raz. Sprawdź, czy widać o jedno życie mniej.

## Śledź program

Tabela pokazuje, co jest zapisane po każdej linii. Nowa wartość zastępuje starą w swoim wierszu.

:::trace
id: tr_hits
q: Wypełnij tabelę. Co jest zapisane po wykonaniu każdej linii?
code:
  let {{lives}} = 3;
  let {{points}} = 0;
  {{lives}} = {{lives}} - 1;
  {{points}} = {{points}} + 10;
  {{lives}} = {{lives}} - 1;
vars: {{lives}}, {{points}}
rows:
- 1 | 3 | -
- 2 | =3 | 0
- 3 | 2 | =0
- 4 | =2 | 10
- 5 | 1 | =10
explain: Każde przypisanie zmienia tylko nazwę po swojej lewej stronie. Druga nazwa zachowuje wartość. Stara wartość przepada.
hint: Każdy wiersz pokazuje, co jest zapisane po tej linii. W wierszu zmienia się tylko jedna nazwa, ta po lewej stronie `=`. Druga powtarza wiersz powyżej.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_hit
q: Ułóż linie tak, żeby program wypisał życia przed ciosem (3) i po nim (2).
lines:
  let {{lives}} = 3;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
  {{lives}} = {{lives}} - 1;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
explain: Pierwsze `{{show}}` musi stać przed ciosem, żeby zobaczyć 3, a drugie po nim, żeby zobaczyć 2. Nazwa musi istnieć, zanim jakaś linia jej użyje.
hint: Najpierw trzeba utworzyć nazwę. Potem pierwsza linia stanu, potem cios, potem druga linia stanu.
:::

## Uzupełnij luki

:::faded
id: fd_points
q: Dokończ program, żeby dodał 10 punktów dwa razy i wypisał 20.
code:
  let {{points}} = 0;
  {{points}} = ___ + 10;
  ___ = {{points}} + 10;
  {{show}}(`{{msgPoints}}${{{points}}}`);
answers:
- {{points}}
- {{points}}
explain: Po obu stronach jest ta sama nazwa: lewa strona mówi, gdzie trafi wynik, a prawa, od której wartości zacząć.
hint: Obie luki potrzebują tej samej nazwy: tej, która zbiera punkty. Prawa strona używa wartości zapisanej teraz.
:::

## Teraz Ty

W edytorze są dwie zmienne: życia i punkty. Bohater dostaje jeden cios, więc życia maleją o 1. Potem bohater podnosi monetę, więc punkty rosną o 10. Napisz te dwie zmiany, a potem dwie linie, które wypisują `{{msgLivesLeft}}` i życia oraz `{{msgPoints}}` i punkty. Testy zmieniają dwie oznaczone linie (kończą się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
