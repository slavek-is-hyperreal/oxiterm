---
title: Struktura trzyma wartość w całości
summary: Struktura grupuje nazwane pola w jedną wartość. Kopia jest niezależna, a metoda mutating zmienia tylko pudełko, na którym ją wywołano.
checks:
  check_boxes: Rysunek ma dwa obrysy pudełek, małe i przesunięte większe, tak jak oczekiwany
---
**Cel.** Zapiszesz pudełko (jego miejsce i rozmiar) w `struct`, zrobisz jego kopię i zmienisz tylko kopię. Potrzebujesz rysowania z AD.1. Ta lekcja przygotowuje piłkę z AD.2.

`struct` grupuje kilka nazwanych wartości, czyli **pola**, w jedną wartość. Tu pudełko ma dwa pola: `x` (miejsce) i `{{sizeField}}` (rozmiar). Zapis `a.x` czyta pole.

**Metoda** to funkcja należąca do struktury. Metoda `mutating` może zmieniać pola pudełka, na którym ją wywołano. W środku `this` oznacza właśnie to pudełko. `struct` jest wartością: `let b = a;` robi {{copy}}, która od `a` już nie zależy.

```oxs
import { Canvas } from "host:canvas";

struct {{boxType}} {
  x: i32;
  {{sizeField}}: i32;

  mutating {{growFn}}(n: i32): void {
    this.{{sizeField}} = this.{{sizeField}} + n;
  }
}

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  const a: {{boxType}} = { x: 10, {{sizeField}}: 20 };
  // {{cStruct1}}
  let b: {{boxType}} = a;
  // {{cStruct2}}
  b.{{growFn}}(10);
  // {{cStruct3}}
  {{canvasVar}}.rect(a.x, 20, a.{{sizeField}}, a.{{sizeField}}, {{canvasVar}}.rgb(40, 90, 200), false);
}
```

Kopia `b` musi być zadeklarowana przez `let`, bo metoda `mutating` ją zmienia. Pudełko `a` jest tylko czytane, więc wystarczy `const`.

## Przewidź

:::predict
id: p_copy
q: Ile wynosi `a.{{sizeField}}` po wykonaniu tego programu?
code:
  struct {{boxType}} {
    {{sizeField}}: i32;
    mutating {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a: {{boxType}} = { {{sizeField}}: 20 };
    let b: {{boxType}} = a;
    b.{{growFn}}(10);
  }
options:
- 20
- 30
- 10
answer: 1
tags:
- -
- struct_is_shared
- -
why:
- Tak. `let b = a;` kopiuje strukturę, więc `b` to osobne pudełko. `b.powieksz(10)` zmienia tylko `b`, a `a.rozmiar` zostaje 20.
- Nie. Tak byłoby, gdyby `b` było drugą nazwą tego samego pudełka. `struct` jest wartością, więc `b` to niezależna kopia i `a` się nie zmienia.
- Nie. W programie nic nie robi rozmiaru 10: pole zaczyna od 20, a `powieksz` dodaje 10 tylko do kopii.
explain: Struktura jest kopiowana przy przypisaniu. Po `let b = a;` oba pudełka żyją osobno, a metoda mutating zmienia tylko to pudełko, na którym ją wywołano.
:::

:::predict
id: p_size
q: Ile wynosi `b.{{sizeField}}` na końcu tego samego programu? Wpisz liczbę.
code:
  struct {{boxType}} {
    {{sizeField}}: i32;
    mutating {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a: {{boxType}} = { {{sizeField}}: 20 };
    let b: {{boxType}} = a;
    b.{{growFn}}(10);
  }
value: 30
tag: struct_is_shared
whyWrong: Jeśli wpisano 20, pominięto to, że `powieksz` zmieniło kopię: `b` zaczęło od 20 i dostało 10 więcej. Jeśli wpisano 10, wzięto liczbę, którą się dodaje, a nie rozmiar, do którego się ją dodaje.
explain: `b` zaczyna jako kopia `a`, więc ma rozmiar 20, a `powieksz(10)` dodaje do niego 10: razem 30.
:::

## Uruchom

Wpisz do edytora program z przykładu poniżej i naciśnij **Uruchom**. Które pudełko widać, stare czy powiększone?

## Śledź pudełka

:::trace
id: tr_boxes
q: Wpisz rozmiar każdego pudełka po każdej linii tego programu.
code:
  struct {{boxType}} {
    {{sizeField}}: i32;
    mutating {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a: {{boxType}} = { {{sizeField}}: 20 };
    let b: {{boxType}} = a;
    b.{{growFn}}(10);
    b.{{growFn}}(5);
  }
vars: a.{{sizeField}}, b.{{sizeField}}
rows:
- 8 | =20 | -
- 9 | =20 | 20
- 10 | =20 | 30
- 11 | =20 | 35
hint: Linia 9 robi z `b` kopię o rozmiarze 20. Każde następne `powieksz` zmienia tylko `b`, więc kolumna `a` się nie rusza.
explain: `b` zaczyna jako kopia `a` (20), potem rośnie o 10 i o 5, więc kończy na 35. Rozmiar `a` w każdym wierszu to 20, bo kopia jest niezależna.
:::

## Uzupełnij luki

:::faded
id: fd_move
q: Dokończ metodę, która przesuwa pudełko, i jej wywołanie.
code:
  struct {{boxType}} {
    x: i32;
    mutating {{moveFn}}(dx: i32): void {
      ___.x = this.x ___ dx;
    }
  }
  export function main(): void {
    let b: {{boxType}} = { x: 10 };
    b.{{moveFn}}(60);
  }
answers:
- this
- +
hint: Pierwsza luka to słowo oznaczające pudełko, na którym wywołano metodę, a druga to znak, który dodaje krok `dx` do starego miejsca.
explain: `this` to pudełko, na którym wywołano metodę, a `this.x + dx` to jego stare miejsce przesunięte o `dx`. Wywołanie `b.przesun_o(60)` zmienia tylko `b`.
:::

## Zmień i zobacz

W przykładzie przenieś linię `b.powieksz(10);` nad `let b = a;` i zmień nazwę na `a.powieksz(10);` (najpierw zrób z `a` zmienną `let`). Jak wygląda teraz narysowane pudełko i dlaczego?

## Teraz Ty

Edytor rysuje pudełko `a`. Pod nim zrób kopię `b` pudełka `a`, przesuń `b` o 60 w prawo i powiększ o 10, a potem narysuj oba pudełka przez `rect(x, 20, rozmiar, rozmiar, kolor, false)`: jedno z `a`, drugie z `b`. Naciśnij **Sprawdź odpowiedzi**, żeby zobaczyć swój rysunek obok oczekiwanego.
