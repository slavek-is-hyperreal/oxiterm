---
title: Mnożenie, dzielenie i reszta
summary: Rachunki na liczbach całkowitych ze znakami mnożenia, dzielenia i reszty. Podziel słodycze na pudełka i znajdź, ile pudełek jest pełnych i ile słodyczy zostaje.
checks:
  check_share_1: Dla 17 słodyczy i pudełek po 5 program wypisuje 3 pełne pudełka i 2 słodycze reszty
  check_share_2: Dla 23 słodyczy wypisuje 4 pełne pudełka i 3 słodycze reszty
---
**Cel.** Na końcu potrafisz obliczyć, ile pełnych grup mieści się w liczbie i ile zostaje.

**Potrzebujesz:** zmiennych, szablonów i znaków `+ -` z wcześniejszych lekcji. W szkole mnożenie zapisujesz jako `·`, a dzielenie jako `:`. Program używa innych znaków i poznasz je tutaj. W tym kursie są tylko **liczby całkowite**, bez ułamków i bez liczb ujemnych. Pamiętaj: wynik działania też jest liczbą całkowitą.

Oxi ma 17 słodyczy i do każdego pudełka wkłada 5. Ile pudełek jest pełnych i ile słodyczy zostaje? Pomyśl o dzieleniu: 5 + 5 + 5 = 15 i zostają 2.

```oxs
// {{cSweets}}
let {{sweets}} = 17;
// {{cBoxes}}
let {{boxes}} = {{sweets}} / 5;
// {{cLeft}}
let {{left}} = {{sweets}} % 5;
{{show}}(`{{msgBoxes}}${{{boxes}}}`);
{{show}}(`{{msgLeft}}${{{left}}}`);
```

Trzy nowe znaki, każdy z odczytem: {{ps:*}}. {{ps:/}}. {{ps:%}}.

* `3 * 5` czytamy "3 razy 5" i daje 15.
* `17 / 5` czytamy "17 podzielić przez 5". Na liczbach całkowitych daje **3**: ile *pełnych* razy 5 mieści się w 17. Nie ma tu 3,4: wynik jest liczbą całkowitą.
* `17 % 5` czytamy "reszta z dzielenia 17 przez 5". Daje **2**: to, co zostaje.

## Przewidź

:::predict
id: p_div
q: Co wypisze ten program?
code:
  {{show}}(`${7 / 2}`);
options:
- 3
- 3.5
- 4
answer: 1
tags:
- -
- division_decimal
- division_decimal
why:
- Tak. Dwójka mieści się w siódemce trzy pełne razy (2 + 2 + 2 = 6) i zostaje jeden. Na liczbach całkowitych `/` daje tylko część całkowitą.
- Nie. Ułamek nie może tu wyjść: liczby są całkowite, więc wynik też. O to, co zostaje, pyta się znakiem `%`.
- Nie. `/` nie zaokrągla w górę. Liczy tylko pełne grupy: 3 pełne razy, a nie 4.
verify: output
:::

:::predict
id: p_small
q: Cztery słodycze, pudełka po 5. Co wypisze ten program? Pierwsza liczba to pełne pudełka, druga to reszta.
code:
  let {{sweets}} = 4;
  {{show}}(`${{{sweets}} / 5} ${{{sweets}} % 5}`);
options:
- 0 4
- 0.8 0
- 1 0
answer: 1
tags:
- -
- division_decimal
- -
why:
- Tak. Piątka nie mieści się w czwórce ani razu, więc pełnych pudełek jest 0, a wszystkie 4 słodycze zostają.
- Nie. Nie ma tu 0,8 pudełka: liczby są całkowite. Pudełko, które nie jest pełne, się nie liczy, a jego słodycze to reszta.
- Nie. Pudełko z 4 słodyczami nie jest pełne, więc się nie liczy: 0 pełnych pudełek. Nic się nie zaokrągla w górę.
verify: output
:::

:::predict
id: p_read
q: Jak przeczytasz na głos `17 % 5`?
options:
- reszta z dzielenia 17 przez 5
- 17 procent z 5
- 17 podzielić przez 5
answer: 1
tags:
- -
- division_vs_remainder
- division_vs_remainder
why:
- Tak. `%` pyta, co zostaje po podzieleniu 17 przez 5: 2.
- Nie. W matematyce `%` oznacza procent, ale w programie to znak reszty. Z procentami nie ma tu nic wspólnego.
- Nie. To jest `/`, który liczy pełne grupy (3). Znak `%` pyta o to, co zostaje (2).
explain: `/` daje, ile pełnych grup, a `%` daje, co zostaje.
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem zmień 17 na 23 i uruchom jeszcze raz. Sprawdź własne rachunki: ile pełnych pudełek i ile zostaje?

## Śledź program

:::trace
id: tr_share
q: Wypełnij tabelę. Co jest zapisane pod każdą nazwą po wykonaniu każdej linii?
code:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} / 5;
  let {{inBoxes}} = {{boxes}} * 5;
  let {{left}} = {{sweets}} % 5;
vars: {{boxes}}, {{inBoxes}}, {{left}}
rows:
- 2 | 3 | - | -
- 3 | =3 | 15 | -
- 4 | =3 | =15 | 2
explain: 3 pełne pudełka po 5 mieszczą 15 słodyczy, a 17 - 15 = 2 zostają. Dokładnie to liczy `%`.
hint: Linia 2 daje pełne pudełka. Linia 3 mnoży pełne pudełka przez 5. Linia 4 pyta, co zostaje po podzieleniu słodyczy przez 5.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_share
q: Ułóż linie w kolejności. Zasady: słodycze są pierwsze, oba rachunki idą przed dwiema liniami, które wypisują, a pudełka przed resztą.
lines:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} / 5;
  let {{left}} = {{sweets}} % 5;
  {{show}}(`{{msgBoxes}}${{{boxes}}}`);
  {{show}}(`{{msgLeft}}${{{left}}}`);
explain: Nazwa musi istnieć, zanim jakaś linia jej użyje. Najpierw liczba słodyczy, potem rachunki, które jej używają, a na końcu linie pokazujące wyniki.
hint: Zacznij od linii, która tworzy słodycze. Linie, które wypisują, używają wyników, więc idą na końcu.
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Dokończ program, żeby znalazł pełne pudełka i resztę dla 17 słodyczy i pudełek po 5.
code:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} ___ 5;
  let {{left}} = {{sweets}} ___ 5;
  {{show}}(`{{msgBoxes}}${{{boxes}}}`);
  {{show}}(`{{msgLeft}}${{{left}}}`);
answers:
- /
- %
explain: `/` liczy pełne grupy, a `%` daje to, co zostaje.
hint: Pierwszy znak pyta, ile pełnych pudełek, drugi pyta, ile słodyczy zostaje.
:::

## Teraz Ty

W edytorze jest liczba słodyczy. Pudełka mieszczą po 5 słodyczy. Pod pierwszą linią oblicz pełne pudełka i resztę, a potem napisz dwie linie: `{{msgBoxes}}` i liczbę pełnych pudełek, potem `{{msgLeft}}` i resztę. Testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
