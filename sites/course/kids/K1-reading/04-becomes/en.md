---
title: A new value replaces the old one
summary: A variable can get a new value. The old value is gone. Take a life away and add points, and follow the table to see it.
checks:
  check_hit_1: With 3 lives and 0 points, after one hit and a coin, the program writes 2 lives and 10 points
  check_hit_2: With 5 lives and 20 points, it writes 4 lives and 30 points
---
**Goal.** At the end you can change what a variable remembers, and you know that the old value is gone.

**You need:** variables and templates from lessons 2 and 3, and small whole numbers: 3 - 1 = 2, 0 + 10 = 10. No negative numbers appear in this course.

In a game, lives and points change all the time. A variable is not fixed: a line can **store a new value** under a name that already exists. This is called an **assignment**. Note that there is no `let` the second time: the name exists already.

```oxs
// {{cStart}}
let {{lives}} = 3;
// {{cHit}}
{{lives}} = {{lives}} - 1;
// {{cShowLeft}}
{{show}}(`{{msgLivesLeft}}${{{lives}}}`);
```

Two new signs: {{ps:-}}, and {{ps:+}}. And `=` again: {{ps:=}}. So the second line says: "{{lives}} becomes {{lives}} minus 1".

In maths, "{{lives}} = {{lives}} - 1" would be impossible. Here it is **not** a statement that something is true. It is an instruction, done in three steps:

1. take the value that is stored now (3),
2. calculate with it (3 - 1 = 2),
3. store the result under the same name. The **old value** is gone.

| after line | {{lives}} now | the old value |
|---|---|---|
| 1 | 3 | none yet |
| 2 | 2 | 3, gone |

## Predict

:::predict
id: p_read
q: How do you read the line `{{lives}} = {{lives}} - 1;` aloud?
options:
- {{lives}} becomes {{lives}} minus 1
- {{lives}} is equal to {{lives}} minus 1
- {{lives}} minus 1 becomes {{lives}}
answer: 1
tags:
- -
- equation
- equation
why:
- Yes. The new value (the old value minus 1) goes into the name on the left.
- No. That reads `=` as a claim, and the claim could never be true. Here `=` is an instruction that stores a value.
- No. The direction is reversed. The calculation is on the right, and its result goes into the name on the left.
explain: The right side is worked out first, with the value that is stored now. Then the result is stored on the left.
:::

:::predict
id: p_copy
q: What will this program write? The first number is `{{record}}`, the second is `{{points}}`.
code:
  let {{points}} = 1;
  let {{record}} = {{points}};
  {{points}} = 5;
  {{show}}(`${{{record}}} ${{{points}}}`);
options:
- 1 5
- 5 5
- 1 1
answer: 1
tags:
- -
- b_follows_a
- old_value_kept
why:
- Yes. Line 2 copies the value 1 into {{record}}. Line 3 changes only {{points}}. {{record}} keeps the copy.
- No. {{record}} did not follow {{points}}. Line 2 copied the value once, and that was all. A later change of {{points}} does not reach {{record}}.
- No. {{points}} got a new value on line 3, and the new value replaced the old one. The old value 1 is gone from {{points}}.
verify: output
:::

:::predict
id: p_twice
q: What will this program write?
code:
  let {{lives}} = 3;
  {{lives}} = {{lives}} - 1;
  {{lives}} = {{lives}} - 1;
  {{show}}(`${{{lives}}}`);
options:
- 1
- 2
- an error, because {{lives}} cannot be equal to {{lives}} - 1
answer: 1
tags:
- -
- old_value_kept
- equation
why:
- Yes. After line 2 the value is 2. Line 3 starts from 2, not from 3: 2 - 1 = 1.
- No. This would be right after one hit. But line 3 works with what is stored now, which is 2, so the second hit takes it to 1.
- No. It is not a claim that the two sides are equal. It is an instruction, and the computer simply does it.
verify: output
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then add a second line that takes a life away, and run it again. Check that you see one life fewer.

## Follow the program

The table shows what is stored after each line. A new value replaces the old one in its row.

:::trace
id: tr_hits
q: Fill in the table. What is stored after each line has run?
code:
  let {{lives}} = 3;
  let {{points}} = 0;
  {{lives}} = {{lives}} - 1;
  {{points}} = {{points}} + 10;
  {{lives}} = {{lives}} - 1;
vars: {{lives}}, {{points}}
rows:
- 1 | 3 | -
- 2 | =3 | 0
- 3 | 2 | =0
- 4 | =2 | 10
- 5 | 1 | =10
explain: Each assignment changes only the name on its left. The other name keeps its value. The old value is gone.
hint: Each row shows what is stored after that line. Only one name changes in a row, the one on the left of the `=`. The other one repeats the row above.
:::

## Put the lines in order

:::parsons
id: ps_hit
q: Put the lines in an order so that the program writes the lives before the hit (3) and after it (2).
lines:
  let {{lives}} = 3;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
  {{lives}} = {{lives}} - 1;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
explain: The first `{{show}}` must come before the hit to see 3, and the second after it to see 2. A name must exist before a line uses it.
hint: The name must be created first. Then the first status line, then the hit, then the second status line.
:::

## Fill the gaps

:::faded
id: fd_points
q: Complete the program so that it adds 10 points two times, and writes 20.
code:
  let {{points}} = 0;
  {{points}} = ___ + 10;
  ___ = {{points}} + 10;
  {{show}}(`{{msgPoints}}${{{points}}}`);
answers:
- {{points}}
- {{points}}
explain: On both sides the name is the same: the left side says where the result goes, the right side says which value to start from.
hint: Both gaps need the same name: the one that collects the points. The right side uses the value stored now.
:::

## Your turn

The editor has two variables, the lives and the points. The hero is hit once, so the lives go down by 1. Then the hero picks up a coin, so the points go up by 10. Write these two changes, and then two lines that write `{{msgLivesLeft}}` and the lives, and `{{msgPoints}}` and the points. The checks change the two marked lines (they end with `// {{input}}`) and run your program again. Then press **Check answers**.
