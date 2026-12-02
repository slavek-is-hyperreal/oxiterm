---
title: Rysowanie na płótnie: współrzędne i pętle
summary: Program dostaje płótno, rysuje prostokąty w obliczonych miejscach i układa z dwóch pętli szachownicę.
checks:
  check_board: Rysunek to szachownica 8 na 8, tak jak oczekiwana
---
**Cel.** Narysujesz szachownicę. Potrzebujesz pętli `for` z `range` (A1.2) oraz `if` z resztą z dzielenia `%` (A1.4). Linie `import`, `export function main(...): void` i nawiasy wokół nich to scena, na której gra program: na razie przepisuj je tak, jak są, a wyjaśni je dopiero osobna lekcja o funkcjach.

Program nie ma dostępu do ekranu, dopóki go nie dostanie. Dostaje go przez `main`, tak jak każde {{capability}}: `main(plotno: Canvas)`, a typ `Canvas` pochodzi z `import { Canvas } from "host:canvas";`. {{canvas}} ma stałą liczbę pikseli i rysuje w nim ta sama liczba na każdym komputerze: ten sam program daje te same piksele, więc rysunek można sprawdzić maszynowo.

**{{coordinates}}** to dwie liczby: `x` od lewej krawędzi i `y` od **górnej**, w dół. Punkt (0, 0) jest w lewym górnym rogu. Domyślne płótno ma 160 na 100 {{pixel}}i.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  {{canvasVar}}.rect(10, 20, 50, 30, {{canvasVar}}.rgb(200, 60, 40), true);
  {{canvasVar}}.circle(100.0, 50.0, 20.0, {{canvasVar}}.rgb(40, 90, 200), false);
}
```

* `rgb(r, g, b)` robi kolor z trzech liczb 0..255. `clear(kolor)` maluje całe płótno.
* `rect(x, y, {{widthVar}}, wys, kolor, true)` rysuje wypełniony prostokąt, a `false` tylko obrys. `circle(x, y, r, kolor, wypełnij)` rysuje koło. Współrzędne to `f64`, ale liczba całkowita `i32` wchodzi tam bez `as` (lekcja o liczbach: bezstratne poszerzenie).

## Przewidź

:::predict
id: p_origin
q: W programie z przykładu prostokąt ma `rect(10, 20, 50, 30, ...)`. Gdzie jest jego lewy górny róg?
options:
- 10 od lewej krawędzi i 20 od górnej
- 20 od lewej krawędzi i 10 od górnej
- 10 od lewej krawędzi i 20 od dolnej
answer: 1
tags:
- -
- origin_corner
- origin_corner
explain: Pierwsza liczba to x (od lewej), druga to y, liczone w dół od górnej krawędzi. W grafice komputerowej y rośnie w dół.
why:
- Tak. Pierwsza liczba to `x`, liczone od lewej krawędzi, a druga to `y`, liczone w dół od górnej krawędzi.
- Nie. To zamienione liczby. Pierwszy argument to zawsze `x`, a drugi `y`: w `rect(10, 20, ...)` dziesiątka to `x`.
- Nie. Tak liczy się `y` na wykresie w matematyce. Na płótnie `y` rośnie w dół, a punkt (0, 0) jest w lewym górnym rogu.
:::

:::predict
id: p_mod
q: Ile to jest `7 % 2`? ({{ps:%}}.)
value: 1
tag: board_colors
explain: 7 dzieli się przez 2 jako 3 razy po 2 i zostaje 1. Liczba parzysta daje resztę 0, nieparzysta 1.
whyWrong: 7 dzieli się przez 2 jako 3 razy po 2 i zostaje 1: `%` daje właśnie tę resztę, a nie wynik dzielenia (3). Liczba parzysta daje resztę 0, a nieparzysta resztę 1.
:::

## Śledź współrzędne

Pola idą co 12 pikseli od `x0 = 32`. Policz kolejne pozycje tak, jak zrobi to program.

:::trace
id: tr_xs
tag: cell_offset
q: Wpisz wartości po każdej linii.
code:
  const x0 = 32;
  const {{widthVar}} = 12;
  const x1 = x0 + 1 * {{widthVar}};
  const x2 = x0 + 2 * {{widthVar}};
vars: x0, {{widthVar}}, x1, x2
rows:
- 1 | 32 | - | - | -
- 2 | =32 | 12 | - | -
- 3 | =32 | =12 | 44 | -
- 4 | =32 | =12 | =44 | 56
explain: Każda następna kolumna pól zaczyna się o szerokość pola dalej: 32, 44, 56.
hint: Każda następna kolumna zaczyna się o pełną szerokość pola dalej niż poprzednia: kolumna numer 2 zaczyna się w `x0 + 2 * {{widthVar}}`, a nie w `x0 + {{widthVar}}`.
:::

## Przykład z planem

Plan szachownicy: (1) dwie pętle po wierszach i kolumnach, (2) warunek na ciemne pole, (3) prostokąt w obliczonym miejscu. Ten przykład rysuje trójkątny wzór z pól: pole jest ciemne, gdy kolumna nie jest większa od wiersza.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  const {{dark}} = {{canvasVar}}.rgb(40, 40, 60);
  // {{cBoard1}}
  for (const {{row}} of range(0, 5)) {
    for (const {{column}} of range(0, 5)) {
      // {{cBoard2}}
      if ({{column}} <= {{row}}) {
        // {{cBoard3}}
        {{canvasVar}}.rect(10 + {{column}} * 12, 10 + {{row}} * 12, 12, 12, {{dark}}, true);
      }
    }
  }
}
```

## Uzupełnij luki

:::faded
id: fd_board
tag: board_colors
q: Warunek szachownicy: pole jest ciemne, gdy suma wiersza i kolumny jest parzysta.
code:
  const {{row}} = 3;
  const {{column}} = 4;
  if (({{row}} + {{column}}) ___ 2 === ___) {
  }
answers:
- %
- 0
explain: Reszta z dzielenia przez 2 równa się 0, gdy liczba jest parzysta.
hint: Szachownica zależy od sumy wiersza i kolumny, a nie od samej kolumny. Gdy suma jest parzysta, reszta z dzielenia przez 2 to 0.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_board
tag: board_incomplete
q: Ułóż pętle tak, żeby wiersze były na zewnątrz, kolumny w środku, a prostokąt w warunku.
lines:
  for (const {{row}} of range(0, 8)) {
    for (const {{column}} of range(0, 8)) {
      if (({{row}} + {{column}}) % 2 === 0) {
        {{canvasVar}}.rect(32 + {{column}} * 12, 2 + {{row}} * 12, 12, 12, {{dark}}, true);
      }
    }
  }
explain: Zewnętrzna pętla wybiera wiersz, wewnętrzna kolumnę, a rysowanie jest w najgłębszym bloku.
hint: Zewnętrzna pętla idzie po wierszach, wewnętrzna po kolumnach, a `rect` jest w najgłębszym bloku, w środku `if`.
:::

## Zmień i zobacz

Wpisz przykład z planem i zmień `<=` na `>=`, a potem rozmiar pola 12 na 8. Uruchom. Jak zmienia się wzór i które liczby trzeba było zmienić we wszystkich czterech miejscach?

## Teraz Ty

Uzupełnij kod startowy: dwie pętle po 8 obiegów i prostokąt 12 na 12 w ciemnych polach szachownicy, której lewy górny róg jest w (32, 2). Ciemne jest pole (0, 0), a potem co drugie.
