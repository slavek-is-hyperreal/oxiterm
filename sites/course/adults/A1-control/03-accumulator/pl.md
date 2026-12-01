---
title: Plan akumulatora
summary: Zacznij sumę od 0 i dodawaj do niej w każdej rundzie pętli. Zsumuj plan oszczędzania.
checks:
  check_4: Po 4 dniach odkładania 1, 2, 3 i 4 program pokazuje sumę 10
  check_1: Po 1 dniu pokazuje sumę 1
  check_10: Po 10 dniach pokazuje sumę 55
---
**Cel.** Poznasz swój pierwszy **{{plan}}**: wzorzec linii, który rozwiązuje całą rodzinę zadań. Zawodowcy nie wymyślają pętli od zera za każdym razem; rozpoznają plan. Ten zbiera sumę i nazywa się **{{accumulator}}**.

**Zadanie.** Co dzień odkładasz pieniądze: 1 pierwszego dnia, 2 drugiego, 3 trzeciego i tak dalej. Ile masz po `{{n}}` dniach? **{{subgoal}}** to mały krok z nazwą, a każdy plan składa się z kilku. Oto podcele tego planu, zapisane jako komentarze w przykładzie krok po kroku:

```oxs
let {{n}} = 4;
// {{cGoal1}}
let {{total}} = 0;
// {{cGoal2}}
for (const {{i}} of range(1, {{n}} + 1)) {
  {{total}} = {{total}} + {{i}};
}
// {{cGoal3}}
{{show}}(`{{msgTotal}}${{{total}}}`);
```

Przeczytaj trzy podcele. Najpierw suma zaczyna od 0, żeby było do czego dodawać. Potem w każdej rundzie linia `{{total}} = {{total}} + {{i}};` bierze starą sumę, dodaje zmienną pętli i zapisuje wynik z powrotem: to zmiana wartości z lekcji A0.2, tylko w pętli. Na końcu, gdy pętla się skończy, suma zostaje pokazana.

## Przewidź

:::predict
id: p_acc
q: Co wypisze ten program?
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 4)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`${{{total}}}`);
options:
- 6
- 3
- 10
answer: 1
tags:
- -
- overwrite_not_add
- range_end_excluded
why:
- Zgadza się. Pętla dodaje 1, potem 2, potem 3 (zakres zatrzymuje się przed 4), a 1 + 2 + 3 = 6.
- To tylko ostatnia liczba. Tak byłoby dla `{{total}} = {{i}};`, które w każdej rundzie zastępuje sumę. Tu prawa strona zawiera `{{total}}`, więc stara suma zostaje, a nowa liczba jest do niej dodawana.
- Ta odpowiedź sumuje aż do 4, jakby koniec zakresu należał do pętli. `range(1, 4)` zatrzymuje się przed 4, więc liczby to 1, 2 i 3.
verify: output
explain: Każda runda zapisuje starą sumę plus zmienną pętli: 0 + 1 = 1, 1 + 2 = 3, 3 + 3 = 6. Koniec zakresu nie jest używany.
:::

:::predict
id: p_start
q: Co wypisze ten program? Wpisz liczbę.
code:
  let {{total}} = 10;
  for (const {{i}} of range(1, 4)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`${{{total}}}`);
value: 16
tag: wrong_initial_value
whyWrong: Jeśli wpisano 6, pominięto wartość początkową: suma zaczyna tu od 10, a nie od 0, więc wszystko jest dodawane do 10. Jeśli wpisano coś innego, dodaj trzy liczby 1, 2 i 3 do wartości początkowej, runda po rundzie.
explain: Pętla nadal dodaje 1 + 2 + 3 = 6, ale dodaje to do wartości początkowej 10, więc wynik to 16. Dlatego suma musi zaczynać od 0.
:::

:::predict
id: p_plan
q: Jak nazywa się plan: zmienna zaczyna od 0 i w każdej rundzie pętli rośnie o wartość zmiennej pętli?
options:
- licznik
- akumulator
- filtr
answer: 2
why:
- Licznik też zaczyna od 0 i rośnie, ale zawsze o dokładnie 1 i liczy, ile razy coś się zdarzyło. Tu suma rośnie o zmienną pętli, która w każdej rundzie jest inna.
- Zgadza się. Akumulator zbiera wartość: trzyma bieżącą sumę i w każdej rundzie dodaje do niej coś nowego.
- Filtr niczego nie zbiera: decyduje przez `if`, które rundy w ogóle się liczą. Poznasz go w jednej z kolejnych lekcji.
explain: Licznik dodaje 1 i liczy, akumulator dodaje wartość i sumuje, a filtr wybiera, które rundy biorą udział. Znajomość nazwy planu pozwala szybko po niego sięgnąć.
:::

## Wypełnij tabelę

:::trace
id: tr_acc
q: Wpisz wartości po każdej wykonanej linii. Tym razem zakres zaczyna od 2.
code:
  let {{total}} = 0;
  for (const {{i}} of range(2, 5)) {
    {{total}} = {{total}} + {{i}};
  }
vars: {{i}}, {{total}}
rows:
- 1 | - | 0
- 2 | 2 | =0
- 3 | =2 | 2
- 2 | 3 | =2
- 3 | =3 | 5
- 2 | 4 | =5
- 3 | =4 | 9
slip: W wierszach nagłówka pętli wpisuj następną wartość zakresu (2, 3, 4) i nie ruszaj sumy. Sumę zmieniają tylko wiersze linii 3, a za każdym razem jest to stara suma plus zmienna pętli z tej rundy.
explain: Suma idzie tak: 0, potem 0 + 2 = 2, potem 2 + 3 = 5, potem 5 + 4 = 9. Zakres zaczyna od 2 i zatrzymuje się przed 5, więc pętla wykonuje się dla 2, 3 i 4.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_plan
q: Ułóż linie w kolejności zgodnej z trzema podcelami: zacznij sumę od 0, powtórz dla liczb od 1 do 5, dodając każdą, pokaż wynik.
lines:
  // {{cGoal1}}
  let {{total}} = 0;
  // {{cGoal2}}
  for (const {{i}} of range(1, 6)) {
    {{total}} = {{total}} + {{i}};
  }
  // {{cGoal3}}
  {{show}}(`{{msgTotal}}${{{total}}}`);
slip: Idź za podcelami w kolejności ich numerów. Suma musi istnieć, zanim pętla ją zmieni, a pokazujemy ją dopiero po zakończeniu pętli, a nie w jej środku.
explain: Podcel 1 idzie pierwszy: suma zaczyna od 0. Potem podcel 2, pętla, która ją zmienia. Suma jest pokazana na końcu, raz, gdy jest już gotowa.
:::

## Uzupełnij luki

Najpierw jedna luka, potem dwie. Oba programy mają te same trzy podcele.

:::faded
id: fd_one
q: Uzupełnij linię zmiany tak, żeby pętla dodawała każdą liczbę do sumy.
code:
  let {{n}} = 5;
  let {{total}} = 0;
  for (const {{i}} of range(1, {{n}} + 1)) {
    {{total}} = ___;
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- {{total}} + {{i}} | {{i}} + {{total}}
slip: Prawa strona musi zawierać starą sumę, żeby jej nie zgubić, i liczbę z tej rundy. Linia, która wspomina tylko zmienną pętli, zastępuje sumę w każdej rundzie.
explain: `{{total}} + {{i}}` zachowuje starą sumę i dodaje liczbę z tej rundy. Dla `{{n}}` równego 5 program wypisze {{msgTotal}}15.
:::

:::faded
id: fd_two
q: Uzupełnij program: suma musi zaczynać od właściwej wartości, a zakres musi dojść do `{{n}}`.
code:
  let {{n}} = 5;
  let {{total}} = ___;
  for (const {{i}} of range(1, ___)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- 0
- {{n}} + 1
slip: Pierwsza luka to podcel 1: suma zaczyna od niczego, czyli od 0. Druga luka to koniec zakresu: on nie wchodzi do pętli, więc żeby dojść do `{{n}}`, musi być o jeden większy.
explain: Suma zaczyna od 0, więc nic niepotrzebnego nie jest dodane. Koniec `{{n}} + 1` sprawia, że pętla wykonuje się od 1 do `{{n}}` włącznie.
:::

## Teraz Ty

Kod startowy zapisuje liczbę dni w linii, która kończy się na `// {{input}}`. Testy zmieniają ją i uruchamiają Twój program jeszcze raz. Napisz pod nią plan z trzema podcelami: zacznij sumę od 0, dodaj w pętli numer każdego dnia od 1 do `{{n}}` i pokaż ją jako `{{msgTotal}}` i sumę. Potem naciśnij **Sprawdź odpowiedzi**. Testy sprawdzają typowe pomyłki tego planu: sumę zastępowaną zamiast rosnącej, złą wartość początkową i zakres, który kończy się o dzień za wcześnie.
