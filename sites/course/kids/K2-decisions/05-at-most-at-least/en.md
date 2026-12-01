---
title: At most, at least
summary: Is the boundary number included or not? Learn the signs for less than or equal to, and greater than or equal to, and test the numbers at the edge.
checks:
  check_ticket_1: A 12-year-old gets the child ticket
  check_ticket_2: A 13-year-old gets the normal ticket
  check_ticket_3: A 65-year-old gets the senior ticket
  check_ticket_4: A 64-year-old gets the normal ticket
---
**Goal.** At the end you can include or leave out the boundary number of a range, and you check it on purpose.

**You need:** comparisons with `<` and `>`, and `else if` from the earlier lessons. At school the signs "at most" and "at least" are written `≤` and `≥`. A program has no such keys. It writes them with two characters.

The cinema of the arcade sells tickets by age. A child ticket is for children **up to 12 years**. A senior ticket is for people **from 65 years**. Are 12 and 65 inside, or outside? The sign decides. Two new signs: {{ps:<=}}. {{ps:>=}}. In everyday words: `<=` is "at most", `>=` is "at least".

The table shows the difference for the number 12. The value `true` means that the number is included.

| age | 11 | 12 | 13 |
|---|---|---|---|
| `{{age}} < 12` | true | false | false |
| `{{age}} <= 12` | true | true | false |

```oxs
// {{cAgeNow}}
let {{age}} = 12;
// {{cDecide}}
if ({{age}} <= 12) {
  {{show}}("{{msgChild}}");
} else if ({{age}} >= 65) {
  {{show}}("{{msgSenior}}");
} else {
  {{show}}("{{msgNormal}}");
}
```

Mistakes happen at the **boundary**: at exactly 12 and exactly 65. This is why you test these numbers on purpose, and the number next to them (13, 64).

## Predict

:::predict
id: p_read
q: How do you read `{{age}} <= 12` aloud?
options:
- {{age}} is less than or equal to 12
- {{age}} is less than 12
- {{age}} is at least 12
answer: 1
tags:
- -
- boundary_equal
- sign_direction
why:
- Yes. The sign is "less than" with an equal sign added, so 12 itself counts, too: "at most 12".
- No. That is `<`, which leaves 12 out. With `<=` the number 12 is inside.
- No. "At least 12" is `>=`. The sign `<=` points the other way: 12 or fewer.
explain: `<=` is read "less than or equal to", `>=` is read "greater than or equal to".
:::

:::predict
id: p_boundary
q: The hero is exactly 12 years old. What will this program write?
code:
  let {{age}} = 12;
  {{show}}(`${{{age}} <= 12}`);
  {{show}}(`${{{age}} < 12}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- boundary_equal
- -
- boundary_equal
why:
- No. `<` leaves the boundary out: 12 is not less than 12, so the second answer is false.
- Yes. With `<=` the number 12 counts, so true. With `<` it does not count, so false.
- No. 12 is "less than or equal to" 12, because it is equal. So the first answer is true.
verify: output
:::

:::predict
id: p_senior
q: The visitor is exactly 65 years old. What will this program write?
code:
  let {{age}} = 65;
  {{show}}(`${{{age}} >= 65}`);
  {{show}}(`${{{age}} > 65}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- boundary_equal
- -
- boundary_equal
why:
- No. `>` leaves the boundary out: 65 is not greater than 65, so the second answer is false.
- Yes. `>=` takes 65 in (true), and `>` leaves it out (false).
- No. 65 is "greater than or equal to" 65, because it is equal. So the first answer is true.
verify: output
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then try the ages 11, 13, 64 and 65 one after another. Which ticket appears each time?

## Follow the program

:::trace
id: tr_ticket
q: For each age, does the line run? Write yes or no. One column for each age.
code:
  let {{age}} = 12;
  if ({{age}} <= 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} >= 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
vars: age 12, age 13, age 65
rows:
- 3 | yes | no | no
- 5 | no | no | yes
- 7 | no | yes | no
explain: 12 is inside the first question because of `<=`. 13 is outside both questions. 65 is inside the second question because of `>=`.
hint: Go down the questions from the top for the age of the column, and stop at the first true one. Remember that the boundary numbers 12 and 65 are included.
:::

## Put the lines in order

:::parsons
id: ps_ticket
q: Put the lines in order. Rules: the age comes first, and the child question is asked before the senior one.
lines:
  let {{age}} = 12;
  if ({{age}} <= 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} >= 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
explain: A name must exist before it is used. Then the chain goes from the first question to the last road, `else`.
hint: First the age. Then `if` with its block, then `else if` with its block, then `else` with its block, and the closing bracket.
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the chain. The child ticket is up to 12 years, the senior ticket is from 65 years. Both boundary numbers are included.
code:
  let {{age}} = 30;
  if ({{age}} ___ 12) {
    {{show}}("{{msgChild}}");
  } else if ({{age}} ___ 65) {
    {{show}}("{{msgSenior}}");
  } else {
    {{show}}("{{msgNormal}}");
  }
answers:
- <=
- >=
explain: "Up to 12" includes 12, so `<=`. "From 65" includes 65, so `>=`.
hint: Both boundary numbers belong to their group, so both signs include the equal case. The first sign points to smaller numbers, the second to bigger ones.
:::

## Your turn

The editor has the age of a visitor. Below it, write the chain of three roads. Up to 12 years: `{{msgChild}}`. From 65 years: `{{msgSenior}}`. Everybody else: `{{msgNormal}}`. Exactly one line must appear. The checks try the ages 12, 13, 65 and 64: right at the boundaries. They change the marked line (it ends with `// {{input}}`). Then press **Check answers**.
