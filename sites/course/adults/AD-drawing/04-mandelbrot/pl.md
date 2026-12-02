---
title: Dodatkowo: zbiór Mandelbrota
summary: Pętla po komórkach obrazu, funkcja z iteracją i liczby f64 rysują słynny wzór.
checks:
  check_set: Rysunek to zbiór Mandelbrota, tak jak oczekiwany
---
**Cel.** Lekcja dodatkowa, można ją pominąć. Narysujesz zbiór Mandelbrota. Potrzebujesz rysowania z AD.1. Liczby z ułamkiem (`f64`) i zamiana `as f64` nie mają jeszcze własnej lekcji; tekst poniżej mówi, gdzie ich użyto.

Pomysł jest prosty. Dla każdej komórki obrazu bierzemy parę liczb (`cx`, `cy`) i wielokrotnie liczymy nową parę z poprzedniej: `zx` i `zy` zaczynają od 0, a w każdym obiegu stają się kwadratem swojej starej wartości plus (`cx`, `cy`). Jeśli para ucieka daleko (kwadrat jej odległości od zera przekracza 4.0), komórka dostaje kolor zależny od numeru obiegu. Jeśli nie ucieka przez 24 obiegi, komórka jest czarna. To {{iteration}}: powtarzanie tej samej reguły na wyniku poprzedniego obiegu.

Płótno pozwala na 4096 wywołań rysowania w jednej klatce, więc nie rysujemy każdego z 16000 pikseli osobno, tylko 1000 komórek 4 na 4. Pętle po wierszach i kolumnach są już w kodzie startowym. Komórkę zamieniamy na liczbę rzeczywistą przez **{{conversion}}** `as f64`: `kolumna` jest `i32`, a `0.075` jest `f64`, a dwóch typów w jednym działaniu mieszać nie wolno.

Ty piszesz funkcję `{{escapeFn}}`, która zwraca numer obiegu, w którym para uciekła, albo 24.

```oxs
function {{stepOnce}}(z: f64, c: f64): f64 {
  return z * z + c;
}
```

## Przewidź

:::predict
id: p_next
q: Reguła to `z = z * z + c`. Dla c = 1 i z = 2 ile wynosi następne z?
value: 5
tag: iterate_square
explain: 2 razy 2 to 4, plus 1 daje 5. Następny obieg użyje już 5, a nie 2.
whyWrong: Reguła bierze starą wartość: 2 razy 2 to 4, plus 1 daje 5. Jeśli wpisano 3, dodano c do z bez podnoszenia do kwadratu, a jeśli 4, pominięto dodanie c.
:::

:::predict
id: p_black
q: Dla c = 1 kolejne z to 0, 1, 2, 5, 26... Czy ta komórka będzie czarna?
options:
- Nie: wartości szybko rosną i uciekają
- Tak: każda wartość jest dodatnia
- Nie wiadomo bez narysowania obrazu
answer: 1
tags:
- -
- escape_loop
- escape_loop
explain: Po kilku obiegach wartość przekracza próg, więc komórka dostaje kolor zależny od numeru obiegu, a nie czarny. Czarne są tylko punkty, które nie uciekają przez wszystkie 24 obiegi.
why:
- Dobrze: ta komórka nie będzie czarna. Wartości 0, 1, 2, 5, 26 rosną coraz szybciej i szybko przekraczają próg ucieczki, więc komórka dostaje kolor.
- Nie. To, że wartość jest dodatnia, nie robi z komórki czarnej. Czarne są tylko punkty, które nie uciekają przez wszystkie 24 obiegi.
- Nie. Da się to rozstrzygnąć na papierze: wystarczy policzyć kilka obiegów i sprawdzić, czy kwadrat odległości przekracza 4.0.
:::

## Śledź iterację

:::trace
id: tr_iter
tag: iterate_square
q: Wpisz wartość z po każdej linii dla c = 1.
code:
  let z = 0;
  z = z * z + 1;
  z = z * z + 1;
  z = z * z + 1;
vars: z
rows:
- 1 | 0
- 2 | 1
- 3 | 2
- 4 | 5
explain: Każda linia bierze starą wartość z i zapisuje nową: 0, 1, 2, 5. Wartości rosną coraz szybciej, bo kwadrat powiększa duże liczby najbardziej.
hint: Każda linia bierze starą wartość z, podnosi ją do kwadratu i dodaje 1: z 0 robi się 1, z 1 robi się 2, z 2 robi się 5. Kwadrat liczy się przed dodaniem 1.
:::

## Przykład z planem

Plan funkcji `{{escapeFn}}`: (1) zacznij od z = (0, 0); (2) w każdym obiegu sprawdź ucieczkę i ewentualnie zwróć numer obiegu; (3) policz nową parę ze starej; (4) po 24 obiegach zwróć 24.

## Uzupełnij luki

:::faded
id: fd_step
tag: escape_loop
q: Jeden krok pierwszej współrzędnej: zx * zx minus zy * zy plus cx.
code:
  function {{stepX}}(zx: f64, zy: f64, cx: f64): f64 {
    return zx * zx - ___ * ___ + cx;
  }
answers:
- zy
- zy
explain: Nowe zx to zx do kwadratu minus zy do kwadratu plus cx: dwa kwadraty, więc zy występuje dwa razy.
hint: Od nowego `zx` odejmuje się kwadrat `zy`, a nie ponownie kwadrat `zx`. W obie luki wchodzi ta sama nazwa.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_iter
tag: escape_loop
q: Ułóż ciało pętli. Nowe zy potrzebuje starego zx, więc `nx` jest zapisane najpierw.
lines:
  if (zx * zx + zy * zy > 4.0) {
    return n;
  }
  const nx = zx * zx - zy * zy + cx;
  zy = 2.0 * zx * zy + cy;
  zx = nx;
explain: Najpierw sprawdzamy ucieczkę. Potem liczymy nx ze starych wartości, następnie zy (które używa jeszcze starego zx) i dopiero na końcu zapisujemy zx.
hint: Nowe `zy` potrzebuje starego `zx`, więc najpierw liczymy `nx`, potem `zy`, a `zx` zapisujemy na końcu.
:::

## Zmień i zobacz

Zmień 24 na 8 w obu miejscach funkcji (zwrot po pętli i zakres) oraz w `main` (porównanie z 24). Uruchom. Co dzieje się z granicą czarnego obszaru i dlaczego?

## Teraz Ty

Napisz ciało funkcji `{{escapeFn}}` według planu. Obraz ma 40 na 25 komórek, a test porównuje każdy piksel z oczekiwanym.
