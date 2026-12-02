---
title: Własne polecenie: funkcja
summary: Naucz żółwia nowego polecenia, kwadratu o dowolnym boku, i użyj go trzy razy.
checks:
  check_squares: Rysunek to trzy kwadraty obok siebie, tak jak oczekiwany
  check_function: Program definiuje funkcję kwadrat
---
**Cel.** Napiszesz własne polecenie `{{square}}(...)` i narysujesz nim trzy kwadraty. Potrzebna jest pętla i zmienna z poprzednich lekcji.

**{{function}}** to polecenie, które sam wymyślasz i któremu dajesz nazwę. Piszesz ją raz, a potem używasz tyle razy, ile trzeba.

```oxs
function {{square}}({{side}}: i32): void {
  for (const i of range(0, 4)) {
    {{forward}}({{side}});
    {{right}}();
  }
}
{{square}}(30);
```

* `function {{square}}` mówi: tu jest nowe polecenie o nazwie `{{square}}`.
* W nawiasie stoi **{{parameter}}**: `{{side}}`. To nazwa liczby, którą dostaje funkcja, gdy ją używasz. Parametr działa jak zmienna, ale zna go tylko ta funkcja.
* `: i32` to {{type}} liczby: `i32` znaczy liczba całkowita. `: void` po nawiasie znaczy, że funkcja nic nie oddaje, tylko rysuje.
* `{{square}}(30);` to **{{call}}**: funkcja rusza i `{{side}}` ma w niej wartość 30.

Jest jeszcze jedno polecenie, `{{jump}}(50);`: żółw idzie 50 kroków tam, gdzie patrzy, ale niczego nie rysuje. Robi przerwę między dwoma kwadratami.

Samo napisanie funkcji niczego nie rysuje. Rysuje dopiero wywołanie. Funkcja widzi tylko swoje parametry: zmiennej z zewnątrz, na przykład `let` przed funkcją, w niej nie użyjesz.

## Przewidź

:::predict
id: p_fn
q: Który rysunek narysuje ten program?
code:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
  {{jump}}(50);
  {{square}}(20);
options:
- pic: || pusty rysunek: nic nie narysowano
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{jump}}(50); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || dwa kwadraty o boku 30
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{jump}}(50); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); || kwadrat o boku 30, przerwa, mały kwadrat o boku 20
answer: 3
tags:
- function_not_called
- param_ignored
- -
verify: picture
explain: Każde wywołanie ma własną liczbę: pierwszy kwadrat ma bok 30, a drugi 20. Po każdym kwadracie żółw wraca do rogu, z którego zaczął, więc skok o 50 zaczyna się z tego samego miejsca.
why:
- Nie. Funkcja jest zapisana i wywołana, więc rysuje. Wywołania `{{square}}(30);` i `{{square}}(20);` uruchamiają jej polecenia.
- Nie. Wtedy oba kwadraty miałyby ten sam bok. Parametr `{{side}}` dostaje nową wartość przy każdym wywołaniu, więc drugie wywołanie rysuje kwadrat o boku 20.
- Tak. Pierwsze wywołanie rysuje kwadrat o boku 30, `{{jump}}(50)` robi przerwę bez rysowania, a drugie wywołanie rysuje mniejszy kwadrat o boku 20.
:::

:::predict
id: p_calls
q: Funkcja `{{square}}` jest zapisana, a program ma tylko jedno wywołanie. Ile kwadratów narysuje?
value: 1
tag: function_not_called
explain: Funkcja rysuje tylko wtedy, gdy ktoś ją wywoła. Jedno wywołanie to jeden kwadrat.
whyWrong: Funkcja rysuje tylko wtedy, gdy się ją wywoła: samo zapisanie niczego nie rysuje, a każde wywołanie to jeden kwadrat. Policz wywołania `{{square}}(...)` poza definicją.
:::

## Uruchom

Przepisz przykład z początku lekcji do edytora i naciśnij **Uruchom**. Czy rysunek zgadza się z tym, co przewidziano?

## Śledź wywołania

Tabela pokazuje stan po każdym wywołaniu lub skoku. Po wyjściu z funkcji parametr `{{side}}` już nie istnieje, więc jego kolumna jest pusta.

:::trace
id: tr_calls
tag: square_returns
q: Wpisz stan żółwia po każdej linii wywołania.
code:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
  {{jump}}(50);
  {{square}}(20);
vars: {{side}}, x, y, {{direction}}
sim: {{side}}, x, y, d
rows:
- 7 | - | 40 | 40 | 90
- 8 | - | 90 | =40 | =90
- 9 | - | 90 | 40 | 90
explain: Kwadrat kończy się w tym samym miejscu i z tym samym kierunkiem, z którego zaczął: cztery skręty o 90 to pełny obrót. Dlatego po każdym wywołaniu x i y nie zmieniają się.
hint: Cztery skręty o 90 to pełny obrót, więc kwadrat kończy się w rogu, z którego zaczął, i patrzy w tę samą stronę. Tylko skok zmienia x, więc patrz na linie z `{{jump}}`.
:::

## Przykład z planem

Funkcja ma dwa kroki planu: nazwa z parametrem i to, co funkcja rysuje.

```oxs
// {{cFn1}}
function {{square}}({{side}}: i32): void {
  // {{cFn2}}
  for (const i of range(0, 4)) {
    {{forward}}({{side}});
    {{right}}();
  }
}
{{square}}(40);
```

## Uzupełnij luki

:::faded
id: fd_fn
tag: param_ignored
q: Dokończ funkcję i wywołaj ją dla boku 40.
code:
  function ___({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}(___);
      {{right}}();
    }
  }
  {{square}}(___);
answers:
- {{square}}
- {{side}}
- 40
explain: Nazwa funkcji jest taka sama w definicji i w wywołaniu. W środku używamy parametru, a w wywołaniu podajemy liczbę.
hint: Nazwa funkcji jest taka sama w definicji i w wywołaniu. W środku długość to parametr `{{side}}`, a liczba 40 stoi tylko w wywołaniu.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_fn
tag: function_not_called
q: Ułóż program: najpierw definicja funkcji, potem jej wywołanie.
lines:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
explain: Funkcja musi być zapisana, zanim ją wywołasz. Wywołanie jest na końcu.
hint: Najpierw cała funkcja, aż do nawiasu zamykającego, a dopiero potem wywołanie, bo funkcję trzeba zapisać, zanim się ją wywoła.
:::

## Zmień i zobacz

Dopisz pod wywołaniem `{{jump}}(40);` i `{{square}}(10);`. Co się stało z rysunkiem? Potem zmień w funkcji `range(0, 4)` na `range(0, 3)`. Czy zmiana funkcji zmienia wszystkie jej wywołania?

## Teraz Ty

Napisz funkcję `{{square}}` jak w przykładzie, a potem wywołaj ją trzy razy z bokiem 20: kwadrat, skok o 30, kwadrat, skok o 30, kwadrat. Drugi test sprawdza, czy zapisano funkcję `{{square}}`.
