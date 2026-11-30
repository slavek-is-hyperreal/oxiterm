---
title: A small project, a calculator
summary: Put it all together: text in, a Result out, with every kind of mistake handled.
checks:
  check_plus: "12 + 30" is 42
  check_minus_times: "10 - 3" is 7 and "6 * 7" is 42
  check_divide: "20 / 4" is 5 and "7 / 0" is refused
  check_bad_number: "x * 2" says it is not a number
  check_bad_shape: a line of the wrong shape or with an unknown operator is refused
  check_report: report() writes one line for the user
---
Time to build something that uses most of what you learned. A calculator that reads a line of text such as `12 + 30` and answers `42`, and when the line makes no sense, says why instead of falling over.

The plan is three small functions and one that joins them, each one easy to think about alone:

1. `apply(a, op, b)`: does one operation. Comparing text with `===` works: `op === "+"`.
2. `readNumber(s)`: turns text into a number or into a clear error. The standard `parseInt32` already gives a `Result`; you only replace its error with a friendlier one.
3. `calculate(expr)`: cuts the line at spaces, checks there are exactly three parts, and uses `?` to pass any error up. It is already written for you, so you can read how the pieces fit.
4. `report(expr)`: the edge of the program, where the `Result` is finally opened with a `switch`.

Notice what you do not do: you never test "did the first number parse?" in the middle of `calculate`. The `?` takes care of it. This style, small functions that return `Result`, joined by `?` and opened once at the edge, is how larger OxiScript programs are written.

Work in small steps: Run after each function, and let the **Check answers** list tell you which kind of mistake is still unhandled.

## Your turn

1. In `apply`, add `-`, `*` and `/`. Division by zero is `Err("cannot divide by zero")`; remember that integer division throws the remainder away (`7 / 2` is 3), which is fine here.
2. `readNumber`: `switch` on `parseInt32(s)`; success gives `Ok(r.value)`, failure gives `Err(`not a number: ${s}`)`.
3. `report`: `"12 + 30 = 42"` on success, `"error: ..."` otherwise.

When all lights are green, try your calculator with your own lines in `main`. You have written a small interpreter: a program that reads a language and carries it out. OxiScript itself is built the same way, on a larger scale.

:::details Hint
Every operator in `apply` is an `if (op === "-") { return Ok(a - b); }`. Put the zero test inside the `"/"` branch before dividing. `report` looks just like `describeAge` from the last lesson.
:::
