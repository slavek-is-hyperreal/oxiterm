---
title: Times, shares and what is left
summary: Whole-number sums with the signs for times, divided by and remainder. Share sweets into boxes and find how many boxes are full and how many sweets are left.
checks:
  check_share_1: With 17 sweets and boxes of 5, the program writes 3 full boxes and 2 left over
  check_share_2: With 23 sweets, it writes 4 full boxes and 3 left over
---
**Goal.** At the end you can calculate how many full groups fit into a number, and what is left over.

**You need:** variables, templates and `+ -` from the earlier lessons. At school you write times as `·` and divided by as `:`. A program uses other signs, and you will meet them here. This course uses only **whole numbers**, no fractions and no negative numbers. Remember: the answer of a sum is also a whole number.

Oxi has 17 sweets and puts 5 in each box. How many boxes are full, and how many sweets are left? Think of sharing: 5 + 5 + 5 = 15, and 2 are left.

```oxs
// {{cSweets}}
let {{sweets}} = 17;
// {{cBoxes}}
let {{boxes}} = {{sweets}} / 5;
// {{cLeft}}
let {{left}} = {{sweets}} % 5;
{{show}}(`{{msgBoxes}}${{{boxes}}}`);
{{show}}(`{{msgLeft}}${{{left}}}`);
```

Three new signs, each with its reading: {{ps:*}}. {{ps:/}}. {{ps:%}}.

* `3 * 5` is read "3 times 5", and gives 15.
* `17 / 5` is read "17 divided by 5". With whole numbers it gives **3**: how many *full* times 5 fits into 17. There is no 3.4: the answer is a whole number.
* `17 % 5` is read "remainder of 17 divided by 5". It gives **2**: what is left over. In English it is called the remainder.

## Predict

:::predict
id: p_div
q: What will this program write?
code:
  {{show}}(`${7 / 2}`);
options:
- 3
- 3.5
- 4
answer: 1
tags:
- -
- division_decimal
- division_decimal
why:
- Yes. Two fits into seven three full times (2 + 2 + 2 = 6), and one is left. With whole numbers `/` gives only the whole part.
- No. A fraction cannot come out here: the numbers are whole, so the answer is whole. The part that is left over is asked for with `%`.
- No. `/` does not round up. It counts only the full groups: 3 full times, not 4.
verify: output
:::

:::predict
id: p_small
q: Four sweets, boxes of 5. What will this program write? The first number is the full boxes, the second is the left over.
code:
  let {{sweets}} = 4;
  {{show}}(`${{{sweets}} / 5} ${{{sweets}} % 5}`);
options:
- 0 4
- 0.8 0
- 1 0
answer: 1
tags:
- -
- division_decimal
- -
why:
- Yes. Five does not fit into four even once, so there are 0 full boxes, and all 4 sweets are left.
- No. There is no 0.8 of a box here: the numbers are whole. A box that is not full does not count, and its sweets are the left over.
- No. A box with 4 sweets is not full, so it does not count: 0 full boxes. Nothing is rounded up.
verify: output
:::

:::predict
id: p_read
q: How do you read `17 % 5` aloud?
options:
- remainder of 17 divided by 5
- 17 percent of 5
- 17 divided by 5
answer: 1
tags:
- -
- division_vs_remainder
- division_vs_remainder
why:
- Yes. `%` asks what is left over when 17 is divided by 5: 2.
- No. In maths `%` means percent, but in a program it is the remainder sign. It has nothing to do with percent here.
- No. That is `/`, which counts the full groups (3). The sign `%` asks for what is left (2).
explain: `/` gives how many full groups, `%` gives what is left over.
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then change 17 to 23 and run it again. Check your own sums: how many full boxes and how many left?

## Follow the program

:::trace
id: tr_share
q: Fill in the table. What is stored under each name after each line has run?
code:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} / 5;
  let {{inBoxes}} = {{boxes}} * 5;
  let {{left}} = {{sweets}} % 5;
vars: {{boxes}}, {{inBoxes}}, {{left}}
rows:
- 2 | 3 | - | -
- 3 | =3 | 15 | -
- 4 | =3 | =15 | 2
explain: 3 full boxes of 5 hold 15 sweets, and 17 - 15 = 2 are left. That is exactly what `%` calculates.
hint: Line 2 gives the full boxes. Line 3 multiplies the full boxes by 5. Line 4 asks what is left over after dividing the sweets by 5.
:::

## Put the lines in order

:::parsons
id: ps_share
q: Put the lines in order. Rules: the sweets come first, both calculations come before the two lines that write, and the boxes come before the left over.
lines:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} / 5;
  let {{left}} = {{sweets}} % 5;
  {{show}}(`{{msgBoxes}}${{{boxes}}}`);
  {{show}}(`{{msgLeft}}${{{left}}}`);
explain: A name must exist before a line uses it. First the number of sweets, then the calculations that use it, then the lines that show the results.
hint: Start with the line that creates the sweets. The lines that write use the results, so they come last.
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the program so that it finds the full boxes and the left over for 17 sweets and boxes of 5.
code:
  let {{sweets}} = 17;
  let {{boxes}} = {{sweets}} ___ 5;
  let {{left}} = {{sweets}} ___ 5;
  {{show}}(`{{msgBoxes}}${{{boxes}}}`);
  {{show}}(`{{msgLeft}}${{{left}}}`);
answers:
- /
- %
explain: `/` counts the full groups, `%` gives what is left over.
hint: The first sign asks how many full boxes, the second asks how many sweets are left.
:::

## Your turn

The editor has the number of sweets. Boxes hold 5 sweets each. Below the first line, calculate the full boxes and the left over, and write two lines: `{{msgBoxes}}` and the number of full boxes, then `{{msgLeft}}` and the number left over. The checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
