---
title: Working with text
summary: Cut, join, trim and read numbers from text with the standard library.
checks:
  check_words: wordCount("one two three") is 3
  check_dashed: dashed(["a", "b", "c"]) is "a-b-c"
  check_score: parseScore(" 12 ") is 12 and parseScore("abc") is 0
  check_total: totalScore("10, 20, x, 5") is 35
---
Text is everywhere: names, messages, a line typed by a user. The standard library has what you need.

From `std/string`:

- `split(text, separator)` cuts a text into an array of pieces: `split("a,b", ",")` is `["a", "b"]`. Two separators in a row give an empty piece `""`;
- `trim(text)` removes spaces at both ends;
- `parseInt32(text)` reads a whole number from text. It can fail (`"abc"` is not a number), so it gives a `Result<i32, string>`, as in lesson 5.

From `std/array`: `join(pieces, separator)` is the opposite of `split`. From `std/result`: `unwrapOr(result, fallback)` opens a `Result`, giving the value when it worked and the `fallback` when it failed: a quick way to say "if it is not a number, use 0".

```oxs
import { trim, parseInt32 } from "std/string";
import { unwrapOr } from "std/result";

export function readAge(s: string): i32 {
  return unwrapOr(parseInt32(trim(s)), 0);
}
```

An empty text has `byteLength` of 0. (Why bytes, not letters? Text in OxiScript is UTF-8, where a letter such as `ł` takes two bytes. Only the length in bytes is cheap to know; `.length` does not exist, to stop you guessing.)

## Your turn

1. `wordCount(text)`: cut at spaces, count the pieces that are not empty.
2. `dashed(words)`: one call to `join`.
3. `parseScore(s)`: trim, read, fall back to 0.
4. `totalScore(text)`: cut at commas, add up `parseScore` of every piece. The `x` counts as 0.

:::details Hint
Inside a `for (const piece of split(text, " "))` loop, `piece.byteLength > 0` tells you the piece is not empty. For `totalScore`, reuse `parseScore`: functions can call each other.
:::
