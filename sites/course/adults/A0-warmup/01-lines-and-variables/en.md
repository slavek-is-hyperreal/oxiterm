---
title: Lines in order, and a variable that remembers
summary: Follow a program line by line with a variable table, then write two lines of your own.
checks:
  check_name_1: With the variable set to "{{valA}}", the program writes the welcome and then the name
  check_name_2: With the variable set to "{{valB}}", it writes that name instead
---
**Goal.** You will read a short program the way the computer does, line by line, and keep track of what it remembers. Then you will write two lines of your own.

A program is a list of lines. The computer follows them from the top, one at a time, in the {{order}} you wrote them; nothing happens "all at once". The page supplies the surrounding scaffolding (the part of a program that connects it to the screen), so for now you write only the lines. The instruction `{{show}}("...")` writes one line of text. The course page provides this instruction; it is not part of the OxiScript language itself. In a real program the same job is done by `log.write(...)`, which the program receives from its host; it comes later in the course.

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
- Right. `=` is an instruction: it takes the value on the right and stores it under the name on the left, so the line says "{{points}} becomes 10".
- This is how a maths equation reads, and it is the most common first guess. In a program `=` does something (it stores a value); it does not claim that two things are equal. The sign that asks "is equal to?" comes in a later lesson.
- The direction is reversed. The value is always on the right and the name that receives it on the left, so it is the name that "becomes" the value.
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
whyWrong: If you wrote 10, you may have thought that a new line changes every variable, or that the last number is the one that counts. Each `let` creates its own variable with its own value; line 2 never mentions `{{lives}}`.
explain: Right: 3. The second line creates `{{points}}`; it does not touch `{{lives}}`. A variable keeps its value until a line changes it.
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
why:
- This reads the second `{{show}}` as if the quotes were not there. The first one has no quotes, so it writes the value stored in the variable ({{valA}}); the second has quotes, so it writes the word between them, {{name}}.
- Right. Line 2 has no quotes, so the name is replaced by the stored value, {{valA}}. Line 3 has quotes, so it writes exactly the letters between them, {{name}}.
- This reads both lines as text. The word {{name}} without quotes is not text: it is a name, and the program replaces it with the value stored under it.
verify: output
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
slip: A cell is wrong. Remember that each row shows the values AFTER that line has run, and that a line which only writes text (line 3) changes nothing: copy the previous row. A dash means that the variable does not exist yet.
explain: Line 3 only writes a line of text. It changes nothing in the table.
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
slip: Check which line needs another line to have run first. A line that writes the variable can only work after the line that creates it, and the lines run from the top, one at a time.
explain: A variable must exist before a line uses it, so its `let` comes first.
:::

## Fill the gaps

:::faded
id: fd_name
q: Complete the program so that it writes "{{valB}}". Pick any variable name, the same one in both gaps.
code:
  let ___ = "{{valB}}";
  {{show}}(___);
answers:
- {{name}} | *ident
- {{name}} | *ident
slip: Both gaps are the same word, because the second line has to refer to the variable that the first line created. A name in quotes would be text, not the variable.
explain: The same name is used in both places. Without quotes it means "the value stored under this name".
:::

## Your turn

The starter already has a variable. Write two lines below it. The first line writes `{{msgHello}}`. The second writes the **value of the variable**, not the name typed again: the checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
