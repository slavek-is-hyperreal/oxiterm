---
title: Co najwyżej, co najmniej
summary: Czy liczba graniczna jest wliczona, czy nie? Poznaj znaki mniejsze lub równe oraz większe lub równe i sprawdź liczby na brzegu.
checks:
  check_ticket_1: Dwunastolatek dostaje bilet ulgowy
  check_ticket_2: Trzynastolatek dostaje bilet normalny
  check_ticket_3: Sześćdziesięciopięciolatek dostaje bilet senior
  check_ticket_4: Sześćdziesięcioczterolatek dostaje bilet normalny
---
**Cel.** Na końcu potrafisz wliczyć albo pominąć liczbę graniczną zakresu i sprawdzasz ją celowo.

**Potrzebujesz:** porównań ze znakami `<` i `>` oraz `else if` z wcześniejszych lekcji. W szkole znaki "co najwyżej" i "co najmniej" zapisuje się `≤` i `≥`. Na klawiaturze programisty takich klawiszy nie ma. Program zapisuje je dwoma znakami.

Kino w salonie gier sprzedaje bilety według wieku. Bilet ulgowy jest dla dzieci **do 12 lat**. Bilet senior jest dla osób **od 65 lat**. Czy 12 i 65 są w środku, czy na zewnątrz? Decyduje znak. Dwa nowe znaki: {{ps:<=}}. {{ps:>=}}. Zwykłymi słowami: `<=` to "co najwyżej", a `>=` to "co najmniej".

Różnicę dla liczby 12 pokazuje tabela. Wartość true oznacza, że liczba jest wliczona.

| wiek | 11 | 12 | 13 |
|---|---|---|---|
| `{{age}} < 12` | true | false | false |
| `{{age}} <= 12` | true | true | false |

```oxs
// {{cAgeNow}}
let {{age}} = 12;
// {{cDecide}}
if ({{age}} <= 12) {
  {{show}}("{{msgChild}}");
} else if ({{age}} >= 65) {
  {{show}}("{{msgSenior}}");
} else {
  {{show}}("{{msgNormal}}");
}
```

Błędy zdarzają się na **granicy**: dokładnie przy 12 i dokładnie przy 65. Dlatego te liczby sprawdza się celowo, razem z liczbą obok (13, 64).

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos `{{age}} <= 12`?
options:
- {{age}} jest mniejsze lub równe 12
- {{age}} jest mniejsze niż 12
- {{age}} jest co najmniej 12
answer: 1
tags:
- -
- boundary_equal
- sign_direction
why:
- Tak. Znak to "mniejsze niż" z dopisanym znakiem równości, więc liczy się też samo 12: "co najwyżej 12".
- Nie. To jest `<`, które pomija 12. Przy `<=` liczba 12 jest w środku.
- Nie. "Co najmniej 12" to `>=`. Znak `<=` wskazuje w drugą stronę: 12 albo mniej.
explain: `<=` czytamy "mniejsze lub równe", a `>=` czytamy "większe lub równe".
:::

:::predict
id: p_boundary
q: Bohater ma dokładnie 12 lat. Co wypisze ten program?
code:
  let {{age}} = 12;
  {{show}}(`${{{age}} <= 12}`);
  {{show}}(`${{{age}} < 12}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- boundary_equal
- -
- boundary_equal
why:
- Nie. `<` pomija granicę: 12 nie jest mniejsze niż 12, więc druga odpowiedź to false.
- Tak. Przy `<=` liczba 12 się liczy, więc true. Przy `<` się nie liczy, więc false.
- Nie. 12 jest "mniejsze lub równe" 12, bo jest równe. Pierwsza odpowiedź to więc true.
verify: output
:::

:::predict
id: p_senior
q: Gość ma dokładnie 65 lat. Co wypisze ten program?
code:
  let {{age}} = 65;
  {{show}}(`${{{age}} >= 65}`);
  {{show}}(`${{{age}} > 65}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- boundary_equal
- -
- boundary_equal
why:
- Nie. `>` pomija granicę: 65 nie jest większe niż 65, więc druga odpowiedź to false.
- Tak. `>=` wlicza 65 (true), a `>` je pomija (false).
- Nie. 65 jest "większe lub równe" 65, bo jest równe. Pierwsza odpowiedź to więc true.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem wypróbuj kolejno wiek 11, 13, 64 i 65. Jaki bilet pojawia się za każdym razem?

## Śledź program

:::trace
id: tr_ticket
q: Dla każdego wieku: czy linia się wykonuje? Wpisz tak albo nie. Jedna kolumna na każdy wiek.
code:
  let {{age}} = 12;
  if ({{age}} <= 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} >= 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
vars: wiek 12, wiek 13, wiek 65
rows:
- 3 | tak | nie | nie
- 5 | nie | nie | tak
- 7 | nie | tak | nie
explain: 12 mieści się w pierwszym pytaniu dzięki `<=`. 13 jest poza oboma pytaniami. 65 mieści się w drugim pytaniu dzięki `>=`.
hint: Idź po pytaniach od góry dla wieku z kolumny i zatrzymaj się na pierwszym true. Pamiętaj, że liczby graniczne 12 i 65 są wliczone.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_ticket
q: Ułóż linie w kolejności. Zasady: najpierw wiek, a pytanie o dziecko jest zadane przed pytaniem o seniora.
lines:
  let {{age}} = 12;
  if ({{age}} <= 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} >= 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
explain: Nazwa musi istnieć, zanim ją użyjemy. Potem łańcuch idzie od pierwszego pytania do ostatniej drogi, czyli `else`.
hint: Najpierw wiek. Potem `if` z blokiem, potem `else if` z blokiem, potem `else` z blokiem i zamykający nawias.
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Dokończ łańcuch. Bilet ulgowy jest do 12 lat, bilet senior od 65 lat. Obie liczby graniczne są wliczone.
code:
  let {{age}} = 30;
  if ({{age}} ___ 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} ___ 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
answers:
- <=
- >=
explain: "Do 12" wlicza 12, więc `<=`. "Od 65" wlicza 65, więc `>=`.
hint: Obie liczby graniczne należą do swojej grupy, więc oba znaki wliczają przypadek równości. Pierwszy znak wskazuje mniejsze liczby, drugi większe.
:::

## Teraz Ty

W edytorze jest wiek gościa. Pod nim napisz łańcuch z trzema drogami. Do 12 lat: `{{msgChild}}`. Od 65 lat: `{{msgSenior}}`. Wszyscy pozostali: `{{msgNormal}}`. Ma pojawić się dokładnie jedna linia. Testy wypróbowują wiek 12, 13, 65 i 64: dokładnie na granicach. Zmieniają oznaczoną linię (kończy się na `// {{input}}`). Potem naciśnij **Sprawdź odpowiedzi**.
