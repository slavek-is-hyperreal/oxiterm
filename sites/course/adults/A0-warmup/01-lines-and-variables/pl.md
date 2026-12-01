---
title: Linie po kolei i zmienna, która pamięta
summary: Prześledź program linia po linii z tabelą zmiennych, potem napisz dwie własne linie.
checks:
  check_name_1: Gdy zmienna ma wartość "{{valA}}", program wypisuje powitanie, a potem to imię
  check_name_2: Gdy zmienna ma wartość "{{valB}}", wypisuje już to imię
---
**Cel.** Przeczytasz krótki program tak, jak robi to komputer, linia po linii, i będziesz śledzić, co program zapamiętuje. Potem napiszesz dwie własne linie.

Program to lista linii. Komputer wykonuje je od góry, po jednej, w {{order}} w jakiej je zapisano; nic nie dzieje się "naraz". Otoczkę programu (część, która łączy go z ekranem) dokłada za Ciebie strona, więc na razie piszesz same linie. Polecenie `{{show}}("...")` wypisuje jedną linię tekstu.

**{{variable}}** to nazwa, która pamięta wartość. Tworzysz ją słowem kluczowym `let`:

```oxs
let {{points}} = 10;
```

Znak `=` zapisuje wartość z prawej strony pod nazwą z lewej. {{ps:=}}, więc ta linia mówi: "{{points}} staje się 10". Linia kończy się średnikiem `;`: on pokazuje, gdzie kończy się jedno polecenie.

Żeby śledzić, co program pamięta, prowadź **{{varTable}}**: jeden wiersz na każdą wykonaną linię, jedna kolumna na każdą zmienną, a wiersz pokazuje wartości po tej linii.

```oxs
let {{lives}} = 3;
let {{points}} = 10;
{{show}}("{{msgGo}}");
```

## Przewidź

:::predict
id: p_aloud
q: Jak przeczytasz na głos linię `let {{points}} = 10;`?
options:
- {{points}} staje się 10
- {{points}} jest równe 10
- 10 staje się {{points}}
answer: 1
why:
- Tak. Wartość z prawej strony jest zapisywana pod nazwą z lewej, więc linia mówi: "{{points}} staje się 10".
- Nie. To czyta `=` jak pytanie albo równanie z matematyki. Tu `=` zapisuje wartość, a pytanie zadaje `===`.
- Nie. Kierunek jest odwrócony: nazwa nie wchodzi do wartości, to wartość wchodzi do nazwy.
explain: Znak `=` działa od prawej do lewej: wartość z prawej strony jest zapisywana pod nazwą z lewej.
:::

:::predict
id: p_value
q: Co jest zapisane w `{{lives}}` zaraz po wykonaniu drugiej linii tego programu?
code:
  let {{lives}} = 3;
  let {{points}} = 10;
  {{show}}("{{msgGo}}");
value: 3
why: Odpowiedź to 3. Linia 2 tworzy `{{points}}` i nie rusza `{{lives}}`, więc `{{lives}}` nadal ma 3.
explain: Druga linia tworzy `{{points}}` i nie rusza `{{lives}}`. Zmienna zachowuje wartość, dopóki jakaś linia jej nie zmieni.
:::

:::predict
id: p_quotes
q: Co wypisze ten program?
code:
  let {{name}} = "{{valA}}";
  {{show}}({{name}});
  {{show}}("{{name}}");
options:
- {{valA}} / {{valA}}
- {{valA}} / {{name}}
- {{name}} / {{name}}
answer: 2
tags:
- quotes_vs_name
- -
- quotes_vs_name
verify: output
why:
- Nie. Tylko pierwsza linia wypisuje zapisaną wartość. Druga ma cudzysłów, więc wypisuje litery nazwy.
- Tak. Nazwa bez cudzysłowu jest zastępowana wartością, a tekst w cudzysłowie jest wypisywany tak, jak go wpisano.
- Nie. Bez cudzysłowu pierwsza linia wypisuje zapisaną wartość, a nie nazwę.
explain: Tekst w cudzysłowie jest wypisywany dokładnie tak, jak go zapisano. Nazwa bez cudzysłowu jest zastępowana wartością, która pod nią leży.
:::

## Wypełnij tabelę

Jeden wiersz na każdą wykonaną linię. Kreska oznacza, że zmienna jeszcze nie istnieje.

:::trace
id: tr_vars
q: Wpisz wartości po każdej linii.
code:
  let {{lives}} = 3;
  let {{points}} = 10;
  {{show}}("{{msgGo}}");
vars: {{lives}}, {{points}}
rows:
- 1 | 3 | -
- 2 | =3 | 10
- 3 | =3 | =10
explain: Linia 3 tylko wypisuje tekst. Nie zmienia niczego w tabeli.
hint: Każdy wiersz pokazuje wartości po tej linii. Linia, która niczego nie tworzy ani nie zmienia, powtarza poprzedni wiersz.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_order
q: Ułóż linie w kolejności, która działa: najpierw powstaje zmienna, potem program wypisuje powitanie, potem imię, na końcu "{{msgWin}}". Użyj strzałek przy linii albo Alt i strzałek na wybranej linii.
lines:
  let {{name}} = "{{valA}}";
  {{show}}("{{msgHello}}");
  {{show}}({{name}});
  {{show}}("{{msgWin}}");
explain: Zmienna musi istnieć, zanim jakaś linia jej użyje, dlatego jej `let` idzie pierwszy.
hint: Która linia sprawia, że nazwa istnieje? Każda linia, która jej używa, musi być po niej.
:::

## Uzupełnij luki

:::faded
id: fd_name
q: Uzupełnij program tak, żeby wypisał "{{valB}}".
code:
  let ___ = "{{valB}}";
  {{show}}(___);
answers:
- {{name}}
- {{name}}
explain: W obu miejscach jest ta sama nazwa. Bez cudzysłowu oznacza "wartość zapisana pod tą nazwą".
hint: Nazwa utworzona w linii 1 jest tą samą nazwą, której używa linia 2.
:::

## Teraz Ty

Kod startowy ma już zmienną. Napisz pod nią dwie linie. Pierwsza wypisuje `{{msgHello}}`. Druga wypisuje **wartość zmiennej**, a nie ponownie wpisaną nazwę: testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają Twój program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
