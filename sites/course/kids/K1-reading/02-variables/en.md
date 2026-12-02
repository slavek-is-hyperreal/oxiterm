---
title: A name that remembers
summary: A variable is a name with a value stored under it. Make a program that remembers two things and shows them.
checks:
  check_title_hero_1: With the hero "{{valA}}" and the title "{{valT}}", the program shows the title, then the hero
  check_title_hero_2: With another hero and another title, it shows those two instead
---
**Goal.** At the end you can create a variable with `let` and show the value stored in it.

**You need:** only lesson 1: a program runs one line after another, and `{{show}}("...")` writes a line. The page still does the setup for you.

A **variable** is a name with a **value** stored under it. You can picture it as one row of a table: the name on the left, the value on the right.

| name | value |
|---|---|
| {{hero}} | {{valA}} |

You make a variable with the keyword `let`. A value that is text goes between double quotes:

```oxs
// {{cRemember}}
let {{hero}} = "{{valA}}";
// {{cShowIt}}
{{show}}("{{msgHello}}");
{{show}}({{hero}});
```

{{ps:=}}. So the first line says: "let {{hero}} become {{valA}}". The line ends with a semicolon `;`, like every instruction.

**Quotes matter.** Text in quotes is written exactly as typed: `"{{hero}}"` is the word {{hero}}. A name **without** quotes means "the value stored under this name": `{{hero}}` is {{valA}}.

**The name is only a label.** The computer does not understand the word {{hero}}. You could call the same variable anything, and the program would work in the same way. Pick names that help people to read.

## Predict

Look first, then choose. You will see why the answer is right or not.

:::predict
id: p_read
q: How do you read the line `let {{hero}} = "{{valA}}";` aloud?
options:
- let {{hero}} become {{valA}}
- {{hero}} is equal to {{valA}}
- let {{valA}} become {{hero}}
answer: 1
tags:
- -
- equation
- equation
why:
- Yes. The value on the right is stored under the name on the left: "let {{hero}} become {{valA}}".
- No. That reads `=` as a question or as an equation from maths. Here `=` stores a value. The question "is it equal?" is asked with `===` (you will meet it later).
- No. The direction is reversed. The name stays on the left, and the value goes into it from the right.
explain: `=` is read "becomes", and it always works from right to left.
hint: Read the line from the left: `let`, then the name, then `=`.
:::

:::predict
id: p_quotes
q: What will this program write?
code:
  let {{hero}} = "{{valA}}";
  {{show}}({{hero}});
  {{show}}("{{hero}}");
options:
- {{valA}} / {{valA}}
- {{valA}} / {{hero}}
- {{hero}} / {{hero}}
answer: 2
tags:
- quotes_vs_name
- -
- quotes_vs_name
why:
- No. Only the first line writes the stored value. The second line has quotes, so it writes the letters of the name.
- Yes. A name without quotes is replaced by its value, and text in quotes is written as typed.
- No. Without quotes the first line writes the stored value, not the word {{hero}}.
verify: output
:::

:::predict
id: p_label
q: What will this program write?
code:
  let {{lives}} = "{{valA}}";
  {{show}}({{lives}});
options:
- {{valA}}
- {{lives}}
- nothing: it is an error, because {{lives}} should hold a number
answer: 1
tags:
- -
- quotes_vs_name
- name_has_meaning
why:
- Yes. The name {{lives}} is only a label. Whatever is stored under it is what gets written.
- No. There are no quotes around {{lives}} in the second line, so the stored value is written, not the word.
- No. The computer does not understand the word {{lives}}. A name has no meaning for it, so any value can be stored under it.
verify: output
:::

## Run it

Type the program from the top of this lesson into the editor at the bottom of the page and press **Run**. Then change {{valA}} to your own name and run it again.

## Follow the program

:::trace
id: tr_vars
q: Fill in the table. What is stored under each name after each line has run?
code:
  let {{hero}} = "{{valA}}";
  let {{title}} = "{{valT}}";
  {{show}}({{title}});
vars: {{hero}}, {{title}}
rows:
- 1 | {{valA}} | -
- 2 | ={{valA}} | {{valT}}
- 3 | ={{valA}} | ={{valT}}
explain: Line 2 creates {{title}} and does not touch {{hero}}. Line 3 only writes: it reads {{title}} and changes nothing in the table.
hint: Each row shows what is stored after that line. A dash means that the name does not exist yet. A line that only writes repeats the row above.
:::

## Fill the gaps

The same plan, with two things missing: the name of the variable, used twice.

:::faded
id: fd_hero
q: Complete the program so that it writes the welcome and then "{{valB}}". Pick any variable name, the same one in both gaps.
code:
  let ___ = "{{valB}}";
  {{show}}("{{msgHello}}");
  {{show}}(___);
answers:
- {{hero}} | *ident
- {{hero}} | *ident
explain: The name given after `let` is the name used later. Without quotes, it means "the value stored under this name".
hint: The name that `let` creates is the name that the last line must use, without quotes.
:::

## Your turn

The editor already has two variables: the hero and the title. Below them, write two lines. The first shows the **title**, the second shows the **hero**. Show the *values* stored in the variables, not the words typed again: the checks change the two marked lines (they end with `// {{input}}`) and run your program again. Then press **Check answers**.
