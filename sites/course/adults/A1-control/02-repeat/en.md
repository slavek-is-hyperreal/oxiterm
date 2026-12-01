---
title: Repeating with for and range
summary: A loop runs its lines once for each value of range(a, b). The end value is not included.
checks:
  check_3: For 3 days the program shows days 1, 2 and 3
  check_1: For 1 day it shows only day 1
  check_5: For 5 days it shows days 1 to 5
---
**Goal.** You will make a program do something several times without copying the line. The tool is the **{{loop}}**, and the part that most often goes wrong is where it starts and where it stops.

```oxs
for (const {{i}} of range(1, 4)) {
  {{show}}(`${{{i}}}`);
}
```

`for` repeats the lines in the curly brackets. In every round `{{i}}` is the next value of `range(1, 4)`: the **{{loopVar}}**. It is a new value each round (1, then 2, then 3); the line inside can use it, like any variable, and `const` only means that your own lines do not change it.

The important rule is that `range(a, b)` starts at `a` and stops **before** `b`: **{{halfOpen}}**. So `range(1, 4)` gives 1, 2 and 3. To get the numbers from 1 up to a last value, the end is one more than the last value: `range(1, last + 1)`.

## Predict

:::predict
id: p_range
q: What will this program write?
code:
  for (const {{i}} of range(1, 4)) {
    {{show}}(`${{{i}}}`);
  }
options:
- 1 / 2 / 3
- 1 / 2 / 3 / 4
- 0 / 1 / 2 / 3
answer: 1
tags:
- -
- range_end_excluded
- range_starts_wrong
why:
- Right. `range(1, 4)` starts at 1 and stops before 4, so the loop runs three times, for 1, 2 and 3.
- This includes the end value, 4. The end of a `range` is the first number that is NOT used. That is how a range can be given as "from 1, up to but not including 4".
- This starts at 0, as many other tools do. In `range(a, b)` the first value is `a`, so `range(1, 4)` begins with 1.
verify: output
explain: `range(1, 4)` is the numbers from 1 up to, but not including, 4: three rounds, with the loop variable equal to 1, 2 and 3.
:::

:::predict
id: p_count
q: `for (const {{i}} of range(2, 7))`: how many times does the loop run? Type a number.
value: 5
tag: range_end_excluded
whyWrong: If you typed 6 you counted 7 − 2 + 1, as if both ends were included; if you typed 7 you counted from 1 to 7. The loop uses 2, 3, 4, 5, 6: the end, 7, is not used, so there are 7 − 2 = 5 rounds.
explain: The numbers are 2, 3, 4, 5, 6: five of them. The number of rounds is the end minus the start, because the end is not included.
:::

:::predict
id: p_read
q: How do you read `for (const {{i}} of range(1, 4))`?
options:
- for each {{i}} from 1 to 4, including 4
- for each {{i}} from 1 up to 4, not including 4
- four times, always with {{i}} equal to 1
answer: 2
tags:
- range_end_excluded
- -
- loop_var_constant
why:
- This includes 4, which is the usual meaning in speech. In `range(1, 4)` the 4 is where the loop stops, not a value it uses.
- Right. "From 1 up to 4, not including 4" is exactly how the loop behaves: 1, 2 and 3.
- This says that the loop variable keeps one value. It takes the next value of the range in every round, and the number of rounds is the length of the range, here three.
explain: A `for ... of range(a, b)` loop runs for each value from `a` up to, but not including, `b`, and the loop variable is a new value in each round.
:::

## Fill the table

The loop header (line 2) is a row each round: that is the moment the loop variable gets its next value.

:::trace
id: tr_loop
q: Fill in the values after each line that runs.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 4)) {
    {{count}} = {{count}} + 2;
  }
vars: {{i}}, {{count}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | 2
- 2 | 2 | =2
- 3 | =2 | 4
- 2 | 3 | =4
- 3 | =3 | 6
slip: In every round the header gives `{{i}}` its next value (1, 2, 3) and leaves `{{count}}` alone; the line inside adds 2 to the current `{{count}}`. Write the new `{{count}}` only on the rows of line 3.
explain: Each round has two rows: the header sets the loop variable (1, 2, 3) and the line inside adds 2 to `{{count}}` (0, 2, 4, 6). After the third round the loop stops, because 4 is not part of the range.
:::

## Put the lines in order

:::parsons
id: ps_loop
q: Put the lines in an order that works: first the limit, then the loop for the numbers from 1 up to the limit, then the line that shows a number inside the loop, and the closing bracket last.
lines:
  let {{n}} = 4;
  for (const {{i}} of range(1, {{n}} + 1)) {
    {{show}}(`{{msgPoints}}${{{i}} * 10}`);
  }
slip: The loop uses `{{n}}` in its header, so `{{n}}` has to exist first. The line that shows a number belongs between the opening line of the loop and its closing bracket.
explain: The variable comes first because the loop header reads it. The line that is repeated sits between the header and the closing `}`, which ends the loop.
:::

## Fill the gaps

:::faded
id: fd_range
q: Complete the program so that it writes the numbers from 1 to 3.
code:
  let {{n}} = 3;
  for (const {{i}} ___ range(1, ___)) {
    {{show}}(`${{{i}}}`);
  }
answers:
- of
- {{n}} + 1
slip: The first gap is the word that connects the loop variable with the range. For the second gap, remember that the end of `range` is NOT included: to reach `{{n}}` it has to be one more.
explain: `for (const {{i}} of range(...))` takes the values of the range one by one. The end `{{n}} + 1` is 4, so the values are 1, 2 and 3, as many as `{{n}}`.
:::

## Your turn

The starter stores a number of days on the line that ends with `// {{input}}`. The checks change it and run your program again. Write a loop below it that shows one line for each day, from day 1 up to the last day: `{{msgDay}}1`, `{{msgDay}}2`, and so on. Then press **Check answers**. If the checks tell you a line is missing at the end, look at the end of your `range`.
