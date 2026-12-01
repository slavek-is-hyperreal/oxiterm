---
title: The accumulator plan
summary: Start a total at 0 and add to it in every round of a loop. Sum up a saving plan.
checks:
  check_4: After 4 days of saving 1, 2, 3 and 4 the program shows a total of 10
  check_1: After 1 day it shows a total of 1
  check_10: After 10 days it shows a total of 55
---
**Goal.** You will learn your first **{{plan}}**: a pattern of lines that solves a whole family of tasks. Professionals do not invent a loop from scratch each time; they recognise the plan. This one collects a sum, and it is called the **{{accumulator}}**.

**The task.** You save money every day: 1 on day 1, 2 on day 2, 3 on day 3, and so on. How much do you have after `{{n}}` days? Every plan has **{{subgoal}}s**, small steps with a name. Here they are, written as comments in a worked example:

```oxs
let {{n}} = 4;
// {{cGoal1}}
let {{total}} = 0;
// {{cGoal2}}
for (const {{i}} of range(1, {{n}} + 1)) {
  {{total}} = {{total}} + {{i}};
}
// {{cGoal3}}
{{show}}(`{{msgTotal}}${{{total}}}`);
```

Read the three subgoals. First the total starts at 0, so there is something to add to. Then, in every round, the line `{{total}} = {{total}} + {{i}};` takes the old total, adds the loop variable and stores the result back: this is the **update** from lesson A0.2 inside a loop. At the end, once the loop is over, the total is shown.

## Predict

:::predict
id: p_acc
q: What will this program write?
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 4)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`${{{total}}}`);
options:
- 6
- 3
- 10
answer: 1
tags:
- -
- overwrite_not_add
- range_end_excluded
why:
- Right. The loop adds 1, then 2, then 3 (the range stops before 4), and 1 + 2 + 3 = 6.
- This is the last number only. It would be true for `{{total}} = {{i}};`, which replaces the total in every round. Here the right side contains `{{total}}`, so the old total is kept and the new number is added to it.
- This adds up to 4, as if the end of the range was included. `range(1, 4)` stops before 4, so the numbers are 1, 2 and 3.
verify: output
explain: Each round stores the old total plus the loop variable: 0 + 1 = 1, 1 + 2 = 3, 3 + 3 = 6. The end of the range is not used.
:::

:::predict
id: p_start
q: What will this program write? Type the number.
code:
  let {{total}} = 10;
  for (const {{i}} of range(1, 4)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`${{{total}}}`);
value: 16
tag: wrong_initial_value
whyWrong: If you typed 6, you forgot the starting value: the total starts at 10 here, not at 0, so everything is added to 10. If you typed something else, add the three numbers 1, 2 and 3 to the starting value, one round at a time.
explain: The loop still adds 1 + 2 + 3 = 6, but it adds it to the starting value 10, so the result is 16. That is why a sum must start at 0.
:::

:::predict
id: p_plan
q: Which plan is a variable that starts at 0 and grows in every round of a loop by the value of the loop variable?
options:
- a counter
- an accumulator
- a filter
answer: 2
why:
- A counter also starts at 0 and grows, but it grows by exactly 1 each time and counts how many times something happened. Here the total grows by the loop variable, which is different in every round.
- Right. An accumulator collects a value: it keeps a running total and adds something new to it in every round.
- A filter does not collect anything: it decides which rounds count at all, with an `if`. You will meet it in a later lesson.
explain: A counter adds 1 and counts, an accumulator adds a value and totals, and a filter chooses which rounds take part. Knowing the name of the plan lets you reach for it quickly.
:::

## Fill the table

:::trace
id: tr_acc
q: Fill in the values after each line that runs. This time the range starts at 2.
code:
  let {{total}} = 0;
  for (const {{i}} of range(2, 5)) {
    {{total}} = {{total}} + {{i}};
  }
vars: {{i}}, {{total}}
rows:
- 1 | - | 0
- 2 | 2 | =0
- 3 | =2 | 2
- 2 | 3 | =2
- 3 | =3 | 5
- 2 | 4 | =5
- 3 | =4 | 9
slip: Fill the loop header rows with the next value of the range (2, 3, 4) and leave the total alone there. Only the rows of line 3 change the total, and each time it is the old total plus the loop variable of that round.
explain: The total goes 0, then 0 + 2 = 2, then 2 + 3 = 5, then 5 + 4 = 9. The range starts at 2 and stops before 5, so the loop runs for 2, 3 and 4.
:::

## Put the lines in order

:::parsons
id: ps_plan
q: Put the lines in an order that follows the three subgoals: start the total at 0, repeat for the numbers from 1 to 5 adding each one, show the result.
lines:
  // {{cGoal1}}
  let {{total}} = 0;
  // {{cGoal2}}
  for (const {{i}} of range(1, 6)) {
    {{total}} = {{total}} + {{i}};
  }
  // {{cGoal3}}
  {{show}}(`{{msgTotal}}${{{total}}}`);
slip: Follow the subgoals in the order of their numbers. The total has to exist before the loop updates it, and it is shown only after the loop is over, not inside it.
explain: Subgoal 1 comes first: the total starts at 0. Then subgoal 2, the loop that updates it. The total is shown last, once, when it is complete.
:::

## Fill the gaps

First one gap, then two. Both programs follow the same three subgoals.

:::faded
id: fd_one
q: Complete the update line so that the loop adds each number to the total.
code:
  let {{n}} = 5;
  let {{total}} = 0;
  for (const {{i}} of range(1, {{n}} + 1)) {
    {{total}} = ___;
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- {{total}} + {{i}} | {{i}} + {{total}}
slip: The right side has to hold the old total, so that it is not lost, and the number of this round. A line that only mentions the loop variable replaces the total in every round.
explain: `{{total}} + {{i}}` keeps the old total and adds the number of this round. For `{{n}}` equal to 5 the program writes {{msgTotal}}15.
:::

:::faded
id: fd_two
q: Complete the program: the total must start from the right value, and the range must reach `{{n}}`.
code:
  let {{n}} = 5;
  let {{total}} = ___;
  for (const {{i}} of range(1, ___)) {
    {{total}} = {{total}} + {{i}};
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- 0
- {{n}} + 1
slip: The first gap is subgoal 1: a sum starts with nothing, which is 0. The second gap is the end of the range: it is not included, so to reach `{{n}}` the end has to be one more.
explain: The total starts at 0, so nothing is added that does not belong. The end `{{n}} + 1` makes the loop run for 1 up to and including `{{n}}`.
:::

## Your turn

The starter stores a number of days on the line that ends with `// {{input}}`. The checks change it and run your program again. Write the plan below it, with its three subgoals: start a total at 0, add every day number from 1 to `{{n}}` to it in a loop, and show it as `{{msgTotal}}` followed by the total. Then press **Check answers**. The checks look at the typical slips of this plan: a total replaced instead of growing, a wrong starting value, and a range that stops one day early.
