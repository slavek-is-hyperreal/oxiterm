---
title: One thing, several shapes
summary: A union type says "it is one of these", and switch handles every case.
checks:
  check_area: the area of a rectangle and of a square
  check_name: name() gives the word for each shape
  check_round: isRound() knows a circle is round
---
Sometimes a value can be one of several different things, and each kind carries different information. A circle has a radius. A rectangle has a width and a height. A **union type** lists the possibilities, separated by `|`. Each possibility has a `kind` field with a fixed word that tells them apart:

```oxs
type Shape =
  | { kind: "circle"; r: f64 }
  | { kind: "rect"; w: f64; h: f64 };

function corners(s: Shape): i32 {
  switch (s.kind) {
    case "circle":
      return 0;
    case "rect":
      return 4;
  }
}
```

The `switch` looks at `s.kind` and runs the matching case. Inside a case, you may use the fields that kind has: in the `"circle"` case, `s.r` exists. Outside it, it does not, and the editor stops you. This is the great gift of unions: the program cannot ask a rectangle for its radius.

Two rules keep you safe. The `switch` must name **every** kind (add a new kind to the type, and every `switch` that forgets it becomes an error: the compiler gives you the list of places to fix). And cases do not fall through: there is no `break`.

You make a value by writing the `kind` and the fields where the type is known: `const s: Shape = { kind: "circle", r: 2.0 };`.

## Your turn

The starter has three kinds of shape, and `area` already knows the circle.

1. Finish `area` for the rectangle and the square.
2. `name(s)`: write a whole `switch` that gives `"circle"`, `"rectangle"` or `"square"`.
3. `isRound(s)`: `true` for the circle only.

:::details Hint
The rectangle's area is `s.w * s.h`, the square's is `s.side * s.side`. Copy the shape of the `switch` in `area`; every case ends with a `return`.
:::
