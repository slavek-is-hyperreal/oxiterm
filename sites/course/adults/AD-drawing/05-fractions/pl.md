---
title: Ułamki na płótnie: f64 i as
summary: Liczby całkowite i liczby z ułamkiem to różne typy. Zobacz, dlaczego 3 / 4 to 0, i narysuj paski postępu przez as f64.
checks:
  check_bars: Rysunek ma dwa paski postępu, wypełnione w 3 z 4 i w 1 z 8, tak jak oczekiwany
---
**Cel.** Narysujesz dwa paski postępu i dowiesz się, dlaczego `3 / 4` to `0` i jak naprawia to `as f64`. Potrzebujesz rysowania z AD.1. To krótka lekcja, na której opierają się dalsze lekcje rysowania.

Są dwie rodziny liczb. Liczba całkowita (`i32`) nie ma części po przecinku. Liczba z ułamkiem (`f64`) ją ma i zapisuje się ją z kropką: `0.75`, `100.0`. Jedno działanie nigdy nie miesza tych dwóch rodzin. Słowo `as` robi {{conversion}}: `(3 as f64)` to ta sama liczba jako `f64`.

```oxs
const {{doneVar}}: i32 = 3;
const {{wholeVar}}: i32 = 4;
const a = {{doneVar}} / {{wholeVar}};
const b = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
```

* `{{doneVar}} / {{wholeVar}}` dzieli dwie liczby całkowite, więc wynik jest całkowity: część po przecinku odpada. 3 podzielone przez 4 to **0**. To {{integerDivision}}, które znasz z lekcji o reszcie.
* `({{doneVar}} as f64) / ({{wholeVar}} as f64)` najpierw zamienia każdą liczbę, a potem dzieli: 0.75.
* Zamieniaj każdą liczbę osobno, w nawiasach. `as` wiąże słabiej niż `+ - * /`, więc `a + b as f64` znaczy `(a + b) as f64`.

## Przewidź

:::predict
id: p_div
q: Obie liczby są całkowite. Ile daje `3 / 4`?
options:
- 0.75
- 0
- 1
answer: 2
tags:
- integer_division
- -
- integer_division
why:
- Nie. Obie liczby są całkowite, więc `/` daje liczbę całkowitą i odrzuca część po przecinku. 0.75 wymagałoby liczb z ułamkiem.
- Tak. 3 podzielone przez 4 nie ma części całkowitej, więc wynik to 0. Zostająca trójka nie jest częścią wyniku.
- Nie. `/` na liczbach całkowitych nie zaokrągla, tylko odrzuca część po przecinku. Wynik to więc 0, a nie 1.
explain: `/` na dwóch liczbach całkowitych daje tylko część całkowitą ilorazu: 4 mieści się w 3 zero razy. Żeby dostać 0.75, najpierw zamień liczby na `f64`.
:::

:::predict
id: p_value
q: Ile daje `(7 as f64) / 2.0`? Wpisz liczbę.
value: 3.5
tag: integer_division
whyWrong: Jeśli wpisano 3, wykonano dzielenie całkowite. Ale `7 as f64` jest już liczbą z ułamkiem, więc dzielenie zachowuje .5. Jeśli wpisano 4, wynik też nie jest zaokrąglany: to dokładnie 3.5.
explain: Obie strony są `f64`, więc to zwykłe dzielenie z ułamkiem: 7 podzielone przez 2 to 3.5.
:::

## Uruchom

Wpisz do edytora program z przykładu z planem poniżej i naciśnij **Uruchom**. Czy rysunek zgadza się z częścią, jakiej oczekujesz dla 3 z 4?

## Śledź liczby

:::trace
id: tr_div
q: Wpisz wartości `a` i `b` po każdej linii tego programu.
code:
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  const a = {{doneVar}} / {{wholeVar}};
  const b = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
vars: {{doneVar}}, {{wholeVar}}, a, b
rows:
- 1 | 3 | - | - | -
- 2 | =3 | 4 | - | -
- 3 | =3 | =4 | 0 | -
- 4 | =3 | =4 | =0 | 0.75
hint: Linia 3 dzieli dwie liczby całkowite, więc część po przecinku odpada. Linia 4 najpierw zamienia każdą liczbę na `f64`, więc ułamek zostaje.
explain: Linia 3 daje 0, bo dzieli liczby całkowite. Linia 4 najpierw zamienia obie liczby, więc daje 0.75. Te same dwie liczby, dwa wyniki: decydują typy.
:::

## Przykład z planem

Pasek postępu to ramka i wypełniona część, która jest częścią ramki. Plan ma dwa kroki, a komentarze je nazywają.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  {{canvasVar}}.rect(10, 10, 100, 12, {{canvasVar}}.rgb(120, 120, 120), false);
  // {{cFrac1}}
  const {{shareVar}}: f64 = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
  // {{cFrac2}}
  {{canvasVar}}.rect(10, 10, {{shareVar}} * 100.0, 12, {{canvasVar}}.rgb(40, 90, 200), true);
}
```

## Uzupełnij luki

:::faded
id: fd_share
q: Dokończ linię, która liczy udział 3 z 4.
code:
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  const {{shareVar}}: f64 = ({{doneVar}} ___ f64) / ({{wholeVar}} as ___);
answers:
- as
- f64
hint: Każda liczba jest zamieniana osobno, w nawiasach, tym samym słowem. Pierwsza luka to to słowo, a druga to typ liczb z ułamkiem.
explain: `as f64` zamienia liczbę całkowitą na `f64`. Obie liczby są zamieniane przed `/`, więc dzielenie zachowuje ułamek.
:::

## Zmień i zobacz

W przykładzie z planem zmień 3 na 1 i 4 na 3. Jak szerokie jest teraz wypełnienie i dlaczego nie ma całkowitej liczby pikseli? Potem usuń oba `as f64` i zobacz, czym staje się ta linia (kontroler ostrzega).

## Teraz Ty

W edytorze są dwie puste ramki: jedna na pasek 3 z 4, druga na 1 z 8. Wypełnij każdą jej częścią ramki, której szerokość to 100. Zamień liczby przed dzieleniem. Po naciśnięciu **Sprawdź odpowiedzi** zobaczysz swój rysunek obok oczekiwanego.
