---
title: Repeat commands with a loop
summary: Instead of writing the same thing eight times, write it once and say how many times it repeats.
checks:
  check_stairs: The picture is a staircase of six steps, like the expected one
  check_loop: The program uses a for loop
---
**Goal.** You will draw a staircase with a loop. All you need is what the turtle lesson taught: `{{forward}}`, `{{right}}`, `{{turnLeft}}` and directions.

In the last lesson a square was eight instructions: the same thing four times. That is what a **{{loop}}** is for: it repeats instructions, and you write them only once.

```oxs
for (const i of range(0, 4)) {
  {{forward}}(50);
  {{right}}();
}
```

* `for` means: repeat. The loop makes as many rounds as there are numbers in `range(0, 4)`: 0, 1, 2 and 3. That is four. The last number, 4, is not counted.
* The instructions in the brackets `{ }` are the {{loopBody}}. The loop runs them in every round.
* `i` counts the rounds: it is 0 in the first round, 1 in the second, and so on. We do not use it yet.

Copy the loop into the editor and run it. It is the square of the last lesson, written in three lines.

## Predict

:::predict
id: p_rounds
q: Which picture will this loop draw?
code:
  for (const i of range(0, 3)) {
    {{forward}}(30);
    {{right}}();
  }
options:
- pic: {{forward}}(30); {{right}}(); || one short line to the right
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || three sides: a square without its last side
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || four sides: the whole square
answer: 2
tags:
- body_once
- -
- range_end_excluded
verify: picture
explain: `range(0, 3)` is the numbers 0, 1 and 2: three rounds. A side and a turn three times make three sides.
:::

:::predict
id: p_count
q: How many rounds does the loop `for (const i of range(2, 5))` make?
value: 3
tag: range_end_excluded
explain: The numbers are 2, 3 and 4. The number 5 is not counted. The number of rounds is 5 minus 2.
:::

## Trace the loop

The table has one row per round: the values after the last line of the loop body. At the start: x = 40, y = 40, direction = 90.

:::trace
id: tr_loop
tag: range_end_excluded
q: Trace the turtle in the loop. What values does it have after each round?
code:
  for (const i of range(0, 3)) {
    {{forward}}(40);
    {{right}}();
  }
vars: i, x, y, {{direction}}
sim: i, x, y, d
rows:
- 3 | =0 | 80 | =40 | =180
- 3 | =1 | =80 | 80 | =270
- 3 | =2 | 40 | =80 | 0
explain: Round 0 goes right, round 1 goes down, round 2 goes left. After the third turn the direction is 0: up.
:::

## A worked example with a plan

A loop has two steps in its plan: how many times, and what to repeat.

```oxs
// {{cLoop1}}
for (const i of range(0, 4)) {
  // {{cLoop2}}
  {{forward}}(50);
  {{right}}();
}
```

## Fill the gaps

:::faded
id: fd_loop
tag: range_end_excluded
q: Draw a square with side 30. Complete the loop.
code:
  for (const i of range(0, ___)) {
    {{forward}}(___);
    ___();
  }
answers:
- 4
- 30
- {{right}}
explain: A square has 4 sides, so 4 rounds. Every round: a side and a turn.
:::

## Put the lines in order

:::parsons
id: ps_loop
tag: body_once
q: Put the lines in order to make a loop that draws a square with side 50. The closing bracket ends the loop body.
lines:
  for (const i of range(0, 4)) {
    {{forward}}(50);
    {{right}}();
  }
explain: First `for`, then the loop body, and the closing bracket at the end.
:::

## Change it and see

In the square, change `range(0, 4)` to `range(0, 3)`, then to `range(0, 8)`. Run it each time. What happens to the picture with eight rounds, and why?

## Your turn

Draw a staircase of six steps. One step is: 10 to the right, turn right, 10 down, turn left. Use a loop. The picture alone cannot tell whether you used a loop, so a second check looks for `for` in your program.
