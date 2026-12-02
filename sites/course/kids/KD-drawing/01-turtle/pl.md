---
title: Żółw rysuje linie
summary: Żółw chodzi po ekranie i zostawia ślad. Dawaj mu polecenia po kolei i narysuj kwadrat.
checks:
  check_square: Rysunek to kwadrat o boku 50, tak jak oczekiwany
---
**Cel.** Na końcu narysujesz kwadrat. Wystarczy wiedzieć, że {{program}} wykonuje polecenia po kolei, od góry do dołu.

**{{turtle}}** to mały bohater na ekranie. Idzie przed siebie i zostawia za sobą linię. Ty mówisz mu, co ma zrobić. Dwa polecenia wystarczą na początek.

* `{{forward}}(50);` żółw idzie 50 kroków przed siebie i rysuje linię.
* `{{right}}();` żółw obraca się w prawo o 90 stopni, w miejscu, i nic nie rysuje.

```oxs
{{forward}}(50);
{{right}}();
{{forward}}(30);
```

## Gdzie jest żółw?

Żółw ma {{position}}: dwie liczby. **x** mówi, jak daleko jest od lewej krawędzi, a **y**, jak daleko od górnej. Na początku stoi w punkcie x = 40, y = 40.

Żółw ma też {{direction}}: liczbę, która mówi, gdzie patrzy. Tak samo jest w Scratchu: 90 to w prawo, 180 w dół, 270 w lewo, a 0 w górę. Na początku żółw patrzy w prawo, czyli ma kierunek 90. Każde `{{right}}();` dodaje 90. Po 270 znów jest 0, bo pełny obrót to jedno okrążenie. Lewo to 270, a nie liczba z minusem: w tym kursie minusów nie ma.

## Przewidź

Najpierw przyjrzyj się, potem odpowiedz. Rysunki są narysowane naprawdę przez program, a nie ręcznie.

:::predict
id: p_pic
q: Który rysunek narysuje ten program?
code:
  {{forward}}(40);
  {{right}}();
  {{forward}}(30);
options:
- pic: {{forward}}(40); {{forward}}(30); || jedna prosta kreska w prawo
- pic: {{forward}}(40); {{right}}(); {{forward}}(30); || kreska w prawo, potem kreska w dół
- pic: {{forward}}(40); {{turnLeft}}(); {{forward}}(30); || kreska w prawo, potem kreska w górę
answer: 2
tags:
- turn_moves
- -
- turn_direction
verify: picture
explain: Żółw najpierw idzie w prawo. `{{right}}();` obraca go tak, że patrzy w dół, ale nic nie rysuje. Druga kreska idzie więc w dół.
why:
- Nie. Ten rysunek nie ma skrętu. Skręt `{{right}}();` niczego nie rysuje, ale zmienia kierunek, więc druga kreska nie idzie dalej w prawo.
- Tak. Pierwsza kreska idzie w prawo. Skręt obraca żółwia tak, że patrzy w dół, więc druga kreska idzie w dół.
- Nie. Program skręca w prawo, a nie w lewo. Żółw, który patrzy w prawo i skręca w prawo, patrzy w dół, a nie w górę.
:::

:::predict
id: p_pos
q: Na początku żółw stoi w x = 40 i y = 40. Jakie y ma na końcu tego programu?
code:
  {{forward}}(30);
  {{right}}();
  {{forward}}(20);
value: 60
tag: turn_moves
explain: Pierwsze polecenie przesuwa żółwia w prawo, więc x rośnie do 70, a y zostaje 40. Po skręcie żółw patrzy w dół, więc drugie polecenie zwiększa y o 20.
whyWrong: Jeśli wpisano 40, pominięto drugą linię: po skręcie idzie ona w dół, więc y rośnie o 20. Jeśli wpisano 70, pierwszą linię dodano do y: ona zmienia x, a nie y. Prześledź x, y i kierunek linia po linii.
:::

## Uruchom

Teraz sprawdź to samo naprawdę. Przepisz do edytora na dole strony program z początku lekcji (te trzy linie) i naciśnij **Uruchom**. Pomarańczowa kropka z kreską to żółw, a kreska pokazuje, gdzie patrzy.

## Śledź program

Wpisz, jak zmieniają się x, y i kierunek po każdej linii. Na początku: x = 40, y = 40, kierunek = 90.

:::trace
id: tr_turtle
tag: turn_direction
q: Śledź żółwia. Jakie wartości ma po wykonaniu każdej linii?
code:
  {{forward}}(50);
  {{right}}();
  {{forward}}(30);
  {{right}}();
vars: x, y, {{direction}}
sim: x, y, d
rows:
- 1 | 90 | =40 | =90
- 2 | =90 | =40 | 180
- 3 | =90 | 70 | =180
- 4 | =90 | =70 | 270
explain: Skręt zmienia tylko kierunek, a `{{forward}}(...)` zmienia tylko x albo y, zależnie od kierunku. Kierunek 90 to w prawo (x rośnie), kierunek 180 to w dół (y rośnie).
hint: Skręt zmienia kierunek, ale nie zmienia x ani y. Tylko `{{forward}}` zmienia x albo y, zależnie od kierunku: 90 to w prawo (x rośnie), 180 to w dół (y rośnie).
:::

## Przykład z planem

Kwadrat to cztery razy to samo: bok i skręt. Plan ma dwa kroki, a komentarz po `//` mówi, co robi każdy z nich. Komentarz jest tylko dla człowieka, komputer go pomija.

```oxs
// {{cPlan1}}
{{forward}}(50);
{{right}}();
// {{cPlan2}}
{{forward}}(50);
{{right}}();
```

Te cztery polecenia rysują dwa boki. Do kwadratu trzeba jeszcze dwóch.

## Uzupełnij luki

:::faded
id: fd_square
tag: missing_side
q: Dokończ kwadrat. W miejscu luk wpisz brakujące polecenie i brakującą liczbę.
code:
  {{forward}}(50);
  {{right}}();
  {{forward}}(50);
  ___();
  {{forward}}(50);
  {{right}}();
  {{forward}}(___);
  {{right}}();
answers:
- {{right}}
- 50
explain: Każdy bok ma tę samą długość, 50, i po każdym boku jest skręt.
hint: Każdy bok ma tę samą długość, 50, a po każdym boku jest ten sam skręt `{{right}}();`. Sprawdź, której linii wzoru brakuje w luce.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_rect
tag: forgot_turn
q: Ułóż polecenia tak, żeby żółw narysował prostokąt: najpierw długi bok 60, potem krótki 30, potem znów długi i znów krótki. Po każdym boku skręt. Użyj strzałek przy linii albo Alt i strzałek.
lines:
  {{forward}}(60);
  {{right}}();
  {{forward}}(30);
  {{right}}();
  {{forward}}(60);
  {{right}}();
  {{forward}}(30);
  {{right}}();
explain: Wzór to bok, skręt, bok, skręt. Dwie linie `{{forward}}(60);` są takie same, więc można je zamienić miejscami.
hint: Wzór to bok, skręt, bok, skręt. Dwa boki nigdy nie stoją obok siebie bez skrętu, a pierwsza linia to bok.
:::

## Zmień i zobacz

Wpisz w edytorze program z przykładu z planem i zmień każde 50 na 80. Uruchom go. Co się stało z rysunkiem? Potem zmień jedno `{{right}}();` na `{{turnLeft}}();` i znów uruchom.

## Teraz Ty

Narysuj kwadrat o boku 50. Żółw zaczyna tam, gdzie zawsze, i idzie w prawo. Po każdym boku skręć w prawo (`{{right}}();`). Gdy naciśniesz **Sprawdź odpowiedzi**, zobaczysz swój rysunek obok oczekiwanego.
