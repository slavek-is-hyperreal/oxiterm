---
title: Your own command: a function
summary: Teach the turtle a new command, a square of any side, and use it three times.
checks:
  check_squares: The picture is three squares side by side, like the expected one
  check_function: The program defines a function square
---
**Goal.** You will write your own command `{{square}}(...)` and draw three squares with it. You need the loop and the variable of the last lessons.

A **{{function}}** is a command that you invent and give a name. You write it once and use it as many times as you need.

```oxs
function {{square}}({{side}}: i32): void {
  for (const i of range(0, 4)) {
    {{forward}}({{side}});
    {{right}}();
  }
}
{{square}}(30);
```

* `function {{square}}` says: here is a new command named `{{square}}`.
* In the brackets is the **{{parameter}}**: `{{side}}`. It is the name of the number the function gets when you use it. A parameter works like a variable, but only this function knows it.
* `: i32` is the {{type}} of the number: `i32` means a whole number. `: void` after the bracket means that the function gives nothing back, it only draws.
* `{{square}}(30);` is a **{{call}}**: the function starts and `{{side}}` is 30 inside it.

There is one more command, `{{jump}}(50);`: the turtle goes 50 steps in the direction it looks, but draws nothing. It makes a gap between two squares.

Writing a function draws nothing yet. The call draws. A function sees only its own parameters: a variable from outside, for example a `let` before the function, cannot be used in it.

## Predict

:::predict
id: p_fn
q: Which picture will this program draw?
code:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
  {{jump}}(50);
  {{square}}(20);
options:
- pic: || an empty picture: nothing is drawn
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{jump}}(50); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); || two squares with side 30
- pic: {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{forward}}(30); {{right}}(); {{jump}}(50); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); {{forward}}(20); {{right}}(); || a square with side 30, a gap, a small square with side 20
answer: 3
tags:
- function_not_called
- param_ignored
- -
verify: picture
explain: Every call has its own number: the first square has side 30 and the second 20. After each square the turtle is back at the corner where it started, so the jump of 50 starts from the same place.
why:
- No. The function is written and called, so it draws. The calls `{{square}}(30);` and `{{square}}(20);` run its commands.
- No. Then both squares would have the same side. The parameter `{{side}}` gets a new value in every call, so the second call draws a square with side 20.
- Yes. The first call draws a square with side 30, `{{jump}}(50)` makes a gap without drawing, and the second call draws a smaller square with side 20.
:::

:::predict
id: p_calls
q: The function `{{square}}` is written, and the program has only one call. How many squares does it draw?
value: 1
tag: function_not_called
explain: A function draws only when somebody calls it. One call is one square.
whyWrong: A function draws only when it is called: writing it draws nothing, and every call is one square. Count the calls `{{square}}(...)` outside the definition.
:::

## Run

Copy the example from the start of the lesson into the editor and press **Run**. Does the picture match what you predicted?

## Trace the calls

The table shows the state after each call or jump. After leaving the function the parameter `{{side}}` no longer exists, so its column is empty.

:::trace
id: tr_calls
tag: square_returns
q: Type the state of the turtle after each calling line.
code:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
  {{jump}}(50);
  {{square}}(20);
vars: {{side}}, x, y, {{direction}}
sim: {{side}}, x, y, d
rows:
- 7 | - | 40 | 40 | 90
- 8 | - | 90 | =40 | =90
- 9 | - | 90 | 40 | 90
explain: A square ends at the same place and in the same direction where it started: four turns of 90 are a full turn. So after each call x and y have not changed.
hint: Four turns of 90 are a full turn, so a square ends at the corner it started from, looking the same way. Only the jump changes x, so look at the lines with `{{jump}}`.
:::

## A worked example with a plan

A function has two steps in its plan: the name with a parameter, and what the function draws.

```oxs
// {{cFn1}}
function {{square}}({{side}}: i32): void {
  // {{cFn2}}
  for (const i of range(0, 4)) {
    {{forward}}({{side}});
    {{right}}();
  }
}
{{square}}(40);
```

## Fill the gaps

:::faded
id: fd_fn
tag: param_ignored
q: Finish the function and call it for side 40.
code:
  function ___({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}(___);
      {{right}}();
    }
  }
  {{square}}(___);
answers:
- {{square}}
- {{side}}
- 40
explain: The name of the function is the same in the definition and in the call. Inside we use the parameter, and in the call we give a number.
hint: The name of the function is the same in the definition and in the call. Inside the function the length is the parameter `{{side}}`; the number 40 goes only in the call.
:::

## Put the lines in order

:::parsons
id: ps_fn
tag: function_not_called
q: Put the program in order: first the definition of the function, then the call.
lines:
  function {{square}}({{side}}: i32): void {
    for (const i of range(0, 4)) {
      {{forward}}({{side}});
      {{right}}();
    }
  }
  {{square}}(30);
explain: A function must be written before you call it. The call comes last.
hint: The whole function comes first, up to its closing bracket, and only then the call, because a function must be written before it is called.
:::

## Change it and see

Add `{{jump}}(40);` and `{{square}}(10);` under the call. What happened to the picture? Then change `range(0, 4)` to `range(0, 3)` inside the function. Does changing the function change all its calls?

## Your turn

Write the function `{{square}}` as in the example, then call it three times with side 20: square, jump 30, square, jump 30, square. A second check looks for the function `{{square}}` in your program.
