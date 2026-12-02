---
title: Linie po kolei i zmienna, która pamięta
summary: Prześledź program linia po linii z tabelą zmiennych, potem napisz dwie własne linie.
checks:
  check_name_1: Gdy zmienna ma wartość "{{valA}}", program wypisuje powitanie, a potem to imię
  check_name_2: Gdy zmienna ma wartość "{{valB}}", wypisuje już to imię
---
**Cel.** Przeczytasz krótki program tak, jak robi to komputer, linia po linii, i będziesz śledzić, co program zapamiętuje. Potem napiszesz dwie własne linie.

Program to lista linii. Komputer wykonuje je od góry, po jednej, w {{order}} w jakiej je zapisano; nic nie dzieje się "naraz". Otoczkę programu (część, która łączy go z ekranem) dokłada za Ciebie strona, więc na razie piszesz same linie. Polecenie `{{show}}("...")` wypisuje jedną linię tekstu. To polecenie przygotowała strona kursu (stąd polska nazwa); nie należy do samego języka OxiScript. W prawdziwym programie tę samą pracę wykonuje `log.write(...)`, które program dostaje od hosta; pojawi się w dalszej części kursu.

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
- Zgadza się. `=` to polecenie: bierze wartość z prawej strony i zapisuje ją pod nazwą z lewej, więc linia mówi "{{points}} staje się 10".
- Tak czyta się równanie z matematyki i to najczęstsza pierwsza myśl. W programie `=` coś robi (zapisuje wartość), a nie twierdzi, że dwie rzeczy są równe. Znak, który pyta "czy jest równe?", poznasz w jednej z kolejnych lekcji.
- Kierunek jest odwrócony. Wartość jest zawsze po prawej, a nazwa, która ją dostaje, po lewej, więc to nazwa "staje się" wartością.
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
whyWrong: Jeśli wpisano 10, możliwe, że nowa linia zmienia wszystkie zmienne albo że liczy się ostatnia liczba. Każde `let` tworzy własną zmienną z własną wartością, a linia 2 w ogóle nie wspomina o `{{lives}}`.
explain: Zgadza się: 3. Druga linia tworzy `{{points}}` i nie rusza `{{lives}}`. Zmienna zachowuje wartość, dopóki jakaś linia jej nie zmieni.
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
why:
- Tak czyta się program, w którym nie ma cudzysłowów. Pierwsze `{{show}}` nie ma cudzysłowu, więc wypisuje wartość zmiennej ({{valA}}), a drugie ma cudzysłów, więc wypisuje słowo z cudzysłowu, {{name}}.
- Zgadza się. Linia 2 nie ma cudzysłowu, więc nazwa jest zastępowana zapisaną wartością, {{valA}}. Linia 3 ma cudzysłów, więc wypisuje dokładnie litery z cudzysłowu, {{name}}.
- Tak czyta się obie linie jako tekst. Słowo {{name}} bez cudzysłowu nie jest tekstem, tylko nazwą, a program zastępuje je wartością zapisaną pod tą nazwą.
verify: output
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
slip: Któraś komórka się nie zgadza. Pamiętaj, że wiersz pokazuje wartości PO wykonaniu tej linii, a linia, która tylko wypisuje tekst (linia 3), niczego nie zmienia: przepisz poprzedni wiersz. Kreska oznacza, że zmienna jeszcze nie istnieje.
explain: Linia 3 tylko wypisuje tekst. Nie zmienia niczego w tabeli.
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
slip: Sprawdź, która linia potrzebuje, żeby wcześniej wykonała się inna. Linia, która wypisuje zmienną, zadziała dopiero po linii, która ją tworzy, a linie wykonują się od góry, po jednej.
explain: Zmienna musi istnieć, zanim jakaś linia jej użyje, dlatego jej `let` idzie pierwszy.
:::

## Uzupełnij luki

:::faded
id: fd_name
q: Uzupełnij program tak, żeby wypisał "{{valB}}". Nazwę zmiennej możesz wybrać dowolnie, byle w obu lukach była ta sama.
code:
  let ___ = "{{valB}}";
  {{show}}(___);
answers:
- {{name}} | *ident
- {{name}} | *ident
slip: Obie luki to to samo słowo, bo druga linia musi odwołać się do zmiennej utworzonej w pierwszej. Nazwa w cudzysłowie byłaby tekstem, a nie zmienną.
explain: W obu miejscach jest ta sama nazwa. Bez cudzysłowu oznacza "wartość zapisana pod tą nazwą".
:::

## Teraz Ty

Kod startowy ma już zmienną. Napisz pod nią dwie linie. Pierwsza wypisuje `{{msgHello}}`. Druga wypisuje **wartość zmiennej**, a nie ponownie wpisaną nazwę: testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają Twój program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
