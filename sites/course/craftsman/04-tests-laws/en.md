---
title: Tests and laws
summary: A test checks one example; a law states something that must hold for any input.
checks:
  check_clamp: clampTo keeps a number inside a range
  check_median: median3 finds the middle of three numbers
---
How do you know a function is right? You try it on examples. Look at what has been happening in every lesson: the **Check answers** button runs small functions that call yours with chosen inputs and compare the result with what it should be. Each of them returns `null` when all is well, or a sentence saying what went wrong. That is exactly what a **test** is, and `testClamp` in the starter is one you can run with Run.

A test only covers the examples somebody thought of. A **law** goes further: it states a property that must be true for **any** input, and tools can then try many inputs, even all the awkward ones. You write it as a function-like declaration whose last line is a yes-or-no claim, with no semicolon:

```oxs
function double(n: i32): i32 {
  return n + n;
}

law double_is_even(n: i32) {
  double(n) % 2 === 0
}

law double_of_zero_when_small(n: i32) when n > -100 && n < 100 {
  double(n) < 200
}
```

`when` narrows which inputs the law talks about. A law may only call plain functions (no input or output from the outside world). Read the two laws in the starter aloud: "for all `x`, `lo`, `hi` where `lo` is at most `hi`, the clamped value lies between `lo` and `hi`", and "the middle of three does not depend on the order".

> Honest note: today the compiler checks that your laws are well-formed and only call allowed functions, but nothing **runs** them yet; automatic testing of laws and proofs are on the roadmap. So the Check button here grades your functions with examples, not the laws. Keep writing laws anyway: they are the best description of what a function is for, and they are ready to be checked the day the tool arrives.

## Your turn

1. `clampTo(x, lo, hi)`: below `lo` gives `lo`, above `hi` gives `hi`, otherwise `x`.
2. `median3(a, b, c)`: the middle one. It needs a few comparisons (`<=` and `&&`); the law says the order of the arguments must not matter.
3. Run the program: `testClamp` should say it passed. Then add a law of your own below the others, for example that `clampTo(x, lo, hi)` gives `x` back when `x` is already in range.

:::details Hint
`clampTo`: two `if`s, then `return x;`. `median3`: `b` is the middle when `a <= b && b <= c` or when `c <= b && b <= a`; check the same for `a`; otherwise it is `c`.
:::
