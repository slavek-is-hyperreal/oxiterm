---
title: The boundary value
summary: At exactly the boundary the answer depends on one sign. Read and use <=, >= and !==.
checks:
  check_100: With a cart of exactly 100 the program shows true, false, false
  check_99: With a cart of 99 it shows false, true, false
  check_120: With a cart of 120 it shows true, true, false
  check_50: With a cart of exactly 50 it shows false, true, true
---
**Goal.** You will write rules such as "free delivery from 100" and decide what they say about the number 100 itself. That is the place where most mistakes with comparisons happen.

A shop gives free delivery "from 100 zloty". Does a cart of exactly 100 get it? In everyday speech people disagree; a program cannot, so the sign has to say it. `>` leaves the boundary out. Three more signs include it or turn the question round:

| Sign | Spoken form | Example | Answer |
|---|---|---|---|
| `<=` | {{say:<=}} | `5 <= 5` | `true` |
| `>=` | {{say:>=}} | `5 >= 6` | `false` |
| `!==` | {{say:!==}} | `5 !== 6` | `true` |

{{ps:!==}}. It is the opposite of `===`: it is `true` when the two values differ. Here is the boundary in numbers:

| `cart` | `cart > 100` | `cart >= 100` |
|---|---|---|
| 99 | `false` | `false` |
| 100 | `false` | `true` |
| 101 | `true` | `true` |

Only the middle row differs: that is the **{{boundary}}**. The two signs give the same answer everywhere else.

## Predict

:::predict
id: p_read
q: How do you read the sign in `{{cart}} <= 50` aloud?
options:
- less than
- less than or equal to
- less than and equal to
answer: 2
tags:
- boundary_excluded
- -
- -
why:
- This is how `<` is read, and `<` leaves the boundary out: for 50 the answer would be `false`. The sign `<=` has a second part, "or equal to", that keeps the number 50 itself.
- Right. "Less than or equal to" is true when the cart is below 50 and also when it is exactly 50.
- It sounds close, but nothing can be less than 50 and equal to 50 at the same time. The word is "or": the answer is `true` if either of the two is true.
explain: `<=` is read "less than or equal to": the boundary value counts. `<` is read "less than": the boundary value does not count.
:::

:::predict
id: p_boundary
q: What will this program write? The cart is exactly on the boundary.
code:
  let {{cart}} = 100;
  {{show}}(`${{{cart}} > 100}`);
  {{show}}(`${{{cart}} >= 100}`);
  {{show}}(`${{{cart}} !== 100}`);
options:
- true / true / false
- false / true / false
- false / true / true
answer: 2
tags:
- boundary_excluded
- -
- not_equal_confused
why:
- This counts 100 as "greater than 100". A number is never greater than itself, so `>` gives `false` on the boundary. Only `>=` is also true for the number itself.
- Right. 100 is not greater than 100 (`false`), it is greater than or equal to 100 (`true`), and it is not different from 100 (`false`).
- The first two answers are right, but `!==` asks whether the values DIFFER, and 100 and 100 do not differ, so the answer is `false`. `!==` is not "equal".
verify: output
explain: On the boundary `>` gives `false` and `>=` gives `true`; `!==` asks whether the values differ, and the cart does not differ from 100.
:::

:::predict
id: p_typed
q: What does `{{cart}} <= 50` give when `{{cart}}` is 50? Type `true` or `false`.
value: true
tag: boundary_excluded
whyWrong: If you typed false, you may have read `<=` as `<`. The sign `<=` is true when the values are less than OR equal, so the number 50 itself passes the test.
explain: 50 is equal to 50, and `<=` accepts "equal", so the answer is `true`. Only `<` would give `false` here.
:::

## Fill the table

:::trace
id: tr_delivery
q: Fill in the values after each line.
code:
  let {{cart}} = 99;
  let {{delivery}} = {{cart}} >= 100;
  {{cart}} = 100;
  {{delivery}} = {{cart}} >= 100;
vars: {{cart}}, {{delivery}}
rows:
- 1 | 99 | -
- 2 | =99 | false
- 3 | 100 | =false
- 4 | =100 | true
slip: Calculate each comparison with the value at that moment. In line 2 the cart is 99, below 100. In line 3 only the cart changes. In line 4 the question is asked again with 100, and `>=` accepts the boundary number itself.
explain: The cart of 99 is not "100 or more", so line 2 gives `false`. Line 3 changes the cart but not the stored answer. Line 4 asks again: 100 is greater than or equal to 100, so `true`.
:::

## Put the lines in order

:::parsons
id: ps_age
q: Put the lines in an order that works: the age first, then the question "is the age at least 18?", then "is the age different from 18?", then "is the age at most 6?".
lines:
  let {{age}} = 18;
  {{show}}(`${{{age}} >= 18}`);
  {{show}}(`${{{age}} !== 18}`);
  {{show}}(`${{{age}} <= 6}`);
slip: The variable has to be created before any question uses it. After that, follow the order of the questions in the task: at least, different from, at most.
explain: The age is created first, because every question uses it. The three questions then follow in the order asked. "At least 18" is `>=`, "different from 18" is `!==`, "at most 6" is `<=`.
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the program. The first question asks whether the cart is at least 100, the second whether it differs from 100, the third whether it is at most 100.
code:
  let {{cart}} = 100;
  {{show}}(`${{{cart}} ___ 100}`);
  {{show}}(`${{{cart}} ___ 100}`);
  {{show}}(`${{{cart}} ___ 100}`);
answers:
- >=
- !==
- <=
slip: Match each phrase to a sign and say it aloud. "At least" means this number or more, so the boundary counts (`>=`). "Differs from" is the opposite of "is equal to". "At most" means this number or less, so the boundary counts again (`<=`).
explain: "At least 100" is `>=`, "differs from 100" is `!==`, "at most 100" is `<=`. For a cart of 100 the program writes `true`, `false`, `true`.
:::

## Your turn

The starter stores a cart on the line that ends with `// {{input}}`. The checks change it and run your program again. Write three lines below it, one answer per line, each shown with a template: **free delivery from 100** (the cart is at least 100), **the cart is not exactly 100**, and **a small order, up to 50** (the cart is at most 50). Then press **Check answers**. When one check fails, look first at the cart of exactly 100 or exactly 50: that is where the boundary decides.
