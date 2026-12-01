---
title: Text with values inside
summary: Put the value of a variable in the middle of a line of text, with a template. A number is a value too.
checks:
  check_status_1: With 3 lives and 40 points, the program writes the two status lines
  check_status_2: With other numbers, it writes the status lines for those numbers
---
**Goal.** At the end you can write a line of text that has the value of a variable inside it.

**You need:** variables from lesson 2 (`let`, a name and a value). New here: a value can also be a **number**, a whole number such as 0, 1, 2, 3. A number is written without quotes: `3`. The text `"3"` in quotes is something else: it is a word made of one character.

Games show a status line: "Lives left: 3". The number changes while the game runs, so the line cannot be typed in advance. A **template** puts the value of a variable into the middle of a line of text.

```oxs
// {{cLivesStore}}
let {{lives}} = 3;
// {{cJoin}}
{{show}}(`{{msgLivesLeft}}${{{lives}}}`);
```

A template is written between two **backticks**, not double quotes. {{ps:$}}. So `${{{lives}}}` says: "put the value of {{lives}} here". The program above writes `{{msgLivesLeft}}3`.

Where is the backtick on the keyboard? On a computer it is usually the key to the left of `1`, under `Esc`. On a phone it is on the page of symbols. Each keyboard is a bit different, so look for a key that is not the apostrophe.

```text
Esc   `   1   2   3   4 ...
      ^ this one
```

## Predict

:::predict
id: p_read
q: How do you read `${{{lives}}}` aloud?
options:
- put the value of {{lives}} here
- {{lives}} dollars
- the word {{lives}}
answer: 1
tags:
- -
- template_needs_backtick
- template_needs_backtick
why:
- Yes. The dollar sign with braces marks a place where the value of the name is put in.
- No. The dollar sign has nothing to do with money here. It only marks the place for a value.
- No. That would be the word typed as letters. Inside `${...}` the name is replaced by the value stored under it.
explain: `${...}` is a hole in the text, and the value of the name is put into it.
:::

:::predict
id: p_quotes
q: What will this program write?
code:
  let {{lives}} = 3;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
  {{show}}("{{msgLivesLeft}}${{{lives}}}");
options:
- {{msgLivesLeft}}3 / {{msgLivesLeft}}3
- {{msgLivesLeft}}3 / {{msgLivesLeft}}${{{lives}}}
- {{msgLivesLeft}}${{{lives}}} / {{msgLivesLeft}}${{{lives}}}
answer: 2
tags:
- template_needs_backtick
- -
- template_needs_backtick
why:
- No. Only the first line is a template. The second line has double quotes, and in double quotes nothing is replaced.
- Yes. The backticks make a template, so the first line has the value. The double quotes make plain text, so the second line writes the letters as typed.
- No. The first line is a template (backticks), so there `${...}` is replaced by the value.
verify: output
:::

:::predict
id: p_two
q: What will this program write?
code:
  let {{lives}} = 3;
  let {{points}} = 40;
  {{show}}(`{{msgPoints}}${{{points}}}`);
options:
- {{msgPoints}}40
- {{msgPoints}}3
- {{msgPoints}}{{points}}
answer: 1
tags:
- -
- name_has_meaning
- template_needs_backtick
why:
- Yes. The template asks for the value of {{points}}, and 40 is stored under {{points}}.
- No. The value of {{lives}} is 3, but the template asks for {{points}}. Each name keeps its own value.
- No. Inside a template, the name is replaced by its value, so the word is not written.
verify: output
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then change the 3 to another number and run it again. The line changes together with the variable: that is the whole point of a template.

## Follow the program

:::trace
id: tr_status
q: Fill in the table. After each line, what is stored, and how many lines has the program written?
code:
  let {{lives}} = 3;
  let {{points}} = 40;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
vars: {{lives}}, {{points}}, lines written
rows:
- 1 | 3 | - | 0
- 2 | =3 | 40 | 0
- 3 | =3 | =40 | 1
explain: Lines 1 and 2 only store values, so they write nothing. Line 3 writes one line and changes nothing in the table.
hint: A number is stored as it is, without quotes. Count how many lines the program has written so far, not how many lines it has.
:::

## Fill the gaps

The same plan, but the two backticks and the name are missing. Type each one into its gap.

:::faded
id: fd_template
q: Complete the line so that it writes the status line.
code:
  let {{lives}} = 3;
  {{show}}(___{{msgLivesLeft}}${___}___);
answers:
- `
- {{lives}}
- `
explain: The line starts and ends with a backtick, and the name goes between the braces without quotes.
hint: The line is a template, so it starts and ends with the same special character. Inside the braces is the name of the variable.
:::

## Your turn

The editor has two variables, the lives and the points. Below them, write two lines. The first writes `{{msgLivesLeft}}` and then the number of lives. The second writes `{{msgPoints}}` and then the number of points. Use a template, so that the lines change with the variables: the checks change the two marked lines (they end with `// {{input}}`) and run your program again. Then press **Check answers**.
