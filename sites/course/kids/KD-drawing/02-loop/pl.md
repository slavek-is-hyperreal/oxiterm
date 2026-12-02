---
title: Powtarzaj polecenia pętlą
summary: Zamiast pisać to samo osiem razy, napisz to raz i powiedz, ile razy ma się powtórzyć.
checks:
  check_stairs: Rysunek to schody z sześciu stopni, tak jak oczekiwany
  check_loop: Program używa pętli for
---
**Cel.** Narysujesz schody pętlą. Potrzebne jest tylko to, co z lekcji o żółwiu: `{{forward}}`, `{{right}}`, `{{turnLeft}}` i kierunki.

W poprzedniej lekcji kwadrat to było osiem poleceń: cztery razy to samo. Od tego jest **{{loop}}**: powtarza polecenia, a Ty piszesz je tylko raz.

```oxs
for (const i of range(0, 4)) {
  {{forward}}(50);
  {{right}}();
}
```

* `for` znaczy: powtarzaj. Obiegów pętli jest tyle, ile liczb w `range(0, 4)`: 0, 1, 2 i 3. Czyli cztery. Ostatnia liczba, 4, już się nie liczy.
* Słowa `const i of` przepisuj na razie tak, jak są: tak zapisuje się pętlę.
* Polecenia w nawiasach `{ }` to {{loopBody}}. Pętla wykonuje je przy każdym obiegu.
* `i` to licznik obiegów: w pierwszym obiegu ma 0, w drugim 1, i tak dalej. Na razie go nie używamy.

## Przewidź

:::predict
id: p_rounds
q: Który rysunek narysuje ta pętla?
code:
  for (const i of range(0, 3)) {
    {{forward}}(30);
    {{right}}();
  }
options:
- pic: {{forward}}(30); {{right}}(); || jedna krótka kreska w prawo
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || trzy boki, czyli kwadrat bez ostatniego boku
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || cztery boki, czyli cały kwadrat
answer: 2
tags:
- body_once
- -
- range_end_excluded
verify: picture
explain: `range(0, 3)` to liczby 0, 1 i 2, czyli trzy obiegi. Trzy razy bok i skręt dają trzy boki.
why:
- Nie. Pętla powtarza wszystko, co jest w nawiasach `{ }`, tyle razy, ile liczb jest w `range`, a nie tylko raz. Tu obiegi są trzy.
- Tak. `range(0, 3)` to liczby 0, 1 i 2, czyli trzy obiegi. Każdy obieg to bok i skręt, więc powstają trzy boki.
- Nie. Cztery boki byłyby przy `range(0, 4)`. Ostatnia liczba zakresu się nie liczy, więc `range(0, 3)` daje tylko trzy obiegi.
:::

:::predict
id: p_count
q: Ile obiegów zrobi pętla `for (const i of range(2, 5))`?
value: 3
tag: range_end_excluded
explain: Liczby to 2, 3 i 4. Liczba 5 się nie liczy. Liczba obiegów to 5 minus 2.
whyWrong: Jeśli wpisano 4, policzono 5 minus 2 plus 1, jakby koniec zakresu też się liczył. Liczby to 2, 3 i 4: ostatnia liczba zakresu, 5, się nie liczy, więc pętla robi 5 minus 2 obiegi.
:::

## Uruchom

Przepisz pętlę z początku lekcji do edytora i naciśnij **Uruchom**. To jest kwadrat z poprzedniej lekcji, ale zapisany w trzech liniach. Czy rysunek zgadza się z tym, co przewidziano?

## Śledź pętlę

Tabela ma jeden wiersz na obieg: wartości po ostatniej linii ciała pętli. Na początku: x = 40, y = 40, kierunek = 90.

:::trace
id: tr_loop
tag: range_end_excluded
q: Śledź żółwia w pętli. Jakie wartości ma po każdym obiegu?
code:
  for (const i of range(0, 3)) {
    {{forward}}(40);
    {{right}}();
  }
vars: i, x, y, {{direction}}
sim: i, x, y, d
rows:
- 3 | =0 | 80 | =40 | =180
- 3 | =1 | =80 | 80 | =270
- 3 | =2 | 40 | =80 | 0
explain: Obieg 0 idzie w prawo, obieg 1 w dół, obieg 2 w lewo. Po trzecim skręcie kierunek to 0, czyli w górę.
hint: Jeden wiersz to jeden obieg. Po boku skręt zmienia kierunek, więc każdy obieg idzie w inną stronę: w prawo, w dół, w lewo. Pętla kończy się przed ostatnią liczbą zakresu.
:::

## Przykład z planem

Pętla ma dwa kroki planu: ile razy i co powtarzać.

```oxs
// {{cLoop1}}
for (const i of range(0, 4)) {
  // {{cLoop2}}
  {{forward}}(50);
  {{right}}();
}
```

## Uzupełnij luki

:::faded
id: fd_loop
tag: range_end_excluded
q: Narysuj kwadrat o boku 30. Uzupełnij pętlę.
code:
  for (const i of range(0, ___)) {
    {{forward}}(___);
    ___();
  }
answers:
- 4
- 30
- {{right}}
explain: Kwadrat ma 4 boki, więc 4 obiegi. Każdy obieg: bok i skręt.
hint: Pierwsza luka to liczba boków kwadratu (koniec zakresu), druga to długość boku, a trzecia to skręt.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_loop
tag: body_once
q: Ułóż pętlę, która rysuje kwadrat o boku 50. Nawias zamykający kończy ciało pętli.
lines:
  for (const i of range(0, 4)) {
    {{forward}}(50);
    {{right}}();
  }
explain: Najpierw `for`, potem ciało pętli, a na końcu nawias zamykający.
hint: Linia z `for` otwiera pętlę, polecenia jednego obiegu idą w nawiasach, a nawias zamykający jest ostatnią linią.
:::

## Zmień i zobacz

Zmień w kwadracie `range(0, 4)` na `range(0, 3)`, a potem na `range(0, 8)`. Uruchom za każdym razem. Co dzieje się z rysunkiem przy ośmiu obiegach i dlaczego?

## Teraz Ty

Narysuj schody z sześciu stopni. Jeden stopień to: 10 w prawo, skręt w prawo, 10 w dół, skręt w lewo. Użyj pętli. Sam rysunek nie powie, czy użyto pętli, więc drugi test sprawdza, czy w programie jest `for`.
