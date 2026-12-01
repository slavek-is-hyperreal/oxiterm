---
title: Lines in order, and a variable that remembers
summary: Follow a program line by line with a variable table, then write two lines of your own.
checks:
  check_name_1: With the variable set to "{{valA}}", the program writes the welcome and then the name
  check_name_2: With the variable set to "{{valB}}", it writes that name instead
---
**Goal.** You will read a short program the way the computer does, line by line, and keep track of what it remembers. Then you will write two lines of your own.

A program is a list of lines. The computer follows them from the top, one at a time, in the {{order}} you wrote them; nothing happens "all at once". The page supplies the surrounding scaffolding (the part of a program that connects it to the screen), so for now you write only the lines. The instruction `{{show}}("...")` writes one line of text.

A **{{variable}}** is a name that remembers a value. You create one with the keyword `let`:

```oxs
let {{points}} = 10;
```

The `=` here stores the value on the right under the name on the left. {{ps:=}}, so the line says "{{points}} becomes 10". The line ends with a semicolon `;`: it marks where one instruction ends.

To follow what a program remembers, keep a **{{varTable}}**: one row for every line that runs, one column for every variable, and each row shows the values after that line.

```oxs
let {{lives}} = 3;
let {{points}} = 10;
{{show}}("{{msgGo}}");
```

## Predict

:::predict
id: p_aloud
q: How do you read the line `let {{points}} = 10;` aloud?
options:
- {{points}} becomes 10
- {{points}} is equal to 10
- 10 becomes {{points}}
answer: 1
why:
- Yes. The value on the right is stored under the name on the left, so the line says "{{points}} becomes 10".
- No. This reads `=` as a question or as a maths equation. Here it stores a value; the question sign is `===`.
- No. The direction is reversed: the name does not go into the value, the value goes into the name.
explain: The `=` goes from right to left: the value on the right is stored under the name on the left.
:::

:::predict
id: p_value
q: In this program, what is stored in `{{lives}}` right after the second line has run?
code:
  let {{lives}} = 3;
  let {{points}} = 10;
  {{show}}("{{msgGo}}");
value: 3
why: The answer is 3. Line 2 creates `{{points}}` and does not touch `{{lives}}`, so `{{lives}}` still holds 3.
explain: The second line creates `{{points}}`; it does not touch `{{lives}}`. A variable keeps its value until a line changes it.
:::

:::predict
id: p_quotes
q: What will this program write?
code:
  let {{name}} = "{{valA}}";
  {{show}}({{name}});
  {{show}}("{{name}}");
options:
- {{valA}} / {{valA}}
- {{valA}} / {{name}}
- {{name}} / {{name}}
answer: 2
tags:
- quotes_vs_name
- -
- quotes_vs_name
verify: output
why:
- No. Only the first line writes the stored value. The second line has quotes, so it writes the letters of the name.
- Yes. A name without quotes is replaced by its value, and text in quotes is written as typed.
- No. Without quotes the first line writes the stored value, not the name.
explain: Text between quotes is written exactly as it is. A name without quotes is replaced by the value stored under it.
:::

## Fill the table

One row for each line that runs. A dash means that the variable does not exist yet.

:::trace
id: tr_vars
q: Fill in the values after each line.
code:
  let {{lives}} = 3;
  let {{points}} = 10;
  {{show}}("{{msgGo}}");
vars: {{lives}}, {{points}}
rows:
- 1 | 3 | -
- 2 | =3 | 10
- 3 | =3 | =10
explain: Line 3 only writes a line of text. It changes nothing in the table.
hint: Each row shows the values after that line. A line that creates nothing and changes nothing repeats the previous row.
:::

## Put the lines in order

:::parsons
id: ps_order
q: Put the lines in an order that works: first the variable is created, then the program writes the welcome, then the name, then "{{msgWin}}". Use the arrows next to a line, or Alt and the arrow keys on a line.
lines:
  let {{name}} = "{{valA}}";
  {{show}}("{{msgHello}}");
  {{show}}({{name}});
  {{show}}("{{msgWin}}");
explain: A variable must exist before a line uses it, so its `let` comes first.
hint: Which line makes the name exist? Every line that uses the name must come after it.
:::

## Fill the gaps

:::faded
id: fd_name
q: Complete the program so that it writes "{{valB}}".
code:
  let ___ = "{{valB}}";
  {{show}}(___);
answers:
- {{name}}
- {{name}}
explain: The same name is used in both places. Without quotes it means "the value stored under this name".
hint: The name that is created in line 1 is the name that line 2 uses.
:::

## Your turn

The starter already has a variable. Write two lines below it. The first line writes `{{msgHello}}`. The second writes the **value of the variable**, not the name typed again: the checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
