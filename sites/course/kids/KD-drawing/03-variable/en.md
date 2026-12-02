---
title: A variable remembers the size
summary: A variable remembers a number, and one line can change it. Draw a spiral whose sides grow.
checks:
  check_spiral: The picture is a spiral of six sides, like the expected one
  check_variable: The program uses a variable (let)
---
**Goal.** You will draw a spiral in which every side is longer than the one before. You need the loop of the last lesson.

A **{{variable}}** is a name that remembers a {{value}}. You create it with the word `let`:

```oxs
let {{side}} = 30;
{{forward}}({{side}});
```

{{ps:=}}. So this line says: `{{side}}` becomes 30. After that, wherever the name `{{side}}` stands, the computer puts in 30. This time the turtle walks 30 steps.

A variable can change its value. This line makes an {{updateAcc}}:

```oxs
let {{side}} = 30;
{{side}} = {{side}} + 20;
```

Read it like this: `{{side}}` becomes the old value of `{{side}}` plus 20. The computer first works out the right side, then stores the result under the name. The old value is gone. This line is not an equation, because `{{side}}` cannot be equal to `{{side}}` plus 20.

## Predict

:::predict
id: p_grow
q: Which picture will this program draw?
code:
  let {{side}} = 30;
  {{forward}}({{side}});
  {{right}}();
  {{side}} = {{side}} + 20;
  {{forward}}({{side}});
options:
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); || two lines of 30: right and down
- pic: {{forward}}(30); {{right}}(); {{forward}}(50); || a line of 30 to the right and a longer line of 50 down
- pic: {{forward}}(30); {{right}}(); {{forward}}(20); || a line of 30 to the right and a shorter line of 20 down
answer: 2
tags:
- side_not_growing
- -
- assign_not_add
verify: picture
explain: The line with the plus changes the variable from 30 to 50 before the turtle goes forward again. So the second line is 50 long.
:::

:::predict
id: p_val
q: What value does `{{side}}` have after these lines have run?
code:
  let {{side}} = 10;
  {{side}} = {{side}} + 10;
  {{side}} = {{side}} + 10;
value: 30
tag: side_not_growing
explain: First 10, then 20, then 30. Each line changes the value the line before left.
:::

## Trace the variable

The variable table has a column `{{side}}` next to the turtle. At the start: x = 40, y = 40, direction = 90, and the variable does not exist yet.

:::trace
id: tr_side
tag: side_not_growing
q: Type the values after each line.
code:
  let {{side}} = 20;
  {{forward}}({{side}});
  {{right}}();
  {{side}} = {{side}} + 20;
  {{forward}}({{side}});
vars: {{side}}, x, y, {{direction}}
sim: {{side}}, x, y, d
rows:
- 1 | 20 | =40 | =40 | =90
- 2 | =20 | 60 | =40 | =90
- 3 | =20 | =60 | =40 | 180
- 4 | 40 | =60 | =40 | =180
- 5 | =40 | =60 | 80 | =180
explain: After line 4 the variable holds 40 and the old value 20 is gone. So the last walk is 40 steps down.
:::

## A worked example with a plan

A spiral has three steps in its plan. This one has 8 sides, starts at 5 and grows by 5.

```oxs
// {{cSp1}}
let {{side}} = 5;
for (const i of range(0, 8)) {
  // {{cSp2}}
  {{forward}}({{side}});
  {{right}}();
  // {{cSp3}}
  {{side}} = {{side}} + 5;
}
```

## Fill the gaps

:::faded
id: fd_spiral
tag: side_not_growing
q: A spiral of six sides that starts at 10 and grows by 10.
code:
  let {{side}} = ___;
  for (const i of range(0, ___)) {
    {{forward}}({{side}});
    {{right}}();
    {{side}} = {{side}} + ___;
  }
answers:
- 10
- 6
- 10
explain: Start 10, six rounds, growth 10.
:::

## Put the lines in order

:::parsons
id: ps_spiral
tag: side_not_growing
q: Put the spiral program in order. A variable must exist before anyone uses it.
lines:
  let {{side}} = 10;
  for (const i of range(0, 6)) {
    {{forward}}({{side}});
    {{right}}();
    {{side}} = {{side}} + 10;
  }
explain: First `let`, then the loop, and inside it the side, the turn and the growth.
:::

## Change it and see

In the worked example change `+ 5` to `+ 10`, then move the line with the plus above `{{forward}}`. Run it each time. What does the order of these lines change?

## Your turn

Draw a spiral of six sides: the first side is 10, each next one is 10 longer. Turn right (`{{right}}();`) after every side. Use a variable. A second check looks for `let` in your program.
