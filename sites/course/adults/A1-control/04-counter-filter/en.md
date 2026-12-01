---
title: Counter and filter
summary: An if inside a loop chooses which rounds count; a counter adds 1 for each. Use % to test divisibility.
checks:
  check_10: For the numbers 1 to 10 the program counts 3 divisible by 3
  check_2: For the numbers 1 to 2 it counts 0
  check_9: For the numbers 1 to 9 it counts 3, including the last number
  check_12: For the numbers 1 to 12 it counts 4
---
**Goal.** You will count how many numbers in a loop fit a rule, for example how many of the numbers from 1 to 10 are divisible by 3. That needs two plans and two new signs.

**The two signs.** Dividing whole numbers has a whole result and a leftover. The sign `/` gives the whole part, and `%` gives what is left over, the **{{remainder}}**:

- `/` is read "{{say:/}}": `10 / 3` is 3, because 3 goes into 10 three times. The part after the point is dropped: this is **{{integerDivision}}**, so `7 / 2` is 3, not 3.5.
- `%` is read "{{say:%}}": `10 % 3` is 1, because 10 = 3 · 3 + 1. A number is divisible by 3 exactly when `number % 3` is 0.

Think of sharing 10 zloty among 3 people: each gets 3 (`10 / 3`) and 1 is left over (`10 % 3`).

**The two plans.** A **{{counter}}** starts at 0 and goes up by 1 each time something happens. A **{{filter}}** is an `if` inside the loop that lets only the fitting rounds through. Together:

```oxs
let {{n}} = 6;
let {{count}} = 0;
for (const {{i}} of range(1, {{n}} + 1)) {
  if ({{i}} % 2 === 0) {
    {{count}} = {{count}} + 1;
  }
}
{{show}}(`{{msgPoints}}${{{count}}}`);
```

The counter goes up only inside the `if`: for 1 to 6 that is for 2, 4 and 6, so the program writes {{msgPoints}}3.

## Predict

:::predict
id: p_div
q: What will this program write?
code:
  {{show}}(`${7 / 2}`);
  {{show}}(`${7 % 2}`);
  {{show}}(`${10 / 3}`);
  {{show}}(`${10 % 3}`);
options:
- 3 / 1 / 3 / 1
- 3.5 / 1 / 3.33 / 1
- 1 / 3 / 1 / 3
answer: 1
tags:
- -
- integer_division
- remainder_vs_quotient
why:
- Right. 7 / 2 is 3 (two goes into seven three times), 7 % 2 is the leftover 1, and the same for 10 and 3: 3 and 1.
- This expects decimals, as a calculator would give. Dividing two whole numbers gives a whole number: the part after the point is dropped, so `7 / 2` is 3. A number with a decimal point is a different kind of number, which comes much later.
- This swaps the two signs. `/` gives the whole part of the division and `%` gives the leftover, not the other way round.
verify: output
explain: Whole-number division gives the whole part (`7 / 2` is 3) and `%` gives the remainder (`7 % 2` is 1). Together they rebuild the number: 7 = 2 · 3 + 1.
:::

:::predict
id: p_rem
q: What does `17 % 5` give? Type the number.
value: 2
tag: remainder_vs_quotient
whyWrong: If you typed 3, you gave the result of the division (17 / 5 is 3). The sign `%` gives what is left: 5 goes into 17 three times (15) and 2 remains.
explain: 17 = 5 · 3 + 2, so the remainder is 2. `%` is about the leftover, and a number is divisible by another exactly when the remainder is 0.
:::

:::predict
id: p_filter
q: What will this program write?
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 7)) {
    if ({{i}} % 2 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
  {{show}}(`${{{count}}}`);
options:
- 3
- 6
- 2
answer: 1
tags:
- -
- counter_every_round
- range_end_excluded
why:
- Right. The numbers are 1 to 6, and the even ones are 2, 4 and 6: the counter goes up three times.
- This counts every round. The counter is inside the `if`, so it goes up only for the numbers that pass the test. The `if` is a filter: it lets some rounds through and holds the others back.
- This stops before 6, so it finds only 2 and 4. `range(1, 7)` ends before 7, so 6 is included: the numbers are 1 to 6.
verify: output
explain: The filter `i % 2 === 0` lets through 2, 4 and 6, and the counter adds 1 for each of them: 3 in total.
:::

## Fill the table

:::trace
id: tr_filter
q: Fill in the values after each line that runs. The loop is for 1 to 4.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 5)) {
    if ({{i}} % 2 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
vars: {{i}}, {{count}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | =0
- 2 | 2 | =0
- 3 | =2 | =0
- 4 | =2 | 1
- 2 | 3 | =1
- 3 | =3 | =1
- 2 | 4 | =1
- 3 | =4 | =1
- 4 | =4 | 2
slip: Line 4 runs only after line 3 found a remainder of 0, so in the rows of line 3 the counter stays as it was. Only the rows of line 4 add 1: for the numbers 2 and 4.
explain: The `if` test (line 3) runs in every round, but line 4 runs only for 2 and 4, because only they leave a remainder of 0 when divided by 2. The counter ends at 2.
:::

## Put the lines in order

:::parsons
id: ps_count
q: Put the lines in an order that works: it counts how many numbers from 1 to 10 are divisible by 5.
lines:
  let {{count}} = 0;
  for (const {{i}} of range(1, 11)) {
    if ({{i}} % 5 === 0) {
      {{count}} = {{count}} + 1;
    }
  }
  {{show}}(`{{msgPoints}}${{{count}}}`);
slip: The counter has to exist before the loop. The line that adds 1 goes inside the `if`, and the `if` is inside the loop: each block is closed by its own bracket, the inner one first. The result is shown after the loop.
explain: The counter starts first. The filter (`if`) is inside the loop, and the line that adds 1 is inside the filter. The two closing brackets come in the reverse order, the inner one first, and the result is shown last.
:::

## Fill the gaps

:::faded
id: fd_filter
q: Complete the program so that it counts the numbers from 1 to 10 that are divisible by 5.
code:
  let {{count}} = 0;
  for (const {{i}} of range(1, 11)) {
    if ({{i}} ___ 5 === 0) {
      {{count}} = ___ + 1;
    }
  }
  {{show}}(`${{{count}}}`);
answers:
- %
- {{count}}
slip: The first gap is the sign that gives the leftover of a division: a number divides by 5 when the leftover is 0. The second gap is the old value of the counter, the same plan as the accumulator, only the step is 1.
explain: `%` gives the remainder, and `i % 5 === 0` means "divisible by 5". The counter update keeps the old value and adds 1: `{{count}} + 1`.
:::

## Your turn

The starter stores a number on the line that ends with `// {{input}}`. The checks change it and run your program again. Write the counter and the filter below it: count how many of the numbers from 1 to `{{n}}` are divisible by 3, and show the count as `{{msgDivisible}}` followed by the number. Then press **Check answers**. A count that is too high usually means that the counter is outside the `if`; a count that is too low often means that the range stops one number early.
