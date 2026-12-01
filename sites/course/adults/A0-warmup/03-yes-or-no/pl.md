---
title: Pytania typu tak lub nie
summary: Porównanie zadaje pytanie i odpowiada true albo false. Przeczytaj i użyj <, > oraz ===.
checks:
  check_cheaper: Dla cen 20 i 25 program pokazuje true, potem false
  check_dearer: Dla cen 30 i 25 pokazuje false, potem false
  check_same: Dla cen 25 i 25 pokazuje false, potem true
---
**Cel.** Zadasz programowi pytania typu tak lub nie o dwie liczby, przeczytasz odpowiedzi i rozróżnisz dwa znaki, które wyglądają podobnie: `=` zapisuje wartość, a `===` zadaje pytanie.

**{{comparison}}** to pytanie o dwie wartości, na przykład "czy pierwsza cena jest mniejsza niż druga?". Odpowiedź nie jest liczbą ani słowem: to wartość osobnego rodzaju, **{{bool}}**, i ma tylko dwie możliwości: `true` i `false`. Takie pytanie, od którego odpowiedzi zależy, co program zrobi dalej, nazywamy **{{condition}}**.

Trzy znaki tworzą pytanie. Każdy czyta się na głos w ustalony sposób, więc wypowiedz go, gdy go spotkasz:

| Znak | Jak czytamy | Przykład | Odpowiedź |
|---|---|---|---|
| `<` | {{say:<}} | `3 < 5` | `true` |
| `>` | {{say:>}} | `3 > 5` | `false` |
| `===` | {{say:===}} | `4 === 4` | `true` |

{{ps:===}}. Nie myl dwóch znaków, które wyglądają podobnie: `=` **zapisuje** (zmienia zmienną i czytamy je "{{say:=}}"), a `===` **pyta** (niczego nie zmienia i daje `true` albo `false`). Pytanie można pokazać szablonem, tak jak liczbę:

```oxs
let {{points}} = 7;
{{show}}(`${{{points}} > 3}`);
```

To wypisuje `true`: porównanie zostaje obliczone, a szablon zamienia jego odpowiedź na tekst.

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos linię `{{priceA}} === {{priceB}}`?
options:
- {{priceA}} staje się {{priceB}}
- {{priceA}} jest równe {{priceB}}
- {{priceA}} nie jest równe {{priceB}}
answer: 2
tags:
- assign_vs_compare
- -
- -
why:
- Tak czyta się pojedynczy znak `=` i opisuje on polecenie, które zmienia zmienną. Trzy znaki, `===`, zadają pytanie i niczego nie zmieniają.
- Zgadza się. `===` czytamy "jest równe": pyta, czy obie wartości są takie same, i odpowiada `true` albo `false`.
- Blisko, ale znak "nie jest równe" jest inny (`!==`, w następnej lekcji). `===` pyta, czy wartości są równe.
explain: `===` czytamy "jest równe". To pytanie, a nie polecenie, więc program zostaje taki, jaki był, i tylko dostaje odpowiedź.
:::

:::predict
id: p_less
q: Co wypisze ten program? Zastanów się nad każdą linią, zanim wybierzesz.
code:
  {{show}}(`${3 < 5}`);
  {{show}}(`${3 > 5}`);
  {{show}}(`${4 === 4}`);
options:
- true / false / true
- true / true / true
- false / true / false
answer: 1
tags:
- -
- comparison_reversed
- comparison_reversed
why:
- Zgadza się. 3 jest mniejsze niż 5, więc pierwsza odpowiedź to `true`; 3 nie jest większe niż 5, więc druga to `false`; 4 jest równe 4, więc trzecia to `true`.
- Ta odpowiedź mówi "tak" na wszystko. Porównanie może być fałszywe: `3 > 5` pyta, czy 3 jest większe niż 5, a nie jest.
- Ta odpowiedź czyta każdy znak odwrotnie (`<` jako "większe niż"). Szeroki koniec znaku wskazuje większą liczbę: w `3 < 5` ostrze jest po stronie mniejszej.
verify: output
explain: Każda linia to osobne pytanie i dostaje własną odpowiedź: `3 < 5` to true, `3 > 5` to false, `4 === 4` to true.
:::

:::predict
id: p_recalc
q: Co wypisze ten program?
code:
  let {{points}} = 7;
  {{show}}(`${{{points}} === 7}`);
  {{points}} = 3;
  {{show}}(`${{{points}} === 7}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- answer_not_recalculated
- -
- assign_vs_compare
why:
- Ta odpowiedź pamięta pierwszą odpowiedź. Porównanie liczy się od nowa za każdym razem, gdy jego linia się wykonuje, z wartościami, jakie zmienne mają w tej chwili: po `{{points}} = 3;` odpowiedź się zmienia.
- Zgadza się. Przy pierwszym pytaniu `{{points}}` ma 7, więc odpowiedź to `true`. Linia 3 zapisuje 3, więc przy drugim pytaniu odpowiedź to `false`.
- Ta odpowiedź traktuje `{{points}} === 7` w linii 2 tak, jakby zapisywało 7 albo było fałszywe od początku. Ono tylko pyta: zmienna ma tam 7, więc odpowiedź to `true`.
verify: output
explain: `===` tylko pyta, z wartościami tej chwili. To `=` zmienia zmienną, a kolejne pytanie dostaje wtedy nową odpowiedź.
:::

## Wypełnij tabelę

Zmienna też może trzymać `true` albo `false`. Wpisuj je jako `true` i `false`.

:::trace
id: tr_bool
q: Wpisz wartości po każdej linii.
code:
  let {{priceA}} = 20;
  let {{priceB}} = 25;
  let {{cheaper}} = {{priceA}} < {{priceB}};
  {{priceA}} = 30;
  {{cheaper}} = {{priceA}} < {{priceB}};
vars: {{priceA}}, {{priceB}}, {{cheaper}}
rows:
- 1 | 20 | - | -
- 2 | =20 | 25 | -
- 3 | =20 | =25 | true
- 4 | 30 | =25 | =true
- 5 | =30 | =25 | false
slip: Pamiętaj, że porównanie liczy się z wartościami z tej chwili, a jego odpowiedź zostaje zapisana. Linia 3 zapisuje odpowiedź dla 20 i 25. Linia 4 zmienia tylko cenę, nie odpowiedź; dopiero linia 5 liczy nową odpowiedź, teraz dla 30 i 25.
explain: Odpowiedź w `{{cheaper}}` została obliczona w linii 3 i została `true`, gdy linia 4 zmieniła cenę. Zmienia się dopiero, gdy linia 5 zadaje pytanie jeszcze raz z nową ceną: 30 nie jest mniejsze niż 25, więc `false`.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_two
q: Ułóż linie w kolejności, która działa: najpierw dwie ceny, potem pytanie "czy pierwsza cena jest mniejsza niż druga?", potem pytanie "czy pierwsza cena jest większa niż druga?".
lines:
  let {{priceA}} = 20;
  let {{priceB}} = 25;
  {{show}}(`${{{priceA}} < {{priceB}}}`);
  {{show}}(`${{{priceA}} > {{priceB}}}`);
slip: Linia, która używa ceny, zadziała dopiero po linii, która ją tworzy. Potem ułóż dwa pytania w kolejności z zadania: najpierw "mniejsze niż", potem "większe niż".
explain: Obie ceny muszą istnieć, zanim pytanie ich użyje, więc ich linie `let` idą pierwsze. Potem dwa pytania w takiej kolejności, w jakiej zadano.
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Uzupełnij program. Pierwsze pytanie sprawdza, czy `{{priceA}}` jest większe niż `{{priceB}}`, drugie, czy są równe.
code:
  let {{priceA}} = 30;
  let {{priceB}} = 25;
  {{show}}(`${{{priceA}} ___ {{priceB}}}`);
  {{show}}(`${{{priceA}} ___ {{priceB}}}`);
answers:
- >
- ===
slip: Najpierw wypowiedz każde pytanie na głos. "Większe niż" to znak, którego otwarta strona jest zwrócona do pierwszej ceny. "Jest równe" to ten z trzema znakami, bo pojedyncze `=` zapisałoby wartość zamiast pytać.
explain: `>` czytamy "większe niż", a `===` czytamy "jest równe". Dla 30 i 25 program wypisze `true`, potem `false`.
:::

## Teraz Ty

Kod startowy zapisuje dwie ceny w liniach, które kończą się na `// {{input}}`. Testy zmieniają te linie i uruchamiają Twój program jeszcze raz. Napisz pod nimi dwie linie. Pierwsza pokazuje, czy `{{priceA}}` jest **mniejsze niż** `{{priceB}}`. Druga pokazuje, czy są **równe**. Każda odpowiedź jest zapisana szablonem, po jednej w linii, w tej kolejności. Potem naciśnij **Sprawdź odpowiedzi**.

Gdy linia nie działa, pamiętaj regułę z tej lekcji: `=` zapisuje, `===` pyta.
