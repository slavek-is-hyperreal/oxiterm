---
title: Własny typ danych
summary: Struct łączy wartości, które do siebie należą, i może mieć własne funkcje.
checks:
  check_area: area() prostokąta 3 x 4 to 12
  check_square: makeSquare(5) to 5 x 5
  check_label: label() daje "3 x 4"
  check_grow: grow(2) zamienia prostokąt 2 x 3 w 4 x 5
---
Witaj na poziomie 1. Dotąd każda wartość była pojedynczą liczbą albo tekstem. Prawdziwe rzeczy mają kilka części: prostokąt ma szerokość **i** wysokość. **Struct** (od „structure”, struktura) to Twój własny typ, który łączy nazwane wartości, czyli **pola**:

```oxs
struct Point {
  x: i32;
  y: i32;
}

function origin(): Point {
  return { x: 0, y: 0 };
}
```

Tworzysz go klamrami i polami: `{ x: 0, y: 0 }`. OxiScript musi wiedzieć, o który struct chodzi, i dowiaduje się z miejsca: tu funkcja mówi, że zwraca `Point`. Pole odczytujesz kropką: `p.x`.

## Funkcje należące do structa

Funkcja zapisana wewnątrz structa nazywa się **metodą**. W środku `this` oznacza sam struct:

```oxs
struct Counter {
  count: i32;

  isZero(): bool {
    return this.count === 0;
  }

  mutating add(n: i32): void {
    this.count = this.count + n;
  }
}
```

Metodę wywołujesz kropką: `c.isZero()`. Metoda, która **zmienia** struct, musi mieć przy sobie słowo `mutating`, żeby zmiana nigdy Cię nie zaskoczyła. Struct jest **wartością**: gdy skopiujesz go do innej zmiennej, dostajesz niezależną kopię, a zmiana jednej nie rusza drugiej. Metoda `mutating` wymaga zmiennej zrobionej przez `let`, bo `const` zabrania zmian.

## Twoja kolej

Uzupełnij luki w `Rect`:

1. `area()`: szerokość razy wysokość. Użyj `this.width`.
2. `grow(by)`: wydłuż **oba** boki o `by`.
3. `makeSquare(side)`: prostokąt, w którym oba boki mają długość `side`.
4. `label(r)`: tekst w rodzaju `3 x 4`.

:::details Podpowiedź
`makeSquare`: `return { width: side, height: side };`. W `grow`: `this.width = this.width + by;` i to samo dla wysokości. `label`: tekst w odwrotnych apostrofach z `${r.width} x ${r.height}`.
:::
