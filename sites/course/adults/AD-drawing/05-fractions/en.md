---
title: Fractions on the canvas: f64 and as
summary: Whole numbers and numbers with a fraction are different types. Learn why 3 / 4 is 0 and draw progress bars with as f64.
checks:
  check_bars: The picture has two progress bars, filled by 3 of 4 and by 1 of 8, like the expected one
---
**Goal.** You will draw two progress bars and learn why `3 / 4` is `0` and how `as f64` fixes it. You need the drawing of AD.1. This is a short lesson that the drawing lessons after it lean on.

There are two families of numbers. A whole number (`i32`) has no part after the point. A {{fraction}} (`f64`) has one, and is written with a point: `0.75`, `100.0`. A calculation never mixes the two. The word `as` makes a {{conversion}}: `(3 as f64)` is the same number as an `f64`.

```oxs
const {{doneVar}}: i32 = 3;
const {{wholeVar}}: i32 = 4;
const a = {{doneVar}} / {{wholeVar}};
const b = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
```

* `{{doneVar}} / {{wholeVar}}` divides two whole numbers, so the result is a whole number: the part after the point is dropped. 3 divided by 4 is **0**. This is the {{integerDivision}} you know from the remainder lesson.
* `({{doneVar}} as f64) / ({{wholeVar}} as f64)` converts each number first and then divides: 0.75.
* Convert each number, in brackets. `as` binds more loosely than `+ - * /`, so `a + b as f64` means `(a + b) as f64`.

## Predict

:::predict
id: p_div
q: Both numbers are whole. What does `3 / 4` give?
options:
- 0.75
- 0
- 1
answer: 2
tags:
- integer_division
- -
- integer_division
why:
- No. Both numbers are whole, so `/` gives a whole number and drops the part after the point. 0.75 would need numbers with a fraction.
- Yes. 3 divided by 4 has no whole part, so the result is 0. The 3 that is left over is not part of the result.
- No. `/` between whole numbers does not round, it drops the part after the point. So the result is 0, not 1.
explain: `/` on two whole numbers gives only the whole part of the quotient: 4 goes into 3 zero times. To get 0.75, convert the numbers to `f64` first.
:::

:::predict
id: p_value
q: What does `(7 as f64) / 2.0` give? Type the number.
value: 3.5
tag: integer_division
whyWrong: If you typed 3, you did a whole-number division. But `7 as f64` is already a number with a fraction, so the division keeps the .5. If you typed 4, the result is not rounded either: it is exactly 3.5.
explain: Both sides are `f64`, so this is an ordinary division with a fraction: 7 divided by 2 is 3.5.
:::

## Run

Type the program of the worked example below into the editor and press **Run**. Does the picture match the share you expect from 3 of 4?

## Trace the numbers

:::trace
id: tr_div
q: Fill in the values of `a` and `b` after each line of this program.
code:
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  const a = {{doneVar}} / {{wholeVar}};
  const b = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
vars: {{doneVar}}, {{wholeVar}}, a, b
rows:
- 1 | 3 | - | - | -
- 2 | =3 | 4 | - | -
- 3 | =3 | =4 | 0 | -
- 4 | =3 | =4 | =0 | 0.75
hint: Line 3 divides two whole numbers, so the part after the point is dropped. Line 4 converts each number to `f64` first, so the fraction stays.
explain: Line 3 gives 0 because it divides whole numbers. Line 4 converts both numbers first, so it gives 0.75. The same two numbers, two results: the types decide.
:::

## A worked example with a plan

A progress bar is a frame and a filled part that is a share of the frame. The plan has two steps, and the comments name them.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  {{canvasVar}}.rect(10, 10, 100, 12, {{canvasVar}}.rgb(120, 120, 120), false);
  // {{cFrac1}}
  const {{shareVar}}: f64 = ({{doneVar}} as f64) / ({{wholeVar}} as f64);
  // {{cFrac2}}
  {{canvasVar}}.rect(10, 10, {{shareVar}} * 100.0, 12, {{canvasVar}}.rgb(40, 90, 200), true);
}
```

## Fill the gaps

:::faded
id: fd_share
q: Complete the line that works out the share of 3 out of 4.
code:
  const {{doneVar}}: i32 = 3;
  const {{wholeVar}}: i32 = 4;
  const {{shareVar}}: f64 = ({{doneVar}} ___ f64) / ({{wholeVar}} as ___);
answers:
- as
- f64
hint: Each number is converted on its own, in brackets, with the same word. The first gap is that word, and the second is the type of numbers with a fraction.
explain: `as f64` converts a whole number to an `f64`. Both operands are converted before the `/`, so the division keeps the fraction.
:::

## Change it and see

In the worked example change 3 to 1 and 4 to 3. How wide is the fill now, and why is it not a whole number of pixels? Then remove the two `as f64` and look at what the line becomes (the checker warns about it).

## Your turn

The editor has two empty frames: one bar for 3 of 4 and one for 1 of 8. Fill each by its share of the frame, which is 100 wide. Convert the numbers before you divide. When you press **Check answers** you see your picture next to the expected one.
