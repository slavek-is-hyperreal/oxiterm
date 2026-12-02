---
title: Wartości i zmienne
summary: Tekst, liczby, const i let oraz jak wstawić wartość w środek zdania.
checks:
  check_report: report(2) daje "Lives left: 2"
  check_lives: livesLeft() daje 2
---
**Program** to lista poleceń dla komputera. Twój będzie napisany w OxiScript, a komputer wykona polecenia od góry do dołu. Naciśnij teraz **Uruchom**: program w edytorze wypisze `Hello, Oxi!` w polu Wynik.

## Wartości

**Wartość** to kawałek informacji. Jest ich wiele rodzajów, na początek wystarczą dwa:

- tekst, zapisany w cudzysłowie: `"Hello, Oxi!"`. Programiści mówią na niego **string** (po angielsku „sznur”, tu: sznur liter);
- liczby całkowite: `3`, `42`, `-7`. W OxiScript tak zapisana liczba całkowita ma typ `i32` (32-bitowa liczba całkowita; na razie nie przejmuj się tym 32).

## Zmienne

**Zmienna** to pudełko z nazwą, w którym leży wartość, żeby można było z niej później skorzystać. Robi się ją słowem kluczowym:

- `const` robi pudełko, którego wartość nigdy się nie zmienia: `const name = "Oxi";`
- `let` robi pudełko, którego wartość możesz zmienić później: `let lives = 3;`, a potem `lives = lives - 1;`

Każde polecenie kończy się średnikiem `;`, tak jak zdanie kropką. Jeśli go zapomnisz, edytor pokaże błąd ze wskazaniem linii; średnik trzeba dopisać ręcznie.

## Tekst z wartością w środku

Między odwrotnymi apostrofami (znak na klawiszu obok `1`) możesz wstawić wartość w zdanie przez `${...}`:

```oxs
function greet(name: string): string {
  return `Hello, ${name}!`;
}
```

`function` tworzy nazwaną recepturę. `greet` dostaje `name` i oddaje (`return`) tekst. Funkcje poznasz porządnie w lekcji 4, na razie tylko uzupełniasz luki.

## Twoja kolej

W szablonie są dwie małe receptury z lukami:

1. `livesLeft()`: gracz ma 3 życia i traci jedno. Zmień zmienną tak, żeby wynik wynosił 2.
2. `report(lives)`: oddaj tekst `Lives left: ` i po nim liczbę żyć, używając tekstu z apostrofami.

Naciśnij **Sprawdź odpowiedzi**. Każda linijka pokaże, czy dana część jest dobra, a jeśli nie, co poszło nie tak.

:::details Podpowiedź
W `livesLeft`, między linijką z `let` a linijką z `return`, wpisz `lives = lives - 1;`. W `report` odpowiedź to jedna linijka zaczynająca się od `return` i tekstu między odwrotnymi apostrofami, w którym jest `${lives}`.
:::
