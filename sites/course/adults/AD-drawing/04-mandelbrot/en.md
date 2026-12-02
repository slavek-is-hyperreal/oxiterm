---
title: Extra: the Mandelbrot set
summary: A loop over image cells, a function with an iteration and f64 numbers draw the famous pattern.
checks:
  check_set: The picture is the Mandelbrot set, like the expected one
---
**Goal.** An extra lesson, you may skip it. You will draw the Mandelbrot set. You need the drawing of AD.1. Numbers with a fraction (`f64`) and the conversion `as f64` have no lesson of their own yet; the text below says where they are used.

The idea is simple. For every cell of the picture we take a pair of numbers (`cx`, `cy`) and compute a new pair from the previous one again and again: `zx` and `zy` start at 0, and in each round they become the square of their old value plus (`cx`, `cy`). If the pair runs far away (the square of its distance from zero exceeds 4.0), the cell gets a colour that depends on the round number. If it does not run away in 24 rounds, the cell is black. This is **{{iteration}}**: repeating the same rule on the result of the previous round.

The canvas allows 4096 draw calls per frame, so we do not draw each of 16000 pixels but 1000 cells of 4 by 4. The loops over rows and columns are already in the starter code. A cell number becomes a real number by a **{{conversion}}** `as f64`: `column` is `i32` and `0.075` is `f64`, and two types may not be mixed in one operation.

You write the function `{{escapeFn}}` that returns the round in which the pair ran away, or 24.

```oxs
function {{stepOnce}}(z: f64, c: f64): f64 {
  return z * z + c;
}
```

## Predict

:::predict
id: p_next
q: The rule is `z = z * z + c`. For c = 1 and z = 2, what is the next z?
value: 5
tag: iterate_square
explain: 2 times 2 is 4, plus 1 gives 5. The next round uses 5, not 2.
whyWrong: The rule takes the old value: 2 times 2 is 4, plus 1 is 5. If you typed 3 you added c to z without squaring; if you typed 4 you forgot to add c.
:::

:::predict
id: p_black
q: For c = 1 the successive z are 0, 1, 2, 5, 26... Will this cell be black?
options:
- No: the values grow quickly and run away
- Yes: every value is positive
- Cannot tell without drawing the picture
answer: 1
tags:
- -
- escape_loop
- escape_loop
explain: After a few rounds the value passes the limit, so the cell gets a colour that depends on the round number, not black. Only points that do not run away in all 24 rounds are black.
why:
- Right: the cell will not be black. The values 0, 1, 2, 5, 26 grow faster and faster and soon pass the escape limit, so the cell gets a colour.
- No. A positive value does not make a cell black. Only points that do not escape in all 24 rounds are black.
- No. It can be settled on paper: work out a few rounds and check whether the squared distance passes 4.0.
:::

## Trace the iteration

:::trace
id: tr_iter
tag: iterate_square
q: Type the value of z after each line for c = 1.
code:
  let z = 0;
  z = z * z + 1;
  z = z * z + 1;
  z = z * z + 1;
vars: z
rows:
- 1 | 0
- 2 | 1
- 3 | 2
- 4 | 5
explain: Every line takes the old value of z and stores a new one: 0, 1, 2, 5. The values grow faster and faster, because squaring enlarges big numbers the most.
hint: Each line takes the old value of z, squares it and adds 1: 0 becomes 1, 1 becomes 2, 2 becomes 5. The square is worked out before the 1 is added.
:::

## A worked example with a plan

The plan of the function `{{escapeFn}}`: (1) start at z = (0, 0); (2) in each round check for escape and perhaps return the round number; (3) compute the new pair from the old one; (4) after 24 rounds return 24.

## Fill the gaps

:::faded
id: fd_step
tag: escape_loop
q: One step of the first coordinate: zx * zx minus zy * zy plus cx.
code:
  function {{stepX}}(zx: f64, zy: f64, cx: f64): f64 {
    return zx * zx - ___ * ___ + cx;
  }
answers:
- zy
- zy
explain: The new zx is zx squared minus zy squared plus cx: two squares, so zy appears twice.
hint: The new `zx` has the square of `zy` taken away, not the square of `zx` again. The same name goes into both gaps.
:::

## Put the lines in order

:::parsons
id: ps_iter
tag: escape_loop
q: Put the loop body in order. The new zy needs the old zx, so `nx` is stored first.
lines:
  if (zx * zx + zy * zy > 4.0) {
    return n;
  }
  const nx = zx * zx - zy * zy + cx;
  zy = 2.0 * zx * zy + cy;
  zx = nx;
explain: First we check for escape. Then we compute nx from the old values, then zy (which still uses the old zx), and only at the end we store zx.
hint: The new `zy` needs the old `zx`, so `nx` is worked out first, then `zy`, and `zx` is stored last.
:::

## Change it and see

Change 24 to 8 in both places of the function (the return after the loop and the range) and in `main` (the comparison with 24). Run it. What happens to the edge of the black region, and why?

## Your turn

Write the body of the function `{{escapeFn}}` following the plan. The picture is 40 by 25 cells and the check compares every pixel with the expected one.
