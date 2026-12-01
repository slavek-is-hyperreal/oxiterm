---
title: Zmienna może się zmieniać
summary: Znak = zapisuje nową wartość, a stara przepada. Prześledź saldo, potem zaktualizuj własne.
checks:
  check_100: Gdy saldo ma wartość 100, program pokazuje 120
  check_0: Gdy saldo ma wartość 0, pokazuje 20
---
**Cel.** Zobaczysz, że wartość zmiennej może się zmienić, że `=` zapisuje nową wartość, a stara przepada, i zaktualizujesz saldo konta we własnym programie.

**Zmiana wartości.** Linia bez `let` nie tworzy zmiennej: zapisuje nową wartość w zmiennej, która już istnieje. To jest **{{assignment}}**.

```oxs
let {{points}} = 10;
{{points}} = 15;
```

Stara wartość, 10, przepadła. Teraz forma, która przydaje się częściej: prawa strona jest liczona **najpierw**, z bieżącą wartością, a dopiero potem wynik wraca do zmiennej.

```oxs
let {{points}} = 10;
{{points}} = {{points}} + 5;
```

{{ps:=}}, więc druga linia mówi: "{{points}} staje się {{points}} plus 5". To jest **{{update}}**: weź bieżącą wartość, dodaj 5, zapisz wynik z powrotem. W matematyce `x = x + 5` nigdy nie jest prawdą, ale w programie znak `=` nie stwierdza faktu: to polecenie, które coś robi.

**Kopia.** Gdy linia zapisuje jedną zmienną w drugiej, druga dostaje wartość z tej chwili. To jest **{{copy}}**: później druga nie podąża za pierwszą.

```oxs
let {{balance}} = 100;
let {{oldBalance}} = {{balance}};
{{balance}} = 150;
```

**Pokazywanie liczby.** `{{show}}` wypisuje tekst. Żeby wypisać liczbę, użyj **{{template}}**: tekstu w odwrotnych apostrofach, ze zmienną między `${` a `}`.

```oxs
let {{points}} = 15;
{{show}}(`{{msgPoints}}${{{points}}}`);
```

To wypisuje {{msgPoints}}15. Odwrotny apostrof (`) na wielu klawiaturach jest na lewo od klawisza 1; na telefonie szukaj go na stronie z symbolami klawiatury.

## Przewidź

:::predict
id: p_update
q: Co wypisze ten program?
code:
  let {{balance}} = 100;
  {{balance}} = {{balance}} + 50;
  {{show}}(`${{{balance}}}`);
options:
- 150
- 100
- 50
answer: 1
tags:
- -
- equation_reading
- -
why:
- Zgadza się. Prawa strona jest liczona najpierw, z bieżącą wartością: 100 + 50 = 150, i ten wynik trafia do `{{balance}}`. Stare 100 przepadło.
- To czytanie "to nie może być prawdą, więc nic się nie dzieje". W matematyce `x = x + 50` nie ma rozwiązania, ale tu `=` jest poleceniem, a nie twierdzeniem: liczy prawą stronę i zapisuje wynik, więc wartość się zmienia.
- Ta odpowiedź bierze tylko 50 z prawej strony. Prawa strona to `{{balance}} + 50`, więc bieżąca wartość `{{balance}}` jest częścią tego, co liczy się przed zapisem.
verify: output
explain: Przypisanie najpierw liczy prawą stronę z wartościami, jakie zmienne mają teraz, a dopiero potem zapisuje wynik pod nazwą z lewej strony.
:::

:::predict
id: p_copy
q: Co wypisze ten program?
code:
  let {{balance}} = 100;
  let {{oldBalance}} = {{balance}};
  {{balance}} = 150;
  {{show}}(`${{{oldBalance}}}`);
options:
- 100
- 150
- 250
answer: 1
tags:
- -
- copy_is_link
- -
why:
- Zgadza się. `let {{oldBalance}} = {{balance}};` skopiowało wartość 100 z tej chwili. Późniejsza zmiana `{{balance}}` nie rusza kopii.
- Ta odpowiedź traktuje `{{oldBalance}}` jak drugą nazwę `{{balance}}`, więc zawsze pokazywałaby najnowszą wartość. Zmienna nie jest odsyłaczem: każda trzyma własną wartość, a kopia została przy 100.
- Ta odpowiedź dodaje obie wartości. Nic w programie ich nie dodaje: ostatnia linia tylko wypisuje wartość trzymaną w `{{oldBalance}}`.
verify: output
explain: Zapisanie jednej zmiennej w drugiej kopiuje wartość z tej chwili. Potem obie zmienne są niezależne.
:::

:::predict
id: p_read
q: Jak przeczytasz na głos linię `{{balance}} = {{balance}} + 50;`?
options:
- {{balance}} jest równe {{balance}} plus 50
- {{balance}} staje się {{balance}} plus 50
- {{balance}} plus 50 staje się {{balance}}
answer: 2
tags:
- equation_reading
- -
- -
why:
- Tak czyta się równanie z matematyki, a to zdanie jest fałszywe dla każdej liczby. W programie znak `=` czytamy "staje się", żeby brzmiał tak, jak działa.
- Zgadza się. Czytanie `=` jako "staje się" pokazuje kierunek: nazwa po lewej staje się wartością obliczoną po prawej.
- Kierunek jest odwrócony. Obliczenie jest po prawej, a nazwa, która dostaje wynik, po lewej, więc to nazwa "staje się" czymś.
explain: Czytaj `=` jako "staje się". Wynik prawej strony trafia do nazwy po lewej, nigdy odwrotnie.
:::

## Wypełnij tabelę

Jeden wiersz na każdą wykonaną linię. Wiersz pokazuje wartości po tej linii.

:::trace
id: tr_copy
q: Wpisz wartości po każdej linii.
code:
  let {{balance}} = 80;
  let {{oldBalance}} = {{balance}};
  {{balance}} = {{balance}} - 30;
  {{show}}(`{{msgBalance}}${{{oldBalance}}}`);
vars: {{balance}}, {{oldBalance}}
rows:
- 1 | 80 | -
- 2 | =80 | 80
- 3 | 50 | =80
- 4 | =50 | =80
slip: Zajrzyj jeszcze raz do linii 3. Zmienia tylko `{{balance}}`: prawa strona jest liczona z bieżącej wartości `{{balance}}`, a kopia w `{{oldBalance}}` zostaje taka, jaka była. Linia, która tylko wypisuje tekst (linia 4), niczego nie zmienia.
explain: Linia 2 skopiowała 80 do `{{oldBalance}}`. Linia 3 policzyła 80 - 30 = 50 i zapisała wynik tylko w `{{balance}}`, więc kopia nadal ma 80 i to wypisuje linia 4.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_points
q: Ułóż linie w kolejności, która działa: najpierw zmienna zaczyna od 0, potem dodajemy 10 punktów, potem punkty podwajamy, a na końcu program je wypisuje.
lines:
  let {{points}} = 0;
  {{points}} = {{points}} + 10;
  {{points}} = {{points}} * 2;
  {{show}}(`{{msgPoints}}${{{points}}}`);
slip: Zastanów się, które linie potrzebują wcześniejszej linii. Zmienna musi istnieć, zanim ktoś jej użyje, a dodanie i podwojenie dają inny wynik w innej kolejności: kolejność zmian ma znaczenie.
explain: Najpierw powstaje zmienna. Potem każda zmiana korzysta z wartości, którą zostawiła poprzednia: 0 + 10 = 10, potem 10 * 2 = 20. W odwrotnej kolejności wyszłoby 0 * 2 + 10 = 10.
:::

## Uzupełnij luki

:::faded
id: fd_update
q: Uzupełnij program tak, żeby dodawał 5 do salda i je wypisywał.
code:
  let {{balance}} = 20;
  {{balance}} ___ {{balance}} + 5;
  {{show}}(`{{msgBalance}}${___}`);
answers:
- =
- {{balance}}
slip: Pierwsza luka to znak, który zapisuje wynik, ten sam, którego użyto przy `let`. Druga luka to to, co chcesz zobaczyć w wyniku: zmienna z nowym saldem, zapisana bez cudzysłowu.
explain: Znak `=` zapisuje obliczoną wartość pod nazwą po lewej stronie, a szablon pokazuje zmienną przez jej nazwę, więc pokazuje nową wartość.
:::

## Teraz Ty

Kod startowy trzyma saldo w linii, która kończy się na `// {{input}}`. Testy zmieniają tę linię i uruchamiają Twój program jeszcze raz, więc nie wpisuj tej liczby w innych liniach. Napisz pod nią linie: wpłata 50, potem wypłata 30, potem wypisanie salda jako `{{msgBalance}}` i liczby. Uruchom program, potem zmień liczbę w pierwszej linii i uruchom ponownie, żeby zobaczyć, jak saldo za nią podąża. Potem naciśnij **Sprawdź odpowiedzi**.
