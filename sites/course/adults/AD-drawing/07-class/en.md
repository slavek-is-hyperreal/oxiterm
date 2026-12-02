---
title: A class is shared: one object, two names
summary: A class is a reference. A second name does not copy the object, so a change made through one name is seen through the other. Only new makes another object.
checks:
  check_shared: The picture has one box outline, moved and grown, like the expected one
---
**Goal.** You will give one box a second name and change it through that name. You need the struct lesson (AD.1c). This lesson prepares the game of AD.3, where one object is shared by the whole program.

A `class` looks like a `struct`, with one difference that matters: it is a **{{reference}}**. `new {{boxType}}()` makes one box, and `a` is a name that leads to it. The line `const b = a;` does not copy the box. It gives the same box a second name. A change made through `b` is a change of the one box, so `a` sees it too. Only another `new` makes another box.

```oxs
import { Canvas } from "host:canvas";

class {{boxType}} {
  x: i32 = 10;
  {{sizeField}}: i32 = 20;

  {{growFn}}(n: i32): void {
    this.{{sizeField}} = this.{{sizeField}} + n;
  }
}

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  // {{cClass1}}
  const a: {{boxType}} = new {{boxType}}();
  // {{cClass2}}
  const b: {{boxType}} = a;
  // {{cClass3}}
  b.{{growFn}}(10);
  {{canvasVar}}.rect(a.x, 20, a.{{sizeField}}, a.{{sizeField}}, {{canvasVar}}.rgb(40, 90, 200), false);
}
```

Fields can have a start value (`x: i32 = 10;`), which is what `new` gives. A method of a class needs no `mutating`: the object is shared, so it may always be changed.

## Predict

:::predict
id: p_alias
q: After this program runs, what is `a.{{sizeField}}`?
code:
  class {{boxType}} {
    {{sizeField}}: i32 = 20;
    {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    b.{{growFn}}(10);
  }
options:
- 20
- 30
- 10
answer: 2
tags:
- class_is_copied
- -
- -
why:
- No. That is the result for a `struct`, which is copied. A `class` is a reference: `const b = a;` gives the same box a second name, so `grow` changes the box that `a` sees too.
- Yes. `new` makes one box, and `a` and `b` are two names for it. `b.grow(10)` changes that one box, so `a.size` is 30.
- No. Nothing makes a size of 10: the field starts at 20 and `grow` adds 10 to it.
explain: A class object is shared, not copied. Assigning it to another name only adds a name, so a change through any name is seen through all the others.
:::

:::predict
id: p_count
q: How many boxes does this program make? Type a number.
code:
  class {{boxType}} {
    x: i32 = 10;
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    const c = new {{boxType}}();
  }
value: 2
tag: class_is_copied
whyWrong: If you typed 3, you counted the names: a, b and c. Only `new` makes a box, and `const b = a;` only adds a name. There are two `new`, so there are two boxes.
explain: Boxes are made only by `new`. Here `a` and `b` lead to the first box, and `c` leads to the second one: two boxes, three names.
:::

## Run

Type the program of the worked example into the editor and press **Run**. The box is drawn through `a`. Is it the grown one?

## Trace the names

:::trace
id: tr_names
q: Fill in the size seen through each name after each line of this program.
code:
  class {{boxType}} {
    {{sizeField}}: i32 = 20;
    {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    b.{{growFn}}(10);
    a.{{growFn}}(5);
  }
vars: a.{{sizeField}}, b.{{sizeField}}
rows:
- 8 | =20 | -
- 9 | =20 | 20
- 10 | 30 | 30
- 11 | 35 | 35
hint: There is one box with two names. Every `grow`, through `a` or through `b`, changes that one box, so both names always show the same size.
explain: The two columns are always equal, because `a` and `b` are the same box. `grow(10)` makes it 30 and `grow(5)` makes it 35, whichever name is used.
:::

## Fill the gaps

:::faded
id: fd_alias
q: Complete the program: make the box once, then give the same box a second name.
code:
  class {{boxType}} {
    x: i32 = 10;
  }
  export function main(): void {
    const a = ___ {{boxType}}();
    const b = ___;
  }
answers:
- new
- a
hint: The first gap is the word that makes a new object, used once. The second gap is the name of the box that already exists, because no new box is wanted.
explain: `new` makes the box, and `const b = a;` names the same box again. Writing `new` a second time would make a second, separate box.
:::

## Change it and see

In the worked example replace `const b: {{boxType}} = a;` with `const b: {{boxType}} = new {{boxType}}();`. Which box is drawn now, and why does the picture change back?

## Your turn

The editor makes the box `a` and draws it. Between them, give the same box the name `b`, move it by 60 to the right and grow it by 10, both through `b`. Do not use `new` again. Press **Check answers** to see your picture next to the expected one.
