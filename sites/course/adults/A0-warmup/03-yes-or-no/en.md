---
title: Yes or no questions
summary: A comparison asks a question and answers true or false. Read and use <, > and ===.
checks:
  check_cheaper: With prices 20 and 25 the program shows true, then false
  check_dearer: With prices 30 and 25 it shows false, then false
  check_same: With prices 25 and 25 it shows false, then true
---
**Goal.** You will ask a program yes-or-no questions about two numbers, read the answers, and keep two signs apart that look alike: `=` stores a value, `===` asks a question.


A **{{comparison}}** is a question about two values, for example "is the first price less than the second?". The answer is not a number or a word: it is a value of its own kind, a **{{bool}}**, and it has only two possible values: `true` and `false`. A question like this, whose answer decides what the program does next, is called a **{{condition}}**.

Three signs make a question. Each one is read aloud in a fixed way, so say it out loud when you meet it:

| Sign | Spoken form | Example | Answer |
|---|---|---|---|
| `<` | {{say:<}} | `3 < 5` | `true` |
| `>` | {{say:>}} | `3 > 5` | `false` |
| `===` | {{say:===}} | `4 === 4` | `true` |

{{ps:===}}. Do not confuse the two signs that look alike: `=` **stores** (it changes a variable, and is read "{{say:=}}"), `===` **asks** (it changes nothing and gives `true` or `false`). A question can be shown with a template, just like a number:

```oxs
let {{points}} = 7;
{{show}}(`${{{points}} > 3}`);
```

This writes `true`: the comparison is calculated, and the template turns its answer into text.

## Predict

:::predict
id: p_read
q: How do you read the line `{{priceA}} === {{priceB}}` aloud?
options:
- {{priceA}} becomes {{priceB}}
- {{priceA}} is equal to {{priceB}}
- {{priceA}} is not equal to {{priceB}}
answer: 2
tags:
- assign_vs_compare
- -
- -
why:
- This is how the single sign `=` is read, and it describes an instruction that changes a variable. Three signs, `===`, ask a question and change nothing.
- Right. `===` is read "is equal to": it asks whether the two values are the same and answers `true` or `false`.
- Close, but the sign for "is not equal to" is a different one (`!==`, in the next lesson). `===` asks whether they are equal.
explain: `===` is read "is equal to". It is a question, not an instruction, so the program stays exactly as it was and only gets an answer.
:::

:::predict
id: p_less
q: What will this program write? Think about each line before you choose.
code:
  {{show}}(`${3 < 5}`);
  {{show}}(`${3 > 5}`);
  {{show}}(`${4 === 4}`);
options:
- true / false / true
- true / true / true
- false / true / false
answer: 1
tags:
- -
- comparison_reversed
- comparison_reversed
why:
- Right. 3 is less than 5, so the first answer is `true`; 3 is not greater than 5, so the second is `false`; 4 is equal to 4, so the third is `true`.
- This answers "yes" to everything. A comparison can be false: `3 > 5` asks whether 3 is greater than 5, and it is not.
- This reads each sign the other way round (`<` as "greater than"). The wide end of the sign points at the larger number: in `3 < 5` the point is on the side of the smaller one.
verify: output
explain: Each line is a separate question and is answered on its own: `3 < 5` is true, `3 > 5` is false, `4 === 4` is true.
:::

:::predict
id: p_recalc
q: What will this program write?
code:
  let {{points}} = 7;
  {{show}}(`${{{points}} === 7}`);
  {{points}} = 3;
  {{show}}(`${{{points}} === 7}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- answer_not_recalculated
- -
- assign_vs_compare
why:
- This remembers the first answer. A comparison is calculated again every time its line runs, with the values the variables have at that moment: after `{{points}} = 3;` the answer changes.
- Right. At the first question `{{points}}` holds 7, so the answer is `true`. Line 3 stores 3, so at the second question the answer is `false`.
- This treats `{{points}} === 7` in line 2 as if it stored 7 or was false from the start. It only asks: the variable holds 7 there, so the answer is `true`.
verify: output
explain: `===` only asks, with the values of that moment. `=` is the one that changes a variable, and the next question then gets a new answer.
:::

## Fill the table

A variable can hold a `true` or `false` too. Write them as `true` and `false`.

:::trace
id: tr_bool
q: Fill in the values after each line.
code:
  let {{priceA}} = 20;
  let {{priceB}} = 25;
  let {{cheaper}} = {{priceA}} < {{priceB}};
  {{priceA}} = 30;
  {{cheaper}} = {{priceA}} < {{priceB}};
vars: {{priceA}}, {{priceB}}, {{cheaper}}
rows:
- 1 | 20 | - | -
- 2 | =20 | 25 | -
- 3 | =20 | =25 | true
- 4 | 30 | =25 | =true
- 5 | =30 | =25 | false
slip: Remember that a comparison is calculated with the values at that moment and its answer is stored. Line 3 stores the answer for 20 and 25. Line 4 changes only the price, not the answer; only line 5 calculates a new answer, now for 30 and 25.
explain: The answer in `{{cheaper}}` was calculated in line 3 and stayed `true` while line 4 changed the price. It changes only when line 5 asks the question again with the new price: 30 is not less than 25, so `false`.
:::

## Put the lines in order

:::parsons
id: ps_two
q: Put the lines in an order that works: the two prices first, then the question "is the first price less than the second?", then the question "is the first price greater than the second?".
lines:
  let {{priceA}} = 20;
  let {{priceB}} = 25;
  {{show}}(`${{{priceA}} < {{priceB}}}`);
  {{show}}(`${{{priceA}} > {{priceB}}}`);
slip: A line that uses a price can only work after the line that creates it. Then put the two questions in the order the task names them: first less than, then greater than.
explain: Both prices have to exist before a question uses them, so their `let` lines come first. Then the two questions follow in the order asked.
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the program. The first question asks whether `{{priceA}}` is greater than `{{priceB}}`, the second whether they are equal.
code:
  let {{priceA}} = 30;
  let {{priceB}} = 25;
  {{show}}(`${{{priceA}} ___ {{priceB}}}`);
  {{show}}(`${{{priceA}} ___ {{priceB}}}`);
answers:
- >
- ===
slip: Say each question aloud first. "Greater than" is the sign whose open side faces the first price. "Is equal to" is the one with three signs, because a single `=` would store a value instead of asking.
explain: `>` is read "greater than" and `===` is read "is equal to". For 30 and 25 the program writes `true`, then `false`.
:::

## Your turn

The starter stores two prices on the lines that end with `// {{input}}`. The checks change those lines and run your program again. Write two lines below them. The first shows whether `{{priceA}}` is **less than** `{{priceB}}`. The second shows whether they are **equal**. Each answer is written with a template, one answer per line, in that order. Then press **Check answers**.

If a line does not work, remember the rule of this lesson: `=` stores, `===` asks.
