---
title: Numbers
summary: Whole numbers and numbers with a fraction, why they have different types, and how to convert with as.
checks:
  check_average: average(1, 2) gives 1.5
  check_minutes: minutes(125) gives 2
  check_fahrenheit: toFahrenheit(100.0) gives 212.0
---
Computers keep two kinds of numbers apart, because they are stored differently.

- **Whole numbers** (integers): `7`, `-3`. Type `i32`. Other sizes exist (`i64` for bigger numbers, `u8` for small numbers that are never negative), but `i32` is your everyday choice.
- **Numbers with a fraction**: `2.5`, `100.0`. Type `f64` (a "floating point" number: the decimal point can float). Write the `.0` even when the fraction is zero, otherwise it is a whole number.

## Arithmetic

`+`, `-`, `*` for adding, subtracting, multiplying, and `/` for dividing. Two things surprise people:

1. Dividing two whole numbers gives a whole number: `7 / 2` is `3`. The leftover is thrown away. The leftover itself is `7 % 2`, which is `1`.
2. A whole number and a number with a fraction are not mixed: OxiScript refuses `3 + 0.5` with a typed variable on each side. You say what you mean with `as`:

```oxs
function half(n: i32): f64 {
  return (n as f64) / 2.0;
}
```

`n as f64` means "use this whole number as a number with a fraction". Put brackets around each converted part, as in `(a as f64) + (b as f64)`, because `as` binds more loosely than `+`.

## Showing a number with a fraction

You can put an `f64` straight into backticks: `${1.5}` is the text `1.5`. It prints the shortest text that means the same number, so `3.0` prints as `3` and `0.1` as `0.1`. When you want a fixed number of digits after the point, use `toFixed(number, digits)` from the standard library (the box of ready-made helpers that ships with the language): `import { toFixed } from "std/string";`. Then `toFixed(212.0, 1)` is the text `"212.0"`. The starter already imports it.

## Your turn

1. `average(a, b)`: the average of two whole numbers, with a fraction. `average(1, 2)` is `1.5`.
2. `minutes(seconds)`: whole minutes in some seconds. Which of the two divisions in this lesson do you need?
3. `toFahrenheit(celsius)`: multiply by 9, divide by 5, add 32. The numbers in your formula need the `.0`.

:::details Hint
For `average`: `return ((a as f64) + (b as f64)) / 2.0;`. For `minutes`: whole-number division by 60. For `toFahrenheit`: `celsius * 9.0 / 5.0 + 32.0`.
:::
