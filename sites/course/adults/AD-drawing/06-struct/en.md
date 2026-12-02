---
title: A struct keeps a value together
summary: A struct groups named fields into one value. A copy is independent, and a mutating method changes only the box it is called on.
checks:
  check_boxes: The picture has two box outlines, a small one and a moved, bigger one, like the expected one
---
**Goal.** You will keep a box (its place and size) in a `struct`, make a copy of it and change only the copy. You need the drawing of AD.1. This lesson prepares the bouncing ball of AD.2.

A `struct` groups several named values, its **{{field}}s**, into one value. Here the box has two: `x` (the place) and `{{sizeField}}` (the size). The line `a.x` reads a field.

A **method** is a function that belongs to a struct. A `mutating` method may change the fields of the box it is called on. Inside it, `this` means that very box. A `struct` is a value: `let b = a;` makes a {{copy}} that does not depend on `a` any more.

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

The copy `b` must be declared with `let`, because a `mutating` method changes it. The box `a` is only read, so `const` is enough.

## Predict

:::predict
id: p_copy
q: After this program runs, what is `a.{{sizeField}}`?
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
- Yes. `let b = a;` copies the struct, so `b` is a separate box. `b.grow(10)` changes only `b`, and `a.size` stays 20.
- No. That would be right if `b` were another name for the same box. A `struct` is a value, so `b` is an independent copy and `a` is not changed.
- No. Nothing in the program makes a size of 10: the field starts at 20, and `grow` adds 10 only to the copy.
explain: A struct is copied when it is assigned. After `let b = a;` the two boxes live separate lives, and a mutating method changes only the box it is called on.
:::

:::predict
id: p_size
q: In the same program, what is `b.{{sizeField}}` at the end? Type a number.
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
whyWrong: If you typed 20, you forgot that `grow` changed the copy: `b` started as 20 and got 10 more. If you typed 10, you took the number that is added, not the size it is added to.
explain: `b` starts as a copy of `a`, so its size is 20, and `grow(10)` adds 10 to that: 30.
:::

## Run

Type the program of the worked example into the editor and press **Run**. Which box do you see, the old one or the grown one?

## Trace the boxes

:::trace
id: tr_boxes
q: Fill in the size of each box after each line of this program.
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
hint: Line 9 makes `b` a copy with the size 20. Every `grow` after it changes only `b`, so the column of `a` never moves.
explain: `b` starts as a copy of `a` (20) and then grows by 10 and by 5, so it ends at 35. The size of `a` is 20 in every row, because the copy is independent.
:::

## Fill the gaps

:::faded
id: fd_move
q: Complete the method that moves a box and the call that uses it.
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
hint: The first gap is the word for the box the method is called on, and the second is the sign that adds the step `dx` to the old place.
explain: `this` is the box the method was called on, and `this.x + dx` is its old place moved by `dx`. Calling `b.moveBy(60)` changes only `b`.
:::

## Change it and see

In the worked example move the line `b.grow(10);` above `let b = a;` and change the name to `a.grow(10);` (make `a` a `let` first). What does the box that is drawn look like, and why?

## Your turn

The editor draws the box `a`. Below it, make a copy `b` of `a`, move `b` by 60 to the right and grow it by 10, and draw both boxes with `rect(x, 20, size, size, colour, false)`: one from `a` and one from `b`. Press **Check answers** to see your picture next to the expected one.
