---
title: I, lub, nie
summary: Łącz fakty, które są true albo false, znakami "i", "lub" i "nie". Czytaj odpowiedzi na prawdziwych faktach, takich jak deszcz i parasol.
checks:
  check_gate_1: Z kluczem i bez klątwy brama się otwiera
  check_gate_2: Bez klucza i bez klątwy brama zostaje zamknięta
  check_gate_3: Z kluczem i z klątwą brama zostaje zamknięta
  check_gate_4: Bez klucza i z klątwą brama zostaje zamknięta
---
**Cel.** Na końcu potrafisz połączyć dwa fakty w jedno pytanie i wiesz, kiedy jest ono `true`.

**Potrzebujesz:** `true`, `false` oraz `if` i `else` z wcześniejszych lekcji.

**Fakt** to coś, co jest prawdą albo fałszem: "pada deszcz", "bohater ma klucz". Program trzyma fakt w zmiennej, jako `true` albo `false`. Fakty łączą trzy znaki. Każdy ma odczyt: {{ps:&&}}. {{ps:||}}. {{ps:!}}.

```oxs
// {{cFacts}}
let {{rain}} = true;
let {{umbrella}} = false;
// {{cDecide}}
{{show}}(`${{{rain}} && {{umbrella}}}`);
{{show}}(`${{{rain}} || {{umbrella}}}`);
{{show}}(`${!{{umbrella}}}`);
```

Ten program wypisuje `false`, `true`, `true`. **Tabela prawdy** poniżej wymienia wszystkie kombinacje dwóch faktów. Czytaj ją wiersz po wierszu na prawdziwych faktach: A = "pada deszcz", B = "mam parasol".

| A deszcz | B parasol | `A && B` i | `A \|\| B` lub | `!B` nie B |
|---|---|---|---|---|
| true | true | true | true | false |
| true | false | false | true | true |
| false | true | false | true | false |
| false | false | false | false | true |

* **i** (`&&`): true tylko wtedy, gdy **oba** fakty są true.
* **lub** (`||`): true, gdy **przynajmniej jeden** fakt jest true. Gdy oba są true, też jest true. Nie tak jak w mowie: "herbata lub kawa" często znaczy jedno z dwojga, ale w programie `||` dopuszcza oba.
* **nie** (`!`): odwraca odpowiedź.

**Dwa pytania w jednym.** Żeby powiedzieć "wiek większy niż 10 i mniejszy niż 15", zapisz dwa pytania osobno i połącz je: `{{age}} > 10 && {{age}} < 15`. Zapis `10 < {{age}} < 15`, jak w matematyce, jest **niedozwolony**: sprawdzarka go odrzuca.

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos `{{rain}} || {{clouds}}`?
options:
- deszcz lub chmury, albo jedno i drugie
- deszcz lub chmury, ale nie oba naraz
- deszcz i chmury
answer: 1
tags:
- -
- or_exclusive
- and_vs_or
why:
- Tak. `||` jest true, gdy przynajmniej jeden fakt jest true, także wtedy, gdy oba są true.
- Nie. Tak często brzmi "lub" w mowie. W programie `||` jest true również wtedy, gdy oba fakty są true.
- Nie. To jest `&&`. Dla `||` wystarczy jeden fakt.
explain: `||` czytamy "lub (jedno z dwojga albo oba)".
:::

:::predict
id: p_and
q: Pada deszcz, a bohater nie ma parasola. Co wypisze ten program?
code:
  let {{rain}} = true;
  let {{umbrella}} = false;
  {{show}}(`${{{rain}} && {{umbrella}}}`);
options:
- true
- false
answer: 2
tags:
- and_vs_or
- -
why:
- Nie. `&&` potrzebuje, żeby oba fakty były true. Tu tylko deszcz jest true, a to za mało.
- Tak. Fakt o parasolu jest false, a `&&` jest true tylko wtedy, gdy oba są true.
verify: output
:::

:::predict
id: p_or
q: Pada deszcz i jest pochmurno. Co wypisze ten program?
code:
  let {{rain}} = true;
  let {{clouds}} = true;
  {{show}}(`${{{rain}} || {{clouds}}}`);
options:
- true
- false
answer: 1
tags:
- -
- or_exclusive
why:
- Tak. Przynajmniej jeden fakt jest true, więc `||` jest true. Nie szkodzi, że oba są.
- Nie. Wiele osób myśli, że "lub" znaczy jedno z dwojga. W programie `||` jest true także wtedy, gdy oba fakty są true.
verify: output
:::

:::predict
id: p_chain
q: Która linia pyta "wiek większy niż 10 i mniejszy niż 15"?
options:
- {{age}} > 10 && {{age}} < 15
- 10 < {{age}} < 15
- {{age}} > 10 || {{age}} < 15
answer: 1
tags:
- -
- comparison_chain
- and_vs_or
why:
- Tak. Dwa osobne pytania połączone przez `&&`: oba muszą być true.
- Nie. Taki łańcuch jest zapisany jak w matematyce, ale program go odrzuca. Każde porównanie potrzebuje własnych dwóch stron, więc zapisz dwa pytania i połącz je.
- Nie. Przy `||` wystarczy, że jedno pytanie jest true, a każda liczba jest większa niż 10 albo mniejsza niż 15. Połączone przez `||` pytanie byłoby true dla każdego wieku.
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem zmień `true` i `false` w pierwszych dwóch liniach i przeczytaj odpowiedzi z pomocą tabeli.

## Śledź program

:::trace
id: tr_logic
q: Wypełnij tabelę. Co program wypisuje po każdej linii?
code:
  let {{rain}} = true;
  let {{umbrella}} = false;
  {{show}}(`${{{rain}} && {{umbrella}}}`);
  {{show}}(`${{{rain}} || {{umbrella}}}`);
  {{show}}(`${!{{umbrella}}}`);
vars: wypisuje
rows:
- 3 | false
- 4 | true
- 5 | true
explain: Tylko deszcz jest true. "I" potrzebuje obu, więc false. "Lub" potrzebuje jednego, więc true. "Nie" zamienia fałszywy parasol na true.
hint: Zamień nazwy na ich wartości, a potem użyj tabeli powyżej. Wpisz true albo false małymi literami.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_gate
q: Ułóż linie w kolejności. Zasady: najpierw klucz, potem klątwa, potem decyzja, w której otwarta brama jest przed zamkniętą.
lines:
  let {{key}} = true;
  let {{cursed}} = false;
  if ({{key}} && !{{cursed}}) {
    {{show}}("{{msgGateOpen}}");
  } else {
    {{show}}("{{msgGateShut}}");
  }
explain: Fakty muszą istnieć, zanim decyzja ich użyje. Warunek łączy dwa fakty, a pierwszy blok wykonuje się, gdy warunek jest true.
hint: Najpierw dwa fakty. Potem linia z `if`, jej pierwszy blok, linia z `else`, drugi blok i zamykający nawias.
:::

## Uzupełnij luki

:::faded
id: fd_join
q: Dokończ program. Bohater bierze parasol, gdy pada lub jest pochmurno. Druga decyzja wypisuje tekst, gdy nie pada.
code:
  let {{rain}} = true;
  let {{clouds}} = false;
  if ({{rain}} ___ {{clouds}}) {
    {{show}}("{{msgUmbrella}}");
  }
  if (___{{rain}}) {
    {{show}}("{{msgNoUmbrella}}");
  }
answers:
- ||
- !
explain: "Lub" to `||`: wystarczy jeden fakt. "Nie" to `!`: odwraca deszcz, więc blok wykonuje się, gdy deszczu nie ma.
hint: Pierwsza luka potrzebuje "lub": dwie pionowe kreski. Druga luka potrzebuje "nie": jeden znak przed nazwą.
:::

## Teraz Ty

W edytorze są dwa fakty: bohater ma klucz i bohater jest przeklęty. Pod nimi napisz decyzję. Brama otwiera się (`{{msgGateOpen}}`), gdy bohater ma klucz **i** **nie** jest przeklęty. W każdym innym przypadku zostaje zamknięta (`{{msgGateShut}}`). Testy wypróbowują wszystkie cztery kombinacje dwóch oznaczonych linii (kończą się na `// {{input}}`). Potem naciśnij **Sprawdź odpowiedzi**.
