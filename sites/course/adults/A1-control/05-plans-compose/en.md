---
title: Putting two plans together
summary: Combine the filter and the accumulator to add only the numbers that fit a rule.
checks:
  check_10: For the numbers 1 to 10 the program shows 18 (3 + 6 + 9)
  check_2: For the numbers 1 to 2 it shows 0
  check_9: For the numbers 1 to 9 it shows 18, including the last number
  check_12: For the numbers 1 to 12 it shows 30
---
**Goal.** Each plan alone is easy. The hard part, a well-known stumbling block for beginners, is putting them **together** in one program. In this lesson you will solve a task you have not seen, by naming its plans and subgoals first and writing lines only afterwards.

**The task.** Add up only the numbers from 1 to `{{n}}` that are divisible by 3. For `{{n}}` equal to 10 that is 3 + 6 + 9 = 18.

**Name the plans.** "Add up" is the **{{accumulator}}** (lesson A1.3): a total that starts at 0. "Only the numbers that are divisible by 3" is the **{{filter}}** (lesson A1.4): an `if` with `%`. The two fit together like this: the filter is inside the loop, and the accumulator's update is inside the filter.

```oxs
let {{n}} = 10;
// {{cGoal1}}
let {{total}} = 0;
// {{cGoal2}}
for (const {{i}} of range(1, {{n}} + 1)) {
  // {{cGoalFilter}}
  if ({{i}} % 3 === 0) {
    {{total}} = {{total}} + {{i}};
  }
}
// {{cGoal3}}
{{show}}(`{{msgSumDivisible}}${{{total}}}`);
```

Compare the update with the counter of lesson A1.4: a counter adds `1`, an accumulator adds **the number itself**. That one word separates "how many numbers fit" from "what they add up to".

## Predict

:::predict
id: p_plans
q: Which two plans do you combine to add up only the even numbers from 1 to 10?
options:
- a counter and a filter
- an accumulator and a filter
- an accumulator only
answer: 2
tags:
- counted_not_summed
- -
- summed_all
why:
- A counter would tell you how many even numbers there are (5), not what they add up to (30). To get the sum you need to add the numbers themselves.
- Right. The accumulator holds the running total and the filter lets only the even numbers reach the line that adds. Each plan does one job.
- An accumulator alone adds every number, even and odd. Something has to hold the odd numbers back, and that is the filter, an `if` inside the loop.
explain: "Add up" points to the accumulator, "only those that fit a rule" points to the filter. Naming the plans first tells you which lines you will need.
:::

:::predict
id: p_run
q: What will this program write?
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 7)) {
    if ({{i}} % 2 === 0) {
      {{total}} = {{total}} + {{i}};
    }
  }
  {{show}}(`${{{total}}}`);
options:
- 12
- 21
- 3
answer: 1
tags:
- -
- summed_all
- counted_not_summed
why:
- Right. The numbers 1 to 6 pass the filter if they are even: 2, 4 and 6. They add up to 12.
- This is the sum of ALL the numbers from 1 to 6. The addition is inside the `if`, so the odd numbers are never added.
- This is how many numbers pass the filter (2, 4 and 6: three of them). The line adds the number `{{i}}`, not 1, so the result is a sum, not a count.
verify: output
explain: The filter lets through 2, 4 and 6, and the accumulator adds the numbers themselves: 2 + 4 + 6 = 12.
:::

## Fill the table

:::trace
id: tr_combo
q: Fill in the values after each line that runs. The filter keeps only the odd numbers.
code:
  let {{total}} = 0;
  for (const {{i}} of range(1, 5)) {
    if ({{i}} % 2 === 1) {
      {{total}} = {{total}} + {{i}};
    }
  }
vars: {{i}}, {{total}}
rows:
- 1 | - | 0
- 2 | 1 | =0
- 3 | =1 | =0
- 4 | =1 | 1
- 2 | 2 | =1
- 3 | =2 | =1
- 2 | 3 | =1
- 3 | =3 | =1
- 4 | =3 | 4
- 2 | 4 | =4
- 3 | =4 | =4
slip: Only the rows of line 4 change the total, and line 4 runs only when line 3 found an odd number (remainder 1). For 2 and 4 the test is false, so the total stays as it was; for 1 and 3 it adds the number itself.
explain: The odd numbers are 1 and 3. Line 4 adds 1 (total 1) and then 3 (total 4). For 2 and 4 the filter holds the round back, so the total does not change.
:::

## Put the lines in order

The comments are the subgoals. Put each line after the comment it belongs to.

:::parsons
id: ps_plans
q: Put the lines in an order that works: it adds the even numbers from 1 to 6.
lines:
  // {{cGoal1}}
  let {{total}} = 0;
  // {{cGoal2}}
  for (const {{i}} of range(1, 7)) {
    // {{cGoalFilter}}
    if ({{i}} % 2 === 0) {
      {{total}} = {{total}} + {{i}};
    }
  }
  // {{cGoal3}}
  {{show}}(`{{msgTotal}}${{{total}}}`);
slip: Read the labels as a list of steps and place the code after its label. The filter label sits inside the loop, and the line that adds sits inside the filter. The result is shown after the loop is closed.
explain: Subgoal 1 starts the total, subgoal 2 opens the loop, the filter label opens the `if` inside it and the update goes inside the `if`. The two closing brackets come inner first, and the result is shown last.
:::

## Fill the gaps

:::faded
id: fd_combo
q: Complete the update line so that the program adds the even numbers to the total.
code:
  let {{n}} = 6;
  let {{total}} = 0;
  for (const {{i}} of range(1, {{n}} + 1)) {
    if ({{i}} % 2 === 0) {
      ___ = ___ + ___;
    }
  }
  {{show}}(`{{msgTotal}}${{{total}}}`);
answers:
- {{total}}
- {{total}}
- {{i}}
slip: The line stores a new value in the total, so the first gap is the total itself. On the right side the old total is kept (second gap), and the number of this round is added (third gap), not 1.
explain: This is the update of the accumulator: `{{total}} = {{total}} + {{i}}`, placed inside the filter. For `{{n}}` equal to 6 the program writes {{msgTotal}}12.
:::

## Your turn

The starter stores a number on the line that ends with `// {{input}}`. The checks change it and run your program again. Add up the numbers from 1 to `{{n}}` that are divisible by 3 and show the sum as `{{msgSumDivisible}}` followed by the number. Name the two plans and the subgoals first (the worked example above is your model, with a different rule), then write the lines. Press **Check answers**. If the result is 3 instead of 18, you counted: the line has to add the number itself.
