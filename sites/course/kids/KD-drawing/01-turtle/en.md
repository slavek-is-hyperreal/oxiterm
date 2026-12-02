---
title: The turtle draws lines
summary: A turtle walks on the screen and leaves a trail. Give it commands in order and draw a square.
checks:
  check_square: The picture is a square with side 50, like the expected one
---
**Goal.** At the end you will draw a square. All you need to know is that a {{program}} runs its {{instruction}}s one after another, from top to bottom.

A **{{turtle}}** is a little hero on the screen. It walks ahead and leaves a line behind. You tell it what to do. Two instructions are enough to start.

* `{{forward}}(50);` the turtle walks 50 steps ahead and draws a line.
* `{{right}}();` the turtle turns right by 90 degrees, on the spot, and draws nothing.

```oxs
{{forward}}(50);
{{right}}();
{{forward}}(30);
```

## Where is the turtle?

The turtle has a {{position}}: two numbers. **x** says how far it is from the left edge, **y** how far from the top edge. It starts at x = 40, y = 40.

The turtle also has a {{direction}}: a number that says where it looks. It is the same as in Scratch: 90 is right, 180 is down, 270 is left, 0 is up. At the start the turtle looks right, so its direction is 90. Every `{{right}}();` adds 90. After 270 comes 0 again, because a full turn is one whole circle. Left is 270, not a number with a minus sign: this course has no minus signs.

## Predict

Look first, then answer. The pictures are really drawn by the program, not by hand.

:::predict
id: p_pic
q: Which picture will this program draw?
code:
  {{forward}}(40);
  {{right}}();
  {{forward}}(30);
options:
- pic: {{forward}}(40); {{forward}}(30); || one straight line to the right
- pic: {{forward}}(40); {{right}}(); {{forward}}(30); || a line to the right, then a line down
- pic: {{forward}}(40); {{turnLeft}}(); {{forward}}(30); || a line to the right, then a line up
answer: 2
tags:
- turn_moves
- -
- turn_direction
verify: picture
explain: The turtle first walks right. `{{right}}();` turns it so that it looks down, but draws nothing. The second line therefore goes down.
why:
- No. That picture has no turn. The turn `{{right}}();` draws nothing, but it changes the direction, so the second line does not go on to the right.
- Yes. The first line goes right. The turn makes the turtle look down, so the second line goes down.
- No. The program turns right, not left. A turtle that looks right and turns right looks down, not up.
:::

:::predict
id: p_pos
q: At the start the turtle is at x = 40 and y = 40. What is its y at the end of this program?
code:
  {{forward}}(30);
  {{right}}();
  {{forward}}(20);
value: 60
tag: turn_moves
explain: The first instruction moves the turtle right, so x grows to 70 and y stays 40. After the turn the turtle looks down, so the second instruction adds 20 to y.
whyWrong: If you typed 40, you forgot the second line: after the turn it goes down, so y grows by 20. If you typed 70, you added the first line to y: it changes x, not y. Follow x, y and the direction line by line.
:::

## Run

Now check it for real. Copy the program from the start of the lesson (the three lines) into the editor at the bottom of the page and press **Run**. The orange dot with a short line is the turtle; the line shows where it looks.

## Trace the program

Type how x, y and the direction change after each line. At the start: x = 40, y = 40, direction = 90.

:::trace
id: tr_turtle
tag: turn_direction
q: Trace the turtle. What values does it have after each line has run?
code:
  {{forward}}(50);
  {{right}}();
  {{forward}}(30);
  {{right}}();
vars: x, y, {{direction}}
sim: x, y, d
rows:
- 1 | 90 | =40 | =90
- 2 | =90 | =40 | 180
- 3 | =90 | 70 | =180
- 4 | =90 | =70 | 270
explain: A turn changes only the direction, and going forward changes only x or y, depending on the direction. Direction 90 is right (x grows), direction 180 is down (y grows).
hint: A turn changes the direction, but not x or y. Only `{{forward}}` changes x or y, depending on the direction: 90 is right (x grows), 180 is down (y grows).
:::

## A worked example with a plan

A square is the same thing four times: a side and a turn. The plan has two steps, and the comment after `//` says what each step does. A comment is for people only; the computer skips it.

```oxs
// {{cPlan1}}
{{forward}}(50);
{{right}}();
// {{cPlan2}}
{{forward}}(50);
{{right}}();
```

These four instructions draw two sides. A square needs two more.

## Fill the gaps

:::faded
id: fd_square
tag: missing_side
q: Finish the square. In the gaps, write the missing instruction and the missing number.
code:
  {{forward}}(50);
  {{right}}();
  {{forward}}(50);
  ___();
  {{forward}}(50);
  {{right}}();
  {{forward}}(___);
  {{right}}();
answers:
- {{right}}
- 50
explain: Every side has the same length, 50, and there is a turn after every side.
hint: Every side has the same length, 50, and after every side comes the same turn `{{right}}();`. Look at which line of the pattern is missing in the gap.
:::

## Put the lines in order

:::parsons
id: ps_rect
tag: forgot_turn
q: Put the instructions in an order that makes the turtle draw a rectangle: first the long side 60, then the short side 30, then the long one again and the short one again. A turn after every side. Use the arrows next to a line, or Alt and the arrow keys.
lines:
  {{forward}}(60);
  {{right}}();
  {{forward}}(30);
  {{right}}();
  {{forward}}(60);
  {{right}}();
  {{forward}}(30);
  {{right}}();
explain: The pattern is side, turn, side, turn. The two lines `{{forward}}(60);` are the same, so they can swap places.
hint: The pattern is side, turn, side, turn. Two sides never follow each other without a turn between them, and the first line is a side.
:::

## Change it and see

Type the program of the worked example into the editor and change every 50 to 80. Run it. What happened to the picture? Then change one `{{right}}();` to `{{turnLeft}}();` and run it again.

## Your turn

Draw a square with side 50. The turtle starts where it always does and walks right. Turn right (`{{right}}();`) after every side. When you press **Check answers**, you will see your picture next to the expected one.
