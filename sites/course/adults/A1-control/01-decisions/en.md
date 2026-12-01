---
title: Decisions with if and else
summary: One branch runs: the first whose condition is true. Show whether a number is negative, zero or positive.
checks:
  check_negative: For -5 the program shows {{msgNegative}}
  check_zero: For 0 it shows {{msgZero}}, and only that
  check_positive: For 7 it shows {{msgPositive}}
---
**Goal.** Until now every line ran. Now the program will **choose** which lines run, using a yes-or-no question from lessons A0.3 to A0.5. You will show whether a number is negative, zero or positive.

`if` starts a decision. After it come a condition in brackets and a **{{block}}**: lines between curly brackets `{ }` that run only when the condition is `true`. `else` is the **{{branch}}** for all the other cases.

```oxs
let {{points}} = 12;
if ({{points}} >= 10) {
  {{show}}("{{msgWin}}");
} else {
  {{show}}("{{msgGo}}");
}
```

For three or more cases, `else if` adds a branch with its own condition. The conditions are checked **from the top, one at a time**; the first that is true runs, and everything after it is skipped, even if it would be true too.

```oxs
let {{number}} = 0;
if ({{number}} < 0) {
  {{show}}("{{msgNegative}}");
} else if ({{number}} === 0) {
  {{show}}("{{msgZero}}");
} else {
  {{show}}("{{msgPositive}}");
}
```

Notice that the second condition is only checked when the first was `false`. That is why `else if` means "otherwise, if".

## Predict

:::predict
id: p_branch
q: What will this program write?
code:
  let {{number}} = 5;
  if ({{number}} > 3) {
    {{show}}("A");
  } else if ({{number}} > 1) {
    {{show}}("B");
  } else {
    {{show}}("C");
  }
options:
- A
- A / B
- B
answer: 1
tags:
- -
- all_branches_run
- first_true_wins
why:
- Right. 5 > 3 is true, so the first branch runs and writes A. The two other branches are skipped, even though 5 > 1 is true as well.
- This runs two branches. Only one branch of an `if` / `else if` / `else` chain ever runs: after the first true condition the rest is not even checked.
- This picks the branch that fits "best". The program does not look for the best fit: it checks from the top and takes the FIRST true condition, which is 5 > 3.
verify: output
explain: The conditions are checked from the top and the first true one wins. Order matters: the other branches are skipped, even when their conditions would also be true.
:::

:::predict
id: p_read
q: How do you read `} else if ({{number}} === 0) {` in words?
options:
- and also, if the number is zero
- otherwise, if the number is zero (checked only when the condition above was false)
- if the number is zero, instead of everything
answer: 2
tags:
- all_branches_run
- -
- -
why:
- This reads `else if` as an extra check that always happens. It is a check that happens only when every condition above it was false.
- Right. `else if` means "otherwise, if": it is reached only when the conditions above it were false, and then it asks its own question.
- Close, but `else if` does not replace the other branches: it is one more step in a chain. When an earlier condition is true, it is never reached.
explain: `else if` = "otherwise, if". It is reached only when the conditions above were false, which is why only one branch of the chain runs.
:::

## Fill the table

The table lists only the lines that run. Lines of branches that are skipped do not appear.

:::trace
id: tr_branch
q: Fill in the values after each line.
code:
  let {{points}} = 0;
  let {{number}} = 0;
  if ({{number}} < 0) {
    {{points}} = {{points}} - 1;
  } else if ({{number}} === 0) {
    {{points}} = {{points}} + 10;
  } else {
    {{points}} = {{points}} + 1;
  }
vars: {{points}}, {{number}}
rows:
- 1 | 0 | -
- 2 | =0 | 0
- 3 | =0 | =0
- 5 | =0 | =0
- 6 | 10 | =0
slip: Follow the chain from the top. Line 3 asks whether the number is below zero: it is not, so line 4 is skipped. Line 5 asks whether it is exactly zero: it is, so line 6 runs and adds 10. The `else` branch (line 8) never runs, because the chain ended at the first true condition.
explain: Line 3 is false (0 is not below 0), so the program goes on to line 5. Line 5 is true, so line 6 runs: 0 + 10 = 10. After that the whole chain is finished and the `else` is skipped.
:::

## Put the lines in order

:::parsons
id: ps_two
q: Put the lines in an order that works: the number first, then the decision "if the number is less than zero show negative, otherwise show positive".
lines:
  let {{number}} = 3;
  if ({{number}} < 0) {
    {{show}}("{{msgNegative}}");
  } else {
    {{show}}("{{msgPositive}}");
  }
slip: The decision starts with `if` and its condition. Each branch has a line that shows its word, and `else` opens the second one. The closing bracket `}` of the whole decision is the last line.
explain: The `if` line opens the first block and holds the condition. The line `} else {` closes that block and opens the second one, and the final `}` closes the whole decision.
:::

## Fill the gaps

:::faded
id: fd_chain
q: Complete the program so that it writes {{msgWarm}} for a temperature of 15.
code:
  let {{temperature}} = 15;
  if ({{temperature}} ___ 10) {
    {{show}}("{{msgCold}}");
  } ___ if ({{temperature}} < 25) {
    {{show}}("{{msgWarm}}");
  } ___ {
    {{show}}("{{msgHot}}");
  }
answers:
- <
- else
- else
slip: The first condition asks for "below 10" with the sign you read "less than". The two other gaps are the same word: the one that means "otherwise", used first before `if` and then on its own for the last branch.
explain: `<` asks whether the temperature is below 10; `else if` adds the next question, and the last `else` takes everything that is left. For 15 the first condition is false and the second is true, so the program writes {{msgWarm}}.
:::

## Your turn

The starter stores a number on the line that ends with `// {{input}}`. The checks change it and run your program again, with a negative number, with zero and with a positive one. Write the decision below it: show {{msgNegative}}, {{msgZero}} or {{msgPositive}}, exactly one of them. Then press **Check answers**. If the check for 0 fails, ask yourself which of your conditions is true for zero.
