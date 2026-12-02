---
title: Lines run one after another
summary: A program is a list of instructions. Make it say two things.
checks:
  check_lines: The program writes the two lines, in this order
---
**Goal.** At the end you can write a short {{program}} that says two things, one after the other.

A **{{program}}** is a list of **{{instruction}}s**. The computer does them one by one, from the top to the bottom. The page already did the hard setup for you: you only write the lines.

The {{instruction}} `{{show}}("...")` makes the computer write one line of text. Our course made this {{instruction}}, not the OxiScript language itself; real programs do it a little differently, and we will show you how later. The text goes between quotes, and the {{instruction}} ends with a semicolon `;`, like a sentence ends with a full stop. You can type these two lines in the editor at the bottom of the page and press **Run** to see them work.

```oxs
{{show}}("{{msgHi}}");
{{show}}("{{msgIAm}}");
```

## Predict

Look first, then answer. You will see the real result when you press the button.

:::predict
id: p_order
q: What will this program write on the screen?
code:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgBye}}");
  {{show}}("{{msgGo}}");
options:
- {{msgHi}} / {{msgBye}} / {{msgGo}}
- {{msgGo}} / {{msgBye}} / {{msgHi}}
- {{msgBye}} / {{msgGo}} / {{msgHi}}
answer: 1
tags:
- -
- all_at_once
- all_at_once
verify: output
why:
- Yes. The computer starts at the top and goes down, so the first line written is the first line on the screen.
- No. This is the order from the bottom up. The computer never starts at the bottom: it reads the top line first.
- No. This is a mixed order. No line jumps ahead: the lines run exactly in the order they are written.
explain: The computer starts at the top and goes down, one {{instruction}} at a time. So the first line you wrote is the first line on the screen.
:::

:::predict
id: p_count
q: How many lines will this program write?
code:
  {{show}}("{{msgGo}}");
  {{show}}("{{msgGo}}");
  {{show}}("{{msgWin}}");
value: 3
tag: extra_line
why: The answer is three. There are three instructions, and each one writes one line, also when two of them say the same.
explain: Every `{{show}}("...")` writes exactly one line, even when two of them say the same.
:::

## Follow the program

:::trace
id: tr_lines
q: Follow the program. After each line has run, how many lines are on the screen?
code:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgIAm}}");
  {{show}}("{{msgBye}}");
vars: lines on screen
rows:
- 1 | 1
- 2 | 2
- 3 | 3
explain: The computer's finger moves down one line at a time. Each {{instruction}} adds one line to the screen.
hint: Count the lines that have already run, not the lines that are still to come.
:::

## Put the lines in order

:::parsons
id: ps_order
q: Put the lines in this order, so that the {{program}} says hello first, then its name, then "{{msgGo}}", and at the end goodbye. Use the arrows next to a line, or press Alt and the arrow keys on a line.
lines:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgIAm}}");
  {{show}}("{{msgGo}}");
  {{show}}("{{msgBye}}");
explain: The {{order}} of the lines is the {{order}} of the output.
hint: Which line should the screen show first? That line goes at the top.
:::

## Fill the gaps

The same plan, with two things missing. Type what is missing, then press Check.

:::faded
id: fd_second
q: Complete the {{program}}. The second line must show the goodbye.
code:
  {{show}}("{{msgHi}}");
  ___("{{msgIAm}}");
  {{show}}("___");
answers:
- {{show}}
- {{msgBye}}
explain: The name of the {{instruction}} comes before the bracket, the text goes between the quotes.
hint: Look at the line above the gap: it has the same shape. The name comes before the bracket, the text is in quotes.
:::

## Your turn

Write a {{program}} with two lines. It must write `{{msgGo}}` first and `{{msgWin}}` second. Type the text exactly, with the same capital letters and signs. Then press **Check answers**.
