---
title: Drawing on a canvas: coordinates and loops
summary: A program receives a canvas, draws rectangles at computed places and lays out a checkerboard with two loops.
checks:
  check_board: The picture is an 8 by 8 checkerboard, like the expected one
---
**Goal.** You will draw a checkerboard. You need `for` loops with `range` (A1.2) and `if` with the remainder `%` (A1.4). The lines `import`, `export function main(...): void` and the brackets round them are the stage this program plays on: copy them as they are for now, a lesson about functions will explain them later.

A program cannot reach the screen until it is given it. It gets it through `main`, like every {{capability}}: `main(canvas: Canvas)`, and the type `Canvas` comes from `import { Canvas } from "host:canvas";`. The {{canvas}} has a fixed number of pixels and the same program draws the same pixels on every computer, so a picture can be checked by a machine.

**{{coordinates}}** are two numbers: `x` from the left edge and `y` from the **top** edge, going down. The point (0, 0) is the top left corner. The default canvas is 160 by 100 {{pixel}}s.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  {{canvasVar}}.rect(10, 20, 50, 30, {{canvasVar}}.rgb(200, 60, 40), true);
  {{canvasVar}}.circle(100.0, 50.0, 20.0, {{canvasVar}}.rgb(40, 90, 200), false);
}
```

* `rgb(r, g, b)` makes a colour from three numbers 0..255. `clear(colour)` paints the whole canvas.
* `rect(x, y, w, h, colour, true)` draws a filled rectangle, `false` only an outline. `circle(x, y, r, colour, fill)` draws a circle. Coordinates are `f64`, but an `i32` goes in without `as` (the number lesson: lossless widening).

## Predict

:::predict
id: p_origin
q: In the example program the rectangle is `rect(10, 20, 50, 30, ...)`. Where is its top left corner?
options:
- 10 from the left edge and 20 from the top edge
- 20 from the left edge and 10 from the top edge
- 10 from the left edge and 20 from the bottom edge
answer: 1
tags:
- -
- origin_corner
- origin_corner
explain: The first number is x (from the left), the second is y, counted down from the top edge. In computer graphics y grows downwards.
why:
- Yes. The first number is `x`, counted from the left edge, and the second is `y`, counted down from the top edge.
- No. That swaps the numbers. The first argument is always `x` and the second `y`: in `rect(10, 20, ...)` the 10 is `x`.
- No. That is how `y` is counted on a graph in maths. On the canvas `y` grows downwards, and the point (0, 0) is the top left corner.
:::

:::predict
id: p_mod
q: What is `7 % 2`? ({{ps:%}}.)
value: 1
tag: board_colors
explain: 2 goes into 7 three times and 1 is left. An even number leaves remainder 0, an odd one leaves 1.
whyWrong: 7 divides by 2 as 3 times 2, and 1 is left over: `%` gives exactly that remainder, not the result of the division (3). An even number leaves a remainder of 0 and an odd one a remainder of 1.
:::

## Trace the coordinates

Cells go every 12 pixels from `x0 = 32`. Work out the next positions the way the program does.

:::trace
id: tr_xs
tag: cell_offset
q: Type the values after each line.
code:
  const x0 = 32;
  const {{widthVar}} = 12;
  const x1 = x0 + 1 * {{widthVar}};
  const x2 = x0 + 2 * {{widthVar}};
vars: x0, {{widthVar}}, x1, x2
rows:
- 1 | 32 | - | - | -
- 2 | =32 | 12 | - | -
- 3 | =32 | =12 | 44 | -
- 4 | =32 | =12 | =44 | 56
explain: Each next column of cells starts one cell width further: 32, 44, 56.
hint: Every next column starts one full cell width further than the one before: column number 2 starts at `x0 + 2 * {{widthVar}}`, not at `x0 + {{widthVar}}`.
:::

## A worked example with a plan

The plan of the checkerboard: (1) two loops over rows and columns, (2) a condition for a dark cell, (3) a rectangle at the computed place. This example draws a triangle of cells: a cell is dark when its column is not greater than its row.

```oxs
import { Canvas } from "host:canvas";

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  const {{dark}} = {{canvasVar}}.rgb(40, 40, 60);
  // {{cBoard1}}
  for (const {{row}} of range(0, 5)) {
    for (const {{column}} of range(0, 5)) {
      // {{cBoard2}}
      if ({{column}} <= {{row}}) {
        // {{cBoard3}}
        {{canvasVar}}.rect(10 + {{column}} * 12, 10 + {{row}} * 12, 12, 12, {{dark}}, true);
      }
    }
  }
}
```

## Fill the gaps

:::faded
id: fd_board
tag: board_colors
q: The condition of the checkerboard: a cell is dark when the sum of row and column is even.
code:
  const {{row}} = 3;
  const {{column}} = 4;
  if (({{row}} + {{column}}) ___ 2 === ___) {
  }
answers:
- %
- 0
explain: The remainder of a division by 2 is 0 when the number is even.
hint: The checkerboard depends on the sum of the row and the column, not on the column alone. When the sum is even, the remainder after dividing by 2 is 0.
:::

## Put the lines in order

:::parsons
id: ps_board
tag: board_incomplete
q: Put the loops in order so that rows are outside, columns inside, and the rectangle is in the condition.
lines:
  for (const {{row}} of range(0, 8)) {
    for (const {{column}} of range(0, 8)) {
      if (({{row}} + {{column}}) % 2 === 0) {
        {{canvasVar}}.rect(32 + {{column}} * 12, 2 + {{row}} * 12, 12, 12, {{dark}}, true);
      }
    }
  }
explain: The outer loop picks the row, the inner one the column, and the drawing is in the deepest block.
hint: The outer loop goes over the rows, the inner one over the columns, and `rect` is in the innermost block, inside the `if`.
:::

## Change it and see

Type the worked example and change `<=` to `>=`, then the cell size 12 to 8. Run it. How does the pattern change, and which numbers did you have to change in all four places?

## Your turn

Complete the starter code: two loops of 8 rounds and a 12 by 12 rectangle in the dark cells of a checkerboard whose top left corner is at (32, 2). Cell (0, 0) is dark, then every other cell.
