---
title: Powtarzanie z for i range
summary: Pętla wykonuje swoje linie raz dla każdej wartości range(a, b). Koniec zakresu nie wchodzi do pętli.
checks:
  check_3: Dla 3 dni program pokazuje dni 1, 2 i 3
  check_1: Dla 1 dnia pokazuje tylko dzień 1
  check_5: Dla 5 dni pokazuje dni od 1 do 5
---
**Cel.** Sprawisz, że program zrobi coś kilka razy, bez kopiowania linii. Narzędziem jest **{{loop}}**, a najczęściej mylimy się w tym, gdzie ona się zaczyna i gdzie kończy.

```oxs
for (const {{i}} of range(1, 4)) {
  {{show}}(`${{{i}}}`);
}
```

Słowo `for` powtarza linie w klamrach. W każdej rundzie `{{i}}` jest następną wartością `range(1, 4)`: to **{{loopVar}}**. W każdej rundzie ma nową wartość (1, potem 2, potem 3); linia w środku może jej użyć jak każdej zmiennej, a `const` oznacza tylko, że Twoje własne linie jej nie zmieniają.

Ważna reguła: `range(a, b)` zaczyna od `a` i zatrzymuje się **przed** `b`: **{{halfOpen}}**. Zatem `range(1, 4)` daje 1, 2 i 3. Żeby dostać liczby od 1 do ostatniej wartości, koniec jest o jeden większy niż ostatnia wartość: `range(1, ostatnia + 1)`.

## Przewidź

:::predict
id: p_range
q: Co wypisze ten program?
code:
  for (const {{i}} of range(1, 4)) {
    {{show}}(`${{{i}}}`);
  }
options:
- 1 / 2 / 3
- 1 / 2 / 3 / 4
- 0 / 1 / 2 / 3
answer: 1
tags:
- -
- range_end_excluded
- range_starts_wrong
why:
- Zgadza się. `range(1, 4)` zaczyna od 1 i zatrzymuje się przed 4, więc pętla wykonuje się trzy razy, dla 1, 2 i 3.
- Ta odpowiedź uwzględnia koniec zakresu, 4. Koniec `range` to pierwsza liczba, której NIE używamy. Tak można podać zakres: "od 1, do 4 bez 4".
- Ta odpowiedź zaczyna od 0, jak wiele innych narzędzi. W `range(a, b)` pierwsza wartość to `a`, więc `range(1, 4)` zaczyna od 1.
verify: output
explain: `range(1, 4)` to liczby od 1 do 4 bez 4: trzy rundy, w których zmienna pętli ma wartości 1, 2 i 3.
:::

:::predict
id: p_count
q: `for (const {{i}} of range(2, 7))`: ile razy wykona się pętla? Wpisz liczbę.
value: 5
tag: range_end_excluded
whyWrong: Jeśli wpisano 6, policzono 7 − 2 + 1, tak jakby oba końce należały do zakresu; jeśli 7, policzono od 1 do 7. Pętla używa 2, 3, 4, 5, 6: koniec, 7, nie jest używany, więc rund jest 7 − 2 = 5.
explain: Liczby to 2, 3, 4, 5, 6: pięć. Liczba rund to koniec minus początek, bo koniec nie wchodzi do zakresu.
:::

:::predict
id: p_read
q: Jak przeczytasz `for (const {{i}} of range(1, 4))`?
options:
- dla każdego {{i}} od 1 do 4, razem z 4
- dla każdego {{i}} od 1 do 4, bez 4
- cztery razy, zawsze z {{i}} równym 1
answer: 2
tags:
- range_end_excluded
- -
- loop_var_constant
why:
- Ta odpowiedź uwzględnia 4, bo tak zwykle mówimy. W `range(1, 4)` czwórka to miejsce, w którym pętla się zatrzymuje, a nie wartość, której używa.
- Zgadza się. "Od 1 do 4 bez 4" dokładnie opisuje, jak działa pętla: 1, 2 i 3.
- Ta odpowiedź mówi, że zmienna pętli trzyma jedną wartość. W każdej rundzie bierze następną wartość zakresu, a liczba rund to długość zakresu, tu trzy.
explain: Pętla `for ... of range(a, b)` wykonuje się dla każdej wartości od `a` do `b` bez `b`, a zmienna pętli w każdej rundzie ma nową wartość.
:::

## Wypełnij tabelę

Nagłówek pętli (linia 2) jest wierszem w każdej rundzie: to moment, w którym zmienna pętli dostaje następną wartość.

:::trace
id: tr_loop
q: Wpisz wartości po każdej wykonanej linii.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 4)) {
    {{count}} = {{count}} + 2;
  }
vars: {{i}}, {{count}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | 2
- 2 | 2 | =2
- 3 | =2 | 4
- 2 | 3 | =4
- 3 | =3 | 6
slip: W każdej rundzie nagłówek daje `{{i}}` następną wartość (1, 2, 3) i nie rusza `{{count}}`; linia w środku dodaje 2 do bieżącego `{{count}}`. Nowe `{{count}}` wpisuj tylko w wierszach linii 3.
explain: Każda runda ma dwa wiersze: nagłówek ustawia zmienną pętli (1, 2, 3), a linia w środku dodaje 2 do `{{count}}` (0, 2, 4, 6). Po trzeciej rundzie pętla się kończy, bo 4 nie należy do zakresu.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_loop
q: Ułóż linie w kolejności, która działa: najpierw granica, potem pętla dla liczb od 1 do granicy, potem linia pokazująca liczbę wewnątrz pętli, a zamykająca klamra na końcu.
lines:
  let {{n}} = 4;
  for (const {{i}} of range(1, {{n}} + 1)) {
    {{show}}(`{{msgPoints}}${{{i}} * 10}`);
  }
slip: Pętla używa `{{n}}` w nagłówku, więc `{{n}}` musi istnieć wcześniej. Linia, która pokazuje liczbę, należy między otwierającą linię pętli a jej zamykającą klamrę.
explain: Zmienna idzie pierwsza, bo nagłówek pętli ją czyta. Linia, która się powtarza, stoi między nagłówkiem a zamykającym `}`, które kończy pętlę.
:::

## Uzupełnij luki

:::faded
id: fd_range
q: Uzupełnij program tak, żeby wypisał liczby od 1 do 3.
code:
  let {{n}} = 3;
  for (const {{i}} ___ range(1, ___)) {
    {{show}}(`${{{i}}}`);
  }
answers:
- of
- {{n}} + 1
slip: Pierwsza luka to słowo, które łączy zmienną pętli z zakresem. W drugiej luce pamiętaj, że koniec `range` NIE wchodzi do pętli: żeby dojść do `{{n}}`, musi być o jeden większy.
explain: `for (const {{i}} of range(...))` bierze wartości zakresu jedna po drugiej. Koniec `{{n}} + 1` to 4, więc wartości to 1, 2 i 3, tyle co `{{n}}`.
:::

## Teraz Ty

Kod startowy zapisuje liczbę dni w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz. Napisz pod nią pętlę, która pokaże po jednej linii na każdy dzień, od dnia 1 do ostatniego: `{{msgDay}}1`, `{{msgDay}}2` i tak dalej. Potem naciśnij **Sprawdź odpowiedzi**. Gdy testy mówią, że na końcu brakuje linii, spójrz na koniec swojego `range`.
