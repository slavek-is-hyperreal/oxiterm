---
title: Functions and text
summary: Write your own functions, and use the standard library to work with text.
checks:
  check_biggest: biggest(3, 8) gives 8
  check_stars: stars(3) gives "***"
  check_shout: shout("hi") gives "HI!"
  check_vowels: countVowels("banana") gives 3
---
You have already written functions without much ceremony. Time to say what they are.

A **function** is a named recipe: it takes some things in (the **parameters**), does some work, and gives one thing back (the **result**, after `return`). The types come after the colons:

```oxs
function area(width: i32, height: i32): i32 {
  return width * height;
}
```

`area(3, 4)` **calls** the function and is replaced by `12`. Functions keep programs readable: a long job becomes small named steps. A function that gives back nothing says `: void`, as `main` does.

## The standard library

The language ships with ready-made helpers in modules. You bring one in with `import`, naming what you want:

```oxs
import { repeat, toUpperAscii } from "std/string";

export function demo(): string {
  return repeat("ab", 3) + toUpperAscii("hey");
}
```

`+` joins two texts: `"ab" + "cd"` is `"abcd"`. It does not join a text and a number: use backticks for that.

## Going through the letters of a text

`for (const c of s.chars())` visits each character of `s`. Each `c` is a number: the **code** of the character (a is 97, e is 101, i is 105, o is 111, u is 117). Compare it with `===` like any number.

## Your turn

1. `biggest(a, b)`: the bigger number.
2. `stars(n)`: n stars in a row. `repeat` does the work.
3. `shout(s)`: capital letters and a `!`, using `toUpperAscii`.
4. `countVowels(s)`: loop over `s.chars()`, count the codes 97, 101, 105, 111 and 117. Join the five tests with `||`.

:::details Hint
`shout`: `return toUpperAscii(s) + "!";`. `stars`: `return repeat("*", n);`. For `countVowels`, `if (c === 97 || c === 101 || ...)`.
:::
