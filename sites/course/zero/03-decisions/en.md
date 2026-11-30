---
title: Decisions and loops
summary: if / else to choose, for to repeat, and the remainder operator.
checks:
  check_sign: sign() tells negative, zero and positive
  check_sum: sumTo(4) gives 10
  check_threes: countThrees(10) gives 3
---
So far every line ran, once, in order. Real programs choose, and repeat.

## Choosing: if

```oxs
function describe(n: i32): string {
  if (n > 100) {
    return "big";
  } else if (n > 10) {
    return "medium";
  }
  return "small";
}
```

The condition in brackets is either true or false (a value of type `bool`, named after the mathematician George Boole). Comparisons give a `bool`: `<`, `>`, `<=`, `>=`, `===` (is equal) and `!==` (is not equal). Note the **three** equal signs: one `=` stores a value, `===` asks a question. Join conditions with `&&` (and) and `||` (or).

## Repeating: for

```oxs
function countDown(): i32 {
  let total = 0;
  for (const i of range(0, 5)) {
    total = total + i;
  }
  return total;
}
```

`range(0, 5)` is the numbers 0, 1, 2, 3, 4: it starts at the first number and stops **before** the second. The loop runs its block once for each number, and `i` is that number. `const` is fine here because each round gets a fresh `i`.

## The remainder

`a % b` is what is left after dividing: `10 % 3` is `1`. When `n % 3 === 0`, `n` divides by 3 exactly.

## Your turn

1. `sign(n)`: give back `"negative"`, `"zero"` or `"positive"`.
2. `sumTo(n)`: add 1 + 2 + ... + n with a loop. The starter has the `total` box ready. Remember `range` stops before its second number.
3. `countThrees(n)`: how many of the numbers 1 to n divide by 3 exactly? Use a loop, an `if` and the remainder.

:::details Hint
`range(1, n + 1)` gives 1 up to and including n. Inside the loop of `sumTo`, `total = total + i;`. In `countThrees`, keep a `let count = 0;` and add 1 when `i % 3 === 0`.
:::
