---
title: Values and variables
summary: Text, numbers, const and let, and how to put a value inside a sentence.
checks:
  check_report: report(2) gives "Lives left: 2"
  check_lives: livesLeft() gives 2
---
A **program** is a list of instructions for a computer. Yours will be written in OxiScript, and the computer will follow the instructions from top to bottom. Press **Run** now: the program in the editor writes `Hello, Oxi!` in the Output box.

## Values

A **value** is a piece of information. There are many kinds. Two are enough for now:

- text, written between quotes: `"Hello, Oxi!"`. Programmers call it a **string**, as in a string of letters;
- whole numbers: `3`, `42`, `-7`. In OxiScript a whole number you write like this has the type `i32` (a 32-bit integer; do not worry about the 32 yet).

## Variables

A **variable** is a box with a name that holds a value, so you can use it later. You make one with a keyword:

- `const` makes a box whose value never changes: `const name = "Oxi";`
- `let` makes a box whose value you may change later: `let lives = 3;` and then `lives = lives - 1;`

Every instruction ends with a semicolon `;`, like a sentence ends with a full stop. Forget it and the editor will show an error that points at the line; you add the semicolon yourself.

## Text with values inside

Between backticks (the slanted quote on the key left of `1`) you can put a value inside a sentence with `${...}`:

```oxs
function greet(name: string): string {
  return `Hello, ${name}!`;
}
```

`function` makes a named recipe. `greet` takes a `name` and gives back (`return`) a string. You will meet functions properly in lesson 4; for now you only fill in the gaps.

## Your turn

The starter has two small recipes with gaps:

1. `livesLeft()`: a player has 3 lives and loses one. Change the variable so the answer is 2.
2. `report(lives)`: give back the text `Lives left: ` followed by the number of lives, using a template with backticks.

Press **Check answers**. Each line shows whether that part is right, and what was wrong if not.

:::details Hint
Inside `livesLeft`, between the `let` line and the `return` line, write `lives = lives - 1;`. For `report`, the answer is a single line starting with `return` and a text between backticks that contains `${lives}`.
:::
