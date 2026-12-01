---
title: Yes or no, true or false
summary: A comparison is a question with the answer yes or no. In a program the answers are true and false. Learn the signs less than, greater than and equal to.
checks:
  check_ask_1: With 100 points, the program writes false, false, true
  check_ask_2: With 60 points, it writes false, false, false
  check_ask_3: With 150 points, it writes true, false, false
---
**Goal.** At the end you can ask a question about a number in a program, and read the answer.

**You need:** variables and templates (lessons 2 and 3), and comparing numbers as at school: is 7 greater than 5? The signs `<` and `>` you know from maths. The sign `===` is new.

A **comparison** is a question that can only be answered with yes or no. In a program the two answers have names: **`true`** (yes) and **`false`** (no). A value that is `true` or `false` is called a **bool**. The page writes it as a word.

```oxs
// {{cPoints}}
let {{points}} = 120;
// {{cAsk}}
{{show}}(`${{{points}} > 100}`);
{{show}}(`${{{points}} < 100}`);
{{show}}(`${{{points}} === 120}`);
```

A template, as in lesson 3, writes what stands between `${` and `}`. Here it is not only a name but a whole question, and the template writes its answer. The program writes `true`, then `false`, then `true`. Three signs, each with its reading: {{ps:>}}. {{ps:<}}. {{ps:===}}.

* `{{points}} > 100` asks: "points greater than 100?" 120 is more than 100, so **true**.
* `{{points}} < 100` asks: "points less than 100?" No, so **false**. The wide, open side of the sign faces the bigger number.
* `{{points}} === 120` asks: "points equal to 120?" Yes, **true**.

**Do not mix up `=` and `===`.** One `=` **stores** a value (it is an instruction, and reads "becomes"). Three `===` **ask** a question (they read "is equal to"). Two `==` do not exist in this language.

## Predict

:::predict
id: p_read
q: How do you read `{{points}} === 120` aloud?
options:
- {{points}} is equal to 120
- {{points}} becomes 120
- {{points}} is greater than 120
answer: 1
tags:
- -
- equals_vs_compare
- sign_direction
why:
- Yes. Three equal signs ask a question: is the value stored under {{points}} the same as 120? The answer is true or false.
- No. "Becomes" is the reading of a single `=`, which stores a value. Three signs do not store anything, they ask.
- No. Greater than is the sign `>`. The sign `===` asks whether two things are the same.
explain: `===` asks a question and its answer is true or false. It never changes the stored value.
:::

:::predict
id: p_edge
q: The hero has exactly 50 points. What will this program write?
code:
  let {{points}} = 50;
  {{show}}(`${{{points}} > 50}`);
  {{show}}(`${{{points}} < 50}`);
  {{show}}(`${{{points}} === 50}`);
options:
- false / false / true
- true / false / true
- false / true / false
answer: 1
tags:
- -
- boundary_equal
- sign_direction
why:
- Yes. 50 is not more than 50, and 50 is not less than 50. It is equal to 50.
- No. `>` means strictly greater than: 50 is not greater than 50, it is the same. Only `===` says "the same".
- No. The signs are mixed up: 50 is not less than 50, and it is equal to 50, so the last answer is true.
verify: output
:::

:::predict
id: p_text
q: What will this program write? Look at the capital letters.
code:
  let {{name}} = "{{valA}}";
  {{show}}(`${{{name}} === "{{valA}}"}`);
  {{show}}(`${{{name}} === "{{valLow}}"}`);
options:
- true / true
- true / false
- false / false
answer: 2
tags:
- text_exact
- -
- text_exact
why:
- No. The comparison of text is exact, letter by letter, also the capital letters. "{{valLow}}" is not the same text as "{{valA}}".
- Yes. The first text is exactly the stored one. The second differs in the first letter, so it is not equal.
- No. The first one is the same text as stored, so it is true.
verify: output
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then change 120 to 100 and run it again. Which of the three answers change, and why?

## Follow the program

:::trace
id: tr_ask
q: Fill in the table. What does the program write after each line?
code:
  let {{points}} = 50;
  {{show}}(`${{{points}} > 50}`);
  {{show}}(`${{{points}} < 100}`);
  {{show}}(`${{{points}} === 50}`);
vars: {{points}}, writes
rows:
- 1 | 50 | -
- 2 | =50 | false
- 3 | =50 | true
- 4 | =50 | true
explain: 50 is not greater than 50, 50 is less than 100, and 50 is equal to 50. The stored value never changes: a question changes nothing.
hint: Answer each question for the value 50. Write true or false in small letters. A line that only asks does not change what is stored.
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the program. The first line asks "points greater than 100?" and the second asks "points equal to 120?".
code:
  let {{points}} = 120;
  {{show}}(`${{{points}} ___ 100}`);
  {{show}}(`${{{points}} ___ 120}`);
answers:
- >
- ===
explain: `>` is greater than, and `===` (three signs) is equal to.
hint: Say each question aloud with the signs spoken out. The first asks about "greater than", the second about "equal to": three equal signs.
:::

## Your turn

The editor has the points of the hero. Below it, write three lines. Each line shows the answer to one question, as a template. The first asks: are the points greater than 100? The second: are the points less than 50? The third: are the points equal to 100? The checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
