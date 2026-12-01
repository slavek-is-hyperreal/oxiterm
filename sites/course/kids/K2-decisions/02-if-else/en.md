---
title: If and else, the program chooses
summary: A program can do one thing when the answer is true and another when it is false. Meet if, else and the sign for not equal.
checks:
  check_choose_1: With 3 lives, the program writes the line for playing on
  check_choose_2: With 0 lives, it writes the line for game over
---
**Goal.** At the end you can write a program that chooses between two things.

**You need:** comparisons from lesson 6 (the answer is `true` or `false`).

Until now every line ran. A game must also **decide**: with 0 lives the game is over, otherwise it goes on. The word **`if`** starts a decision. In brackets after it stands a **condition**: a comparison, a question with the answer `true` or `false`. A **block** is a group of lines in curly brackets `{ }`. The lines of a block run together, or not at all.

```oxs
// {{cLivesNow}}
let {{lives}} = 2;
// {{cDecide}}
if ({{lives}} === 0) {
  {{show}}("{{msgGameOver}}");
} else {
  {{show}}("{{msgPlayOn}}");
}
```

The first block runs when the condition is `true`. The block after the word **`else`** runs when it is `false`. **Exactly one** of the two blocks runs, never both. With 2 lives the program writes `{{msgPlayOn}}`. The two spaces at the start of the inner lines only help people to read.

The condition can also ask the opposite question. One more sign: {{ps:!==}}. So `{{lives}} !== 0` asks "lives not equal to 0?" and is `true` whenever the lives are anything else than 0.

## Predict

:::predict
id: p_which
q: The hero has 2 lives. What will this program write?
code:
  let {{lives}} = 2;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgPlayOn}}");
  }
options:
- {{msgGameOver}}
- {{msgPlayOn}}
- {{msgGameOver}} / {{msgPlayOn}}
answer: 2
tags:
- reversed_branches
- -
- both_blocks_run
why:
- No. The condition `{{lives}} === 0` is false for 2 lives, so the first block is skipped.
- Yes. The condition is false, so the block after `else` runs, and only that one.
- No. Only one of the two blocks runs. The answer to the condition is either true or false, never both.
verify: output
:::

:::predict
id: p_after
q: The hero has 0 lives. What will this program write?
code:
  let {{lives}} = 0;
  if ({{lives}} === 0) {
    {{show}}("{{msgGameOver}}");
  } else {
    {{show}}("{{msgPlayOn}}");
  }
  {{show}}("{{msgBye}}");
options:
- {{msgGameOver}}
- {{msgGameOver}} / {{msgBye}}
- {{msgGameOver}} / {{msgPlayOn}} / {{msgBye}}
answer: 2
tags:
- after_if_runs
- -
- both_blocks_run
why:
- No. The last line is outside the blocks, after the closing bracket. It is an ordinary line, and it runs whichever block was chosen.
- Yes. First the chosen block runs, then the program goes on with the next line, which is outside the decision.
- No. The `else` block is skipped when the condition is true. Only one block runs.
verify: output
:::

:::predict
id: p_neq
q: How do you read `{{lives}} !== 0` aloud?
options:
- {{lives}} is not equal to 0
- {{lives}} is equal to 0
- {{lives}} is less than 0
answer: 1
tags:
- -
- neq_vs_eq
- neq_vs_eq
why:
- Yes. The exclamation mark in front of the equal signs turns the question around: "not equal".
- No. That is `===`. The sign `!==` is its opposite: it is true when the two things are different.
- No. "Less than" is `<`. Here the question is only whether the value is different from 0.
explain: `!==` is read "is not equal to".
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then change 2 to 0 and run it again. Which block runs now?

## Follow the program

Which lines run for different numbers of lives? Write yes or no in small letters.

:::trace
id: tr_blocks
q: For each number of lives, does the line run? One column for each number.
code:
  let {{lives}} = 2;
  if ({{lives}} !== 0) {
    {{show}}("{{msgPlayOn}}");
  } else {
    {{show}}("{{msgGameOver}}");
  }
vars: lives 2, lives 0, lives 5
rows:
- 3 | yes | no | yes
- 5 | no | yes | no
explain: The condition `{{lives}} !== 0` is true for 2 and for 5, so the first block runs. It is false for 0, so the block after `else` runs. Never both.
hint: Ask the question of line 2 for the number of that column. If the answer is true the first block runs, if it is false the second one.
:::

## Fill the gaps

:::faded
id: fd_else
q: Complete the decision: game over when the lives are equal to 0, otherwise play on.
code:
  let {{lives}} = 0;
  if ({{lives}} ___ 0) {
    {{show}}("{{msgGameOver}}");
  } ___ {
    {{show}}("{{msgPlayOn}}");
  }
answers:
- ===
- else
explain: `===` asks "equal to?", and `else` starts the block for the answer false.
hint: The first gap is a question about equality: three signs. The second gap is the word that starts the other block.
:::

## Your turn

The editor has the lives of the hero. Below it, write a decision. When the lives are equal to 0, the program writes `{{msgGameOver}}`. Otherwise it writes `{{msgPlayOn}}`. Exactly one line must appear. The checks change the marked line (it ends with `// {{input}}`) and run your program again. Then press **Check answers**.
