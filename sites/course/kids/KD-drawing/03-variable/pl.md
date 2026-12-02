---
title: Zmienna pamięta rozmiar
summary: Zmienna pamięta liczbę, a jedna linia potrafi ją zmienić. Narysuj spiralę, której boki rosną.
checks:
  check_spiral: Rysunek to spirala z sześciu boków, tak jak oczekiwany
  check_variable: Program używa zmiennej (let)
---
**Cel.** Narysujesz spiralę, w której każdy bok jest dłuższy od poprzedniego. Potrzebna jest pętla z poprzedniej lekcji.

**{{variable}}** to nazwa, która pamięta {{value}}. Tworzysz ją słowem `let`:

```oxs
let {{side}} = 30;
{{forward}}({{side}});
```

{{ps:=}}. Czyli ta linia mówi: `{{side}}` staje się 30. Potem wszędzie, gdzie jest nazwa `{{side}}`, komputer wstawia 30. Tym razem żółw idzie 30 kroków.

Zmienna może zmienić wartość. Ta linia robi {{updateAcc}}:

```oxs
let {{side}} = 30;
{{side}} = {{side}} + 20;
```

Czytamy ją tak: `{{side}}` staje się starą wartością `{{side}}` plus 20. Komputer najpierw liczy prawą stronę, potem zapisuje wynik pod nazwą. Stara wartość znika. Ta linia nie jest równaniem, bo `{{side}}` nie może być równe `{{side}}` plus 20.

## Przewidź

:::predict
id: p_grow
q: Który rysunek narysuje ten program?
code:
  let {{side}} = 30;
  {{forward}}({{side}});
  {{right}}();
  {{side}} = {{side}} + 20;
  {{forward}}({{side}});
options:
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); || dwie kreski po 30: w prawo i w dół
- pic: {{forward}}(30); {{right}}(); {{forward}}(50); || kreska 30 w prawo i dłuższa kreska 50 w dół
- pic: {{forward}}(30); {{right}}(); {{forward}}(20); || kreska 30 w prawo i krótsza kreska 20 w dół
answer: 2
tags:
- side_not_growing
- -
- assign_not_add
verify: picture
explain: Linia z plusem zmienia zmienną z 30 na 50 zanim żółw znów idzie naprzód. Dlatego druga kreska ma 50.
why:
- Nie. Ten rysunek zakłada, że `{{side}}` zostało 30. Linia z plusem zmienia jednak zmienną przed drugim `{{forward}}`, więc druga kreska jest dłuższa.
- Tak. `{{side}} = {{side}} + 20;` liczy 30 plus 20 i zapisuje 50 pod nazwą `{{side}}`. Drugie `{{forward}}({{side}})` idzie więc 50 kroków.
- Nie. Linia z plusem dodaje 20 do starej wartości, więc zmienna rośnie do 50. Nie maleje do 20.
:::

:::predict
id: p_val
q: Jaką wartość ma `{{side}}` po wykonaniu tych linii?
code:
  let {{side}} = 10;
  {{side}} = {{side}} + 10;
  {{side}} = {{side}} + 10;
value: 30
tag: side_not_growing
explain: Najpierw 10, potem 20, potem 30. Każda linia zmienia wartość, którą zostawiła poprzednia.
whyWrong: Jeśli wpisano 10 albo 20, przerwano za wcześnie: każda linia z plusem bierze wartość, którą zostawiła poprzednia linia, i zapisuje większą. Po `let` jest 10, po pierwszym plusie 20, po drugim 30.
:::

## Śledź zmienną

Tabela zmiennych ma kolumnę `{{side}}` obok żółwia. Na początku: x = 40, y = 40, kierunek = 90, a zmienna jeszcze nie istnieje.

:::trace
id: tr_side
tag: side_not_growing
q: Wpisz wartości po każdej linii.
code:
  let {{side}} = 20;
  {{forward}}({{side}});
  {{right}}();
  {{side}} = {{side}} + 20;
  {{forward}}({{side}});
vars: {{side}}, x, y, {{direction}}
sim: {{side}}, x, y, d
rows:
- 1 | 20 | =40 | =40 | =90
- 2 | =20 | 60 | =40 | =90
- 3 | =20 | =60 | =40 | 180
- 4 | 40 | =60 | =40 | =180
- 5 | =40 | =60 | 80 | =180
explain: Po linii 4 zmienna ma 40, a stara wartość 20 zniknęła. Dlatego ostatnie przejście to 40 kroków w dół.
hint: Linia z plusem najpierw liczy prawą stronę ze starą wartością, a potem zapisuje wynik pod nazwą. Odtąd starej wartości już nie ma i następne linie używają nowej.
:::

## Przykład z planem

Spirala ma trzy kroki planu. Ta ma 8 boków, zaczyna od 5 i rośnie o 5.

```oxs
// {{cSp1}}
let {{side}} = 5;
for (const i of range(0, 8)) {
  // {{cSp2}}
  {{forward}}({{side}});
  {{right}}();
  // {{cSp3}}
  {{side}} = {{side}} + 5;
}
```

## Uzupełnij luki

:::faded
id: fd_spiral
tag: side_not_growing
q: Spirala z sześciu boków, która zaczyna od 10 i rośnie o 10.
code:
  let {{side}} = ___;
  for (const i of range(0, ___)) {
    {{forward}}({{side}});
    {{right}}();
    {{side}} = {{side}} + ___;
  }
answers:
- 10
- 6
- 10
explain: Początek 10, sześć obiegów, wzrost 10.
hint: Pierwsza luka to długość pierwszego boku, druga to liczba boków (obiegów), a trzecia to o ile bok rośnie w każdym obiegu.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_spiral
tag: side_not_growing
q: Ułóż program spirali. Zmienna musi istnieć, zanim ktoś jej użyje.
lines:
  let {{side}} = 10;
  for (const i of range(0, 6)) {
    {{forward}}({{side}});
    {{right}}();
    {{side}} = {{side}} + 10;
  }
explain: Najpierw `let`, potem pętla, a w niej bok, skręt i powiększenie.
hint: Zmienna musi istnieć, zanim ktoś jej użyje, więc `let` jest pierwsze. W pętli: bok, skręt, a na końcu linia, która wydłuża bok.
:::

## Zmień i zobacz

W przykładzie z planem zmień `+ 5` na `+ 10`, a potem przenieś linię z plusem nad `{{forward}}`. Uruchom za każdym razem. Co zmienia kolejność tych linii?

## Teraz Ty

Narysuj spiralę z sześciu boków: pierwszy bok ma 10, każdy następny jest dłuższy o 10. Po każdym boku skręć w prawo (`{{right}}();`). Użyj zmiennej. Drugi test sprawdza, czy w programie jest `let`.
