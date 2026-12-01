---
title: More than two roads, else if
summary: When there are three possible answers, chain the questions with else if. The first true question wins, so the order matters.
checks:
  check_status_1: With 3 lives, the program writes that it is safe
  check_status_2: With 0 lives, it writes game over
  check_status_3: With 2 lives, it writes the warning
---
**Goal.** At the end you can write a decision with three roads, and you know why the order of the questions matters.

**You need:** `if`, `else`, comparisons and the whole numbers 0, 1, 2, 3, ... from the earlier lessons.

A game has three states: no lives (game over), few lives (careful) and many lives (safe). Two roads are not enough. Between `if` and `else` you can add **`else if`**, a second question that is asked only when the first one was false.

```oxs
// {{cLivesNow}}
let {{lives}} = 2;
// {{cDecide}}
if ({{lives}} === 0) {
  {{show}}("{{msgGameOver}}");
} else if ({{lives}} < 3) {
  {{show}}("{{msgCareful}}");
} else {
  {{show}}("{{msgSafe}}");
}
```

The questions are asked **from the top**, one after another. The first one whose answer is `true` wins: its block runs and **all the rest is skipped**. If none is true, the block after the last `else` runs. With 2 lives: the first question is false (2 is not 0), the second is true (2 is less than 3), so the program writes `{{msgCareful}}`, and the `else` block is never looked at.

This is why the **order of the questions** matters. The number 0 is also less than 3. If the question "less than 3" came first, it would catch 0 before the question about 0 was even asked.

## Predict

:::predict
id: p_chain
q: The hero has 0 lives. What will this program write?
code:
  let {{lives}} = 0;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
options:
- {{msgGameOver}}
- {{msgGameOver}} / {{msgCareful}}
- {{msgCareful}}
answer: 1
tags:
- -
- all_branches_run_kids
- test_order
why:
- Yes. The first question is true for 0, so its block runs and the rest of the chain is skipped.
- No. After the first true question the other blocks are skipped, even when their questions would also be true (0 is less than 3).
- No. The question about 0 is asked first, and it is true, so "careful" is never reached.
verify: output
:::

:::predict
id: p_order
q: The questions are in a different order. The hero has 0 lives. What will this program write?
code:
  let {{lives}} = 0;
  if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
options:
- {{msgGameOver}}
- {{msgCareful}}
- {{msgCareful}} / {{msgGameOver}}
answer: 2
tags:
- test_order
- -
- all_branches_run_kids
why:
- No. The question "less than 3" is asked first, and 0 is less than 3. It is true, so the question about 0 is never asked.
- Yes. The first true question wins. Here it is "less than 3", so the program writes the warning, although the game is over.
- No. After the first true question the rest is skipped. Only one block runs.
verify: output
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then try the numbers 0, 2 and 5 one after another. Which text appears each time?

## Follow the program

:::trace
id: tr_roads
q: For each number of lives, does the line run? Write yes or no. One column for each number.
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else if ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
vars: lives 0, lives 2, lives 5
rows:
- 3 | yes | no | no
- 5 | no | yes | no
- 7 | no | no | yes
explain: Exactly one line runs in each column. For 0 the first question is true. For 2 the first is false and the second is true. For 5 both are false, so `else` runs.
hint: Go down the questions from the top for the number of the column, and stop at the first true one. Only that block runs.
:::

## Fill the gaps

:::faded
id: fd_middle
q: Complete the chain. The middle question starts with the two words that follow the first block.
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } ___ ___ ({{lives}} < 3) {
    {{show}}("{{msgCareful}}");
  } else {
    {{show}}("{{msgSafe}}");
  }
answers:
- else
- if
explain: The middle question is `else if`: it is asked only when the first question was false.
hint: Look at the end of the line: the block closes, then comes the word for "otherwise", then the word that starts a question.
:::

## Your turn

The editor has the lives of the hero. Below it, write a chain of three roads. With 0 lives it writes `{{msgGameOver}}`. With 1 or 2 lives it writes `{{msgCareful}}`. With 3 lives or more it writes `{{msgSafe}}`. Exactly one line must appear. The checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
