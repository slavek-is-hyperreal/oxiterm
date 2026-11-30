---
title: Your own data type
summary: A struct groups values that belong together, and can have its own functions.
checks:
  check_area: area() of a 3 x 4 rectangle is 12
  check_square: makeSquare(5) is 5 x 5
  check_label: label() gives "3 x 4"
  check_grow: grow(2) makes a 2 x 3 rectangle 4 x 5
---
Welcome to level 1. Until now every value was a single number or text. Real things have several parts: a rectangle has a width **and** a height. A **struct** (short for "structure") is your own type that groups named values, called **fields**:

```oxs
struct Point {
  x: i32;
  y: i32;
}

function origin(): Point {
  return { x: 0, y: 0 };
}
```

You build one with curly brackets and the fields, `{ x: 0, y: 0 }`. OxiScript needs to know which struct you mean, and it learns it from the place: here the function says it returns a `Point`. Read a field with a dot: `p.x`.

## Functions that belong to the struct

A function written inside a struct is called a **method**. Inside it, `this` is the struct itself:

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

You call a method with a dot, `c.isZero()`. A method that **changes** the struct must be marked `mutating`, so the change never surprises you. A struct is a **value**: when you copy it into another variable, you get an independent copy, and changing one does not change the other. A `mutating` method needs the variable to be made with `let`, because `const` forbids change.

## Your turn

Fill in the gaps of `Rect`:

1. `area()`: width times height. Use `this.width`.
2. `grow(by)`: make **both** sides `by` longer.
3. `makeSquare(side)`: a rectangle with both sides equal to `side`.
4. `label(r)`: text like `3 x 4`.

:::details Hint
`makeSquare`: `return { width: side, height: side };`. In `grow`: `this.width = this.width + by;` and the same for the height. `label`: a backtick text with `${r.width} x ${r.height}`.
:::
