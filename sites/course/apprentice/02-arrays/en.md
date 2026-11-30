---
title: Lists of values
summary: Arrays hold many values of one type; map, filter and loops work through them; the standard library sorts them.
checks:
  check_even: onlyEven([1, 2, 3, 4, 6]) is [2, 4, 6]
  check_doubled: doubled([1, 2, 3]) is [2, 4, 6]
  check_total: total([1, 2, 3, 4]) is 10
  check_smallest: smallest() finds 2 in [5, 2, 8, 3], and null in an empty list
---
An **array** is an ordered list of values of the **same** type. The type `i32[]` means "a list of `i32`". You write one in square brackets: `[5, 2, 8]`.

- `xs.length` is how many there are, `xs[0]` is the first (counting starts at **0**, so the last is `xs[xs.length - 1]`; asking for one that does not exist stops the program with an error);
- `xs.push(9)` adds to the end (the array must be made with `let`);
- `for (const x of xs)` goes through them one by one.

## Doing something with every element

Two ready-made tools take a small function as their argument. You write that little function with an arrow `=>`:

```oxs
export function demo(xs: i32[]): i32[] {
  const big = xs.filter((x: i32): bool => x > 10);
  return big.map((x: i32): i32 => x + 1);
}
```

- `filter` keeps the elements for which the function says `true`;
- `map` builds a new list by applying the function to each element.

Both leave the original list alone.

## Nothing there: null

What is the smallest number in an empty list? There is none. OxiScript has no secret "no value" lying around: a value that may be missing has a type with `| null`, such as `i32 | null`, and you must deal with the `null` before using the number. `first(xs)` from `std/array` gives the first element, or `null` for an empty list, and `sortI32(xs)` gives a sorted copy.

## Your turn

1. `onlyEven(xs)`: keep the even numbers (the remainder when dividing by 2 is 0).
2. `doubled(xs)`: every number times 2.
3. `total(xs)`: add them all up with a `for` loop, as in lesson 3.
4. `smallest(xs)`: sort, then take the first. The two imports are already at the top.

:::details Hint
`return xs.filter((x: i32): bool => x % 2 === 0);` and `return xs.map((x: i32): i32 => x * 2);`. For `smallest`: `return first(sortI32(xs));`.
:::
