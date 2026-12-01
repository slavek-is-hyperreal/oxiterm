---
title: Tak albo nie, prawda albo fałsz
summary: Porównanie to pytanie z odpowiedzią tak albo nie. W programie odpowiedzi to true i false. Poznaj znaki mniejsze niż, większe niż i równe.
checks:
  check_ask_1: Dla 100 punktów program wypisuje false, false, true
  check_ask_2: Dla 60 punktów wypisuje false, false, false
  check_ask_3: Dla 150 punktów wypisuje true, false, false
---
**Cel.** Na końcu potrafisz zadać w programie pytanie o liczbę i odczytać odpowiedź.

**Potrzebujesz:** zmiennych i szablonów (lekcje 2 i 3) oraz porównywania liczb jak w szkole: czy 7 jest większe niż 5? Znaki `<` i `>` znasz z matematyki. Znak `===` jest nowy.

**Porównanie** to pytanie, na które można odpowiedzieć tylko tak albo nie. W programie obie odpowiedzi mają nazwy: **`true`** (tak) i **`false`** (nie). Wartość, która jest `true` albo `false`, nazywa się **bool**. Strona wypisuje ją jako słowo.

```oxs
// {{cPoints}}
let {{points}} = 120;
// {{cAsk}}
{{show}}(`${{{points}} > 100}`);
{{show}}(`${{{points}} < 100}`);
{{show}}(`${{{points}} === 120}`);
```

Szablon, jak w lekcji 3, wypisuje to, co stoi między `${` i `}`. Tu nie jest to sama nazwa, tylko całe pytanie, a szablon wypisuje jego odpowiedź. Program wypisuje `true`, potem `false`, potem `true`. Trzy znaki, każdy z odczytem: {{ps:>}}. {{ps:<}}. {{ps:===}}.

* `{{points}} > 100` pyta: "punkty większe niż 100?" 120 to więcej niż 100, więc **true**.
* `{{points}} < 100` pyta: "punkty mniejsze niż 100?" Nie, więc **false**. Szeroka, otwarta strona znaku zwraca się do większej liczby.
* `{{points}} === 120` pyta: "punkty równe 120?" Tak, **true**.

**Nie myl `=` i `===`.** Jedno `=` **zapisuje** wartość (to polecenie, czytane "staje się"). Trzy `===` **pytają** (czytamy "jest równe"). Dwóch znaków `==` w tym języku nie ma.

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos `{{points}} === 120`?
options:
- {{points}} jest równe 120
- {{points}} staje się 120
- {{points}} jest większe niż 120
answer: 1
tags:
- -
- equals_vs_compare
- sign_direction
why:
- Tak. Trzy znaki równości pytają: czy wartość zapisana pod {{points}} jest taka sama jak 120? Odpowiedź to true albo false.
- Nie. "Staje się" to odczyt pojedynczego `=`, które zapisuje wartość. Trzy znaki niczego nie zapisują, tylko pytają.
- Nie. "Większe niż" to znak `>`. Znak `===` pyta, czy dwie rzeczy są takie same.
explain: `===` zadaje pytanie, a jego odpowiedzią jest true albo false. Nigdy nie zmienia zapisanej wartości.
:::

:::predict
id: p_edge
q: Bohater ma dokładnie 50 punktów. Co wypisze ten program?
code:
  let {{points}} = 50;
  {{show}}(`${{{points}} > 50}`);
  {{show}}(`${{{points}} < 50}`);
  {{show}}(`${{{points}} === 50}`);
options:
- false / false / true
- true / false / true
- false / true / false
answer: 1
tags:
- -
- boundary_equal
- sign_direction
why:
- Tak. 50 nie jest większe niż 50 i nie jest mniejsze niż 50. Jest równe 50.
- Nie. `>` znaczy ściśle większe niż: 50 nie jest większe niż 50, tylko takie samo. "Takie samo" mówi dopiero `===`.
- Nie. Znaki są pomylone: 50 nie jest mniejsze niż 50, a jest równe 50, więc ostatnia odpowiedź to true.
verify: output
:::

:::predict
id: p_text
q: Co wypisze ten program? Uważaj na wielkie litery.
code:
  let {{name}} = "{{valA}}";
  {{show}}(`${{{name}} === "{{valA}}"}`);
  {{show}}(`${{{name}} === "{{valLow}}"}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- text_exact
- -
- text_exact
why:
- Nie. Porównanie tekstu jest dokładne, litera po literze, także wielkie litery. "{{valLow}}" to nie ten sam tekst co "{{valA}}".
- Tak. Pierwszy tekst jest dokładnie tym zapisanym. Drugi różni się pierwszą literą, więc nie jest równy.
- Nie. Pierwszy to ten sam tekst, który jest zapisany, więc jest true.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem zmień 120 na 100 i uruchom jeszcze raz. Które z trzech odpowiedzi się zmieniły i dlaczego?

## Śledź program

:::trace
id: tr_ask
q: Wypełnij tabelę. Co program wypisuje po każdej linii?
code:
  let {{points}} = 50;
  {{show}}(`${{{points}} > 50}`);
  {{show}}(`${{{points}} < 100}`);
  {{show}}(`${{{points}} === 50}`);
vars: {{points}}, wypisuje
rows:
- 1 | 50 | -
- 2 | =50 | false
- 3 | =50 | true
- 4 | =50 | true
explain: 50 nie jest większe niż 50, 50 jest mniejsze niż 100, a 50 jest równe 50. Zapisana wartość się nie zmienia: pytanie niczego nie zmienia.
hint: Odpowiedz na każde pytanie dla wartości 50. Wpisz true albo false małymi literami. Linia, która tylko pyta, nie zmienia tego, co jest zapisane.
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Dokończ program. Pierwsza linia pyta "punkty większe niż 100?", a druga "punkty równe 120?".
code:
  let {{points}} = 120;
  {{show}}(`${{{points}} ___ 100}`);
  {{show}}(`${{{points}} ___ 120}`);
answers:
- >
- ===
explain: `>` to większe niż, a `===` (trzy znaki) to równe.
hint: Przeczytaj każde pytanie na głos, wypowiadając znaki. Pierwsze pyta o "większe niż", drugie o "równe": trzy znaki równości.
:::

## Teraz Ty

W edytorze są punkty bohatera. Pod nimi napisz trzy linie. Każda pokazuje szablonem odpowiedź na jedno pytanie. Pierwsze: czy punkty są większe niż 100? Drugie: czy punkty są mniejsze niż 50? Trzecie: czy punkty są równe 100? Testy zmieniają oznaczoną linię (kończy się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
